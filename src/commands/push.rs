use anyhow::{Context, Result};
use std::io::{self, Write};
use std::process::Command;

use crate::config::Config;
use crate::jj;
use crate::ui::{get_icon_set, get_theme, Renderer};

pub fn run(
    config: &Config,
    revision: Option<&str>,
    bookmark: Option<&str>,
    force_squash: bool,
    force_append: bool,
    dry_run: bool,
) -> Result<()> {
    let theme = get_theme(&config.display.theme);
    let icons = get_icon_set(&config.display.icons);
    let renderer = Renderer::new(theme, icons);

    // CLI flags force a style for the whole run; otherwise decided
    // per bookmark (config default + append_prefixes)
    let forced_append = if force_squash {
        Some(false)
    } else if force_append {
        Some(true)
    } else {
        None
    };
    let push_style = match forced_append {
        Some(true) => "append",
        Some(false) => "squash",
        None => config.push_style(),
    };

    // A dry run reports this instead of doing it — nothing about --dry-run
    // may reach the remote
    if !dry_run {
        ensure_primary_exists(config, &renderer)?;
    }

    // Get the changes to push. Empty changes with no description (like a
    // fresh working copy) aren't real work — skip them.
    let revset = revision.map(|r| r.to_string()).unwrap_or_else(|| config.stack_revset());
    let changes: Vec<_> = jj::query_changes(&revset)?
        .into_iter()
        .filter(|c| !(c.empty && c.description.trim().is_empty()))
        .collect();

    if changes.is_empty() {
        renderer.info("No changes to push");
        return Ok(());
    }

    renderer.info(&format!("Found {} change(s) to push (style: {})", changes.len(), push_style));

    if dry_run {
        println!("\nDry run - would push:");
        if !primary_exists_on_remote(config) {
            println!(
                "  {} (created first — no {} on {})",
                config.remote.primary, config.remote.primary, config.remote.name
            );
        }
        for change in &changes {
            let short_id = &change.change_id[..8.min(change.change_id.len())];
            let desc = change.description.lines().next().unwrap_or("(no description)");
            let bookmark_info = if change.bookmarks.is_empty() {
                " [needs bookmark]".to_string()
            } else {
                format!(" [{}]", change.bookmarks.join(", "))
            };
            println!("  {} {}{}", short_id, desc, bookmark_info);
        }
        return Ok(());
    }

    // Check for empty descriptions
    let empty_desc_changes: Vec<_> = changes
        .iter()
        .filter(|c| c.description.trim().is_empty())
        .collect();

    if !empty_desc_changes.is_empty() {
        renderer.error("Cannot push changes without descriptions:");
        for change in &empty_desc_changes {
            let short_id = &change.change_id[..8.min(change.change_id.len())];
            println!("  {} (no description)", short_id);
        }
        println!();
        renderer.info("Add descriptions with: jj describe -r <change-id> -m \"Description\"");
        anyhow::bail!("Changes must have descriptions before pushing");
    }

    // Process each change bottom-up so parent branches/PRs exist on the
    // remote before their children reference them
    for change in changes.iter().rev() {
        let short_id = &change.change_id[..8.min(change.change_id.len())];
        let desc = change.description.lines().next().unwrap_or("(no description)");

        // Check if change has a bookmark
        let change_bookmark = if !change.bookmarks.is_empty() {
            change.bookmarks[0].clone()
        } else if let Some(provided_bookmark) = bookmark {
            // Use provided bookmark (only makes sense for single change)
            let full_name = format!("{}{}", config.bookmarks.prefix, provided_bookmark);
            renderer.info(&format!("Creating bookmark '{}' at {}", full_name, short_id));
            jj::create_bookmark(&full_name, &change.change_id)?;
            full_name
        } else {
            // Prompt for bookmark name
            let bookmark_name = prompt_bookmark_name(short_id, desc)?;
            if bookmark_name.is_empty() {
                renderer.info(&format!("Skipping {} (no bookmark provided)", short_id));
                continue;
            }
            let full_name = format!("{}{}", config.bookmarks.prefix, bookmark_name);
            renderer.info(&format!("Creating bookmark '{}' at {}", full_name, short_id));
            jj::create_bookmark(&full_name, &change.change_id)?;
            full_name
        };

        // Push the bookmark
        let append =
            forced_append.unwrap_or_else(|| config.append_style_for(&change_bookmark));
        let style = if append { "append" } else { "squash" };
        renderer.info(&format!("Pushing {} (style: {})...", change_bookmark, style));
        if append {
            push_bookmark_append(&change_bookmark, change, config, &renderer)?;
        } else {
            push_bookmark(&change_bookmark, &change.change_id, &config.remote.name)?;
            if forced_append == Some(false) && config.append_style_for(&change_bookmark) {
                renderer.info(&format!(
                    "note: config still selects append for '{}'; the next plain `jf push` will append again — edit .jflow.toml to keep squash",
                    change_bookmark
                ));
            }
        }

        // Check if PR exists, create if not
        if is_gh_available() {
            match get_pr_for_branch(&change_bookmark)? {
                Some(pr_url) => {
                    renderer.info(&format!("PR exists: {}", pr_url));
                }
                None => {
                    renderer.info("Creating pull request...");
                    let pr_title = desc;
                    let pr_body = if config.github.stack_context {
                        create_pr_body_with_stack(change, config)?
                    } else {
                        change.description.clone()
                    };

                    // Determine base branch (parent's bookmark or trunk)
                    let base = get_base_branch_for_change(&change.change_id, config)?;
                    create_github_pr(&change_bookmark, &base, pr_title, &pr_body)?;
                    renderer.success("Pull request created!");
                }
            }
        }
    }

    renderer.success("Done!");
    Ok(())
}

fn primary_exists_on_remote(config: &Config) -> bool {
    let primary_ref = format!("{}@{}", config.remote.primary, config.remote.name);
    jj::run_jj(&["log", "-r", &primary_ref, "--limit", "1", "--no-graph"]).is_ok()
}

/// Ensure the primary branch (e.g., main) exists on the remote.
/// If there's no main@origin, create it from the root of the stack.
fn ensure_primary_exists(config: &Config, renderer: &Renderer) -> Result<()> {
    let primary = &config.remote.primary;
    let remote = &config.remote.name;

    if primary_exists_on_remote(config) {
        return Ok(());
    }

    // Primary doesn't exist on remote - find the base of the stack and create it
    renderer.info(&format!("No {} branch on remote, creating it...", primary));

    // Find the root commit(s) that our stack is based on
    // This is the commit just before our stack starts
    let stack_revset = config.stack_revset();

    // Get the parents of the stack base (commits that are ancestors of stack but not in stack)
    // We want: roots(stack)- which gives us the parent of the stack root
    let base_revset = format!("roots({})~", stack_revset);

    let base_result = jj::run_jj(&[
        "log", "-r", &base_revset,
        "--no-graph", "-T", "change_id", "--limit", "1"
    ]);

    let base_change_id = match base_result {
        Ok(output) if !output.trim().is_empty() => output.trim().to_string(),
        _ => {
            // No base found - stack might start from root
            // In this case, we need to find the first commit in the stack
            // and create main pointing to its parent (which would be root)
            let root_result = jj::run_jj(&[
                "log", "-r", &format!("roots({})", stack_revset),
                "--no-graph", "-T", "change_id", "--limit", "1"
            ])?;
            let stack_root = root_result.trim();
            if stack_root.is_empty() {
                anyhow::bail!("Cannot determine stack base for creating {} branch", primary);
            }
            // Get the parent of the stack root
            let short_id = &stack_root[..8.min(stack_root.len())];
            let parent_result = jj::run_jj(&[
                "log", "-r", &format!("{}-", short_id),
                "--no-graph", "-T", "change_id", "--limit", "1"
            ])?;
            parent_result.trim().to_string()
        }
    };

    if base_change_id.is_empty() || base_change_id == "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz" {
        // Stack is based on root() - we need an initial commit for main
        // This means the user's first commit should become main
        renderer.info("Stack starts from root - using first commit as main branch");

        // Get the first commit in the stack
        let first_commit = jj::run_jj(&[
            "log", "-r", &format!("roots({})", stack_revset),
            "--no-graph", "-T", "change_id", "--limit", "1"
        ])?;
        let first_id = first_commit.trim();

        if first_id.is_empty() {
            anyhow::bail!("No commits found to create {} branch", primary);
        }

        // Create main bookmark at first commit and push
        let short_id = &first_id[..8.min(first_id.len())];
        // Use set instead of create in case bookmark already exists locally
        let _ = jj::run_jj(&["bookmark", "create", primary, "-r", short_id]);
        let _ = jj::run_jj(&["bookmark", "set", primary, "-r", short_id]);
        jj::run_jj(&["git", "push", "--bookmark", primary])?;
        renderer.success(&format!("Created {} branch on {}", primary, remote));

        return Ok(());
    }

    // Create the primary bookmark at the base
    let short_base = &base_change_id[..8.min(base_change_id.len())];
    // Use set instead of create in case bookmark already exists locally
    let _ = jj::run_jj(&["bookmark", "create", primary, "-r", short_base]);
    let _ = jj::run_jj(&["bookmark", "set", primary, "-r", short_base]);
    jj::run_jj(&["git", "push", "--bookmark", primary])?;
    renderer.success(&format!("Created {} branch on {}", primary, remote));

    Ok(())
}

fn prompt_bookmark_name(change_id: &str, description: &str) -> Result<String> {
    print!("Bookmark name for {} ({}) [skip]: ", change_id, description);
    io::stdout().flush()?;

    let mut input = String::new();
    io::stdin().read_line(&mut input)?;

    Ok(input.trim().to_string())
}

/// Append-style push: instead of force-moving the remote branch to the
/// rewritten commit (which destroys reviewers' context on GitHub), stack a
/// synthetic commit with the change's current tree on top of the existing
/// remote branch head. The remote branch only ever moves forward.
///
/// The local jj bookmark stays on the change; the remote branch history is
/// managed independently via git plumbing against jj's backing git repo.
fn push_bookmark_append(
    bookmark: &str,
    change: &jj::Change,
    config: &Config,
    renderer: &Renderer,
) -> Result<()> {
    let remote = &config.remote.name;
    let short_id = &change.change_id[..8.min(change.change_id.len())];

    // Resolve the change to its current git commit and tree
    let commit_id = jj::run_jj(&["log", "-r", short_id, "--no-graph", "-T", "commit_id"])?
        .trim()
        .to_string();
    let tree = jj::run_git(&["rev-parse", &format!("{}^{{tree}}", commit_id)])?
        .trim()
        .to_string();

    // Current remote head for this branch, if any
    let branch_ref = format!("refs/heads/{}", bookmark);
    let ls = jj::run_git(&["ls-remote", remote, &branch_ref])?;
    let remote_head = ls.split_whitespace().next().map(|s| s.to_string());

    let parent = match remote_head {
        Some(head) => {
            // Make sure we have the remote head object locally
            let _ = jj::run_git(&["fetch", remote, &branch_ref]);
            let remote_tree = jj::run_git(&["rev-parse", &format!("{}^{{tree}}", head)])?
                .trim()
                .to_string();
            if remote_tree == tree {
                renderer.info(&format!("{} is up to date", bookmark));
                return Ok(());
            }
            head
        }
        None => append_base_for_new_branch(short_id, config)?,
    };

    // Build the synthetic commit with jj's user identity
    let user_name = jj::run_jj(&["config", "get", "user.name"])?.trim().to_string();
    let user_email = jj::run_jj(&["config", "get", "user.email"])?.trim().to_string();
    let message = change.description.lines().next().unwrap_or("Update").to_string();

    let synthetic = jj::run_git(&[
        "-c",
        &format!("user.name={}", user_name),
        "-c",
        &format!("user.email={}", user_email),
        "commit-tree",
        &tree,
        "-p",
        &parent,
        "-m",
        &message,
    ])?
    .trim()
    .to_string();

    // Fast-forward the remote branch to the synthetic commit
    jj::run_git(&["push", remote, &format!("{}:{}", synthetic, branch_ref)])?;

    Ok(())
}

/// Base commit for a brand-new append branch: the parent change's remote
/// branch head if it has one (keeps stacked PR diffs clean), otherwise the
/// parent change's own commit.
fn append_base_for_new_branch(short_id: &str, config: &Config) -> Result<String> {
    let parent_bookmarks = jj::run_jj(&[
        "log",
        "-r",
        &format!("{}-", short_id),
        "--no-graph",
        "-T",
        "bookmarks",
    ])?;

    for bookmark in parent_bookmarks.split_whitespace() {
        if bookmark.contains('@') {
            continue;
        }
        let ls = jj::run_git(&[
            "ls-remote",
            &config.remote.name,
            &format!("refs/heads/{}", bookmark),
        ])?;
        if let Some(head) = ls.split_whitespace().next() {
            let _ = jj::run_git(&["fetch", &config.remote.name, &format!("refs/heads/{}", bookmark)]);
            return Ok(head.to_string());
        }
    }

    // No pushed parent branch — use the parent change's commit directly
    let parent_commit = jj::run_jj(&[
        "log",
        "-r",
        &format!("{}-", short_id),
        "--no-graph",
        "-T",
        "commit_id",
        "--limit",
        "1",
    ])?;
    Ok(parent_commit.trim().to_string())
}

fn push_bookmark(bookmark: &str, change_id: &str, remote: &str) -> Result<()> {
    // First, ensure the bookmark is tracked on the remote
    // This is needed for new bookmarks
    let track_ref = format!("{}@{}", bookmark, remote);
    let _ = jj::run_jj(&["bookmark", "track", &track_ref]);
    // Ignore errors - bookmark might already be tracked or not exist on remote yet

    // Push the bookmark
    let args = vec!["git", "push", "--bookmark", bookmark];
    match jj::run_jj(&args) {
        // jj's push is a no-op when its recorded remote position already
        // matches the local bookmark — but append pushes move the remote
        // via raw git, so that record can be stale and the "successful"
        // push leaves the synthetic head in place. Verify the remote
        // actually points at the change.
        Ok(_) if remote_head_is_change(bookmark, change_id, remote) => Ok(()),
        Ok(_) => resync_and_push(bookmark, change_id, remote, &args),
        // Tracking a diverged remote (e.g. after append pushes) conflicts
        // the bookmark; a remote moved behind jj's back fails the push's
        // lease check. Both are recoverable the same way.
        Err(e) if is_recoverable_push_error(&e) => {
            resync_and_push(bookmark, change_id, remote, &args)
        }
        Err(e) => Err(e),
    }
}

/// Whether the remote branch head is the change's current commit.
/// Inspection failures return true — don't force-push on flaky evidence.
fn remote_head_is_change(bookmark: &str, change_id: &str, remote: &str) -> bool {
    let commit = match jj::run_jj(&["log", "-r", change_id, "--no-graph", "-T", "commit_id"]) {
        Ok(c) => c.trim().to_string(),
        Err(_) => return true,
    };
    let branch_ref = format!("refs/heads/{}", bookmark);
    match jj::run_git(&["ls-remote", remote, &branch_ref]) {
        Ok(ls) => ls.split_whitespace().next().map(|h| h == commit).unwrap_or(false),
        Err(_) => true,
    }
}

fn is_recoverable_push_error(e: &anyhow::Error) -> bool {
    let msg = e.to_string();
    msg.contains("is conflicted")
        || msg.contains("unexpectedly moved")
        || msg.contains("stale info")
}

/// Squash semantics: the branch is the change. Sync jj's view of the
/// remote, pin the bookmark to the change, and push again.
fn resync_and_push(bookmark: &str, change_id: &str, remote: &str, args: &[&str]) -> Result<()> {
    let _ = jj::run_jj(&["git", "fetch", "--remote", remote]);
    // The fetch may have fast-forwarded the bookmark onto a synthetic
    // append commit — moving back to the change is the point, so allow it
    jj::run_jj(&["bookmark", "set", bookmark, "-r", change_id, "--allow-backwards"])?;
    jj::run_jj(args)?;
    Ok(())
}

fn is_gh_available() -> bool {
    Command::new("gh")
        .arg("--version")
        .output()
        .is_ok()
}

fn get_pr_for_branch(branch: &str) -> Result<Option<String>> {
    let output = Command::new("gh")
        .args(["pr", "view", branch, "--json", "url", "-q", ".url"])
        .output()
        .context("Failed to check for existing PR")?;

    if output.status.success() {
        let url = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !url.is_empty() {
            return Ok(Some(url));
        }
    }
    Ok(None)
}

fn get_base_branch_for_change(change_id: &str, config: &Config) -> Result<String> {
    // Get parent of this change
    // Use short ID (first 8 chars) with `-` suffix for parent
    let short_id = &change_id[..8.min(change_id.len())];
    let parent_output = jj::run_jj(&[
        "log",
        "-r", &format!("{}-", short_id),
        "-T", "bookmarks",
        "--no-graph",
    ])?;

    // If parent has a bookmark, use it as base
    let parent_bookmark = parent_output.trim();
    if !parent_bookmark.is_empty() {
        // Parse first bookmark (they're space-separated)
        if let Some(bookmark) = parent_bookmark.split_whitespace().next() {
            // Filter out remote-tracking bookmarks
            if !bookmark.contains('@') {
                return Ok(bookmark.to_string());
            }
        }
    }

    // Otherwise use primary branch
    Ok(config.remote.primary.clone())
}

fn create_github_pr(branch: &str, base: &str, title: &str, body: &str) -> Result<()> {
    let output = Command::new("gh")
        .args([
            "pr", "create",
            "--head", branch,
            "--base", base,
            "--title", title,
            "--body", body,
        ])
        .output()
        .context("Failed to create PR with gh CLI")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("gh pr create failed: {}", stderr);
    }

    // Print gh output (contains PR URL)
    let stdout = String::from_utf8_lossy(&output.stdout);
    print!("{}", stdout);

    Ok(())
}

fn create_pr_body_with_stack(change: &jj::Change, config: &Config) -> Result<String> {
    let mut body = change.description.clone();

    // Add stack context
    body.push_str("\n\n---\n\n");
    body.push_str("**Part of stack:**\n\n");

    // Get stack to find related changes
    let revset = config.stack_revset();
    let stack = jj::get_stack(&revset, &config.remote.name, |b| config.append_style_for(b))?;

    // Find this change's position in stack
    let mut found_current = false;
    for item in &stack {
        if item.change.change_id == change.change_id {
            found_current = true;
            body.push_str(&format!(
                "- **This PR** ({})\n",
                change.description.lines().next().unwrap_or("This change")
            ));
        } else if let Some(bookmark) = &item.bookmark {
            let status = if found_current { "⏳" } else { "✓" };
            body.push_str(&format!(
                "- {} {} (bookmark: `{}`)\n",
                status,
                item.change.description.lines().next().unwrap_or("Change"),
                bookmark
            ));
        }
    }

    Ok(body)
}
