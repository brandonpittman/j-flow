use anyhow::{Context, Result};

use std::process::Command;

use crate::config::Config;
use crate::jj;
use crate::ui::{get_icon_set, get_theme, Renderer};

pub fn run(
    config: &Config,
    revision: Option<&str>,
    bookmark: Option<&str>,
    dry_run: bool,
) -> Result<()> {
    let theme = get_theme(&config.display.theme);
    let icons = get_icon_set(&config.display.icons);
    let renderer = Renderer::new(theme, icons);

    let revset = revision.map(|r| r.to_string()).unwrap_or_else(|| config.stack_revset());
    let changes = jj::query_changes(&revset)?;
    let layers = collect_layers(&changes, bookmark);

    if layers.is_empty() {
        renderer.info("No bookmarks to push");
        println!();
        println!("Bookmarks are the pull request boundaries. Place one with:");
        println!("  jj bookmark set <name> -r <change>");
        return Ok(());
    }

    reject_undescribed(&layers, &renderer)?;
    reject_undescribed_in_range(&layers, config)?;

    if dry_run {
        return report_dry_run(&layers, config);
    }

    ensure_primary_exists(config, &renderer)?;
    push_bookmarks(&layers)?;

    if !is_gh_available() {
        renderer.info("gh not found — skipping pull requests");
        return Ok(());
    }

    open_missing_prs(&layers, config, &renderer)?;
    link_stack(&layers, &renderer)?;

    renderer.success("Done!");
    Ok(())
}

/// Bottom to top: a base branch must exist before the branch stacked on it.
fn collect_layers<'a>(changes: &'a [jj::Change], only: Option<&str>) -> Vec<Layer<'a>> {
    changes
        .iter()
        .rev()
        .filter_map(|change| {
            let name = change.bookmarks.first()?.clone();
            Some(Layer { name, change })
        })
        .filter(|layer| only.is_none_or(|name| layer.name == name))
        .collect()
}

/// A pull request takes its title from the change, so the change needs one.
fn reject_undescribed(layers: &[Layer], renderer: &Renderer) -> Result<()> {
    let undescribed: Vec<&Layer> = layers
        .iter()
        .filter(|l| l.change.description.trim().is_empty())
        .collect();

    if undescribed.is_empty() {
        return Ok(());
    }

    renderer.error("Cannot push bookmarks whose change has no description:");
    for layer in &undescribed {
        println!("  {}", layer.name);
    }
    println!();
    renderer.info("Describe it with: jj describe -r <change-id> -m \"Description\"");
    anyhow::bail!("Changes must have descriptions before pushing")
}

/// jj carries every commit from the remote's position up to the bookmark, so
/// an undescribed commit anywhere beneath one stops the push. jj names only the
/// commit, which leaves the bookmark it blocks — and the way out — to guesswork.
fn reject_undescribed_in_range(layers: &[Layer], config: &Config) -> Result<()> {
    let trunk = config.trunk_ref();
    let mut blockers: Vec<(String, String, bool)> = Vec::new();

    for layer in layers {
        let revset = format!("({}..{}) & description(exact:\"\")", trunk, layer.name);
        let found = jj::run_jj(&[
            "log",
            "-r",
            &revset,
            "--no-graph",
            "-T",
            "commit_id.short() ++ \" \" ++ if(empty, \"empty\", \"nonempty\") ++ \"\\n\"",
        ])
        .unwrap_or_default();

        for line in found.lines() {
            let mut parts = line.split_whitespace();
            let (Some(id), Some(kind)) = (parts.next(), parts.next()) else {
                continue;
            };
            if blockers.iter().any(|(_, seen, _)| seen == id) {
                continue;
            }
            blockers.push((layer.name.clone(), id.to_string(), kind == "empty"));
        }
    }

    if blockers.is_empty() {
        return Ok(());
    }

    let mut message = String::from("Cannot push: undescribed commits in the range\n");
    for (bookmark, id, is_empty) in &blockers {
        let remedy = if *is_empty {
            format!("jj abandon {}", id)
        } else {
            format!("jj describe -r {} -m \"...\"", id)
        };
        message.push_str(&format!(
            "  {} blocks {} — {}\n",
            id,
            bookmark,
            remedy
        ));
    }

    anyhow::bail!(message.trim_end().to_string())
}

fn report_dry_run(layers: &[Layer], config: &Config) -> Result<()> {
    println!("\nDry run - would push:");
    if !primary_exists_on_remote(config) {
        println!(
            "  {} (created first — no {} on {})",
            config.remote.primary, config.remote.primary, config.remote.name
        );
    }
    for layer in layers {
        let base = get_base_branch_for_change(&layer.change.change_id, config)?;
        println!("  {} (base: {})", layer.name, base);
    }
    Ok(())
}

/// One call: jj reports each bookmark as an add, a fast-forward or a sideways
/// move, and refuses any whose remote moved since the last fetch.
fn push_bookmarks(layers: &[Layer]) -> Result<()> {
    let mut args = vec!["git", "push"];
    for layer in layers {
        args.push("--bookmark");
        args.push(&layer.name);
    }
    jj::run_jj(&args)?;
    Ok(())
}

fn open_missing_prs(layers: &[Layer], config: &Config, renderer: &Renderer) -> Result<()> {
    for layer in layers {
        match get_pr_for_branch(&layer.name)? {
            Some(pr_url) => renderer.info(&format!("PR exists: {}", pr_url)),
            None => {
                let body = if config.github.stack_context {
                    create_pr_body_with_stack(layer.change, config)?
                } else {
                    layer.change.description.clone()
                };
                let base = get_base_branch_for_change(&layer.change.change_id, config)?;
                create_github_pr(&layer.name, &base, layer.title(), &body)?;
                renderer.success(&format!("Opened PR for {}", layer.name));
            }
        }
    }
    Ok(())
}

/// One bookmark and the change carrying it — a single pull request in the stack.
struct Layer<'a> {
    name: String,
    change: &'a jj::Change,
}

impl Layer<'_> {
    fn title(&self) -> &str {
        self.change.description.lines().next().unwrap_or("(no description)")
    }
}

/// Exit code gh-stack uses for a repository without stacked pull requests enabled
const STACKS_UNAVAILABLE: i32 = 9;

/// Bind the pushed branches into a GitHub stack. `gh stack link` keeps no local
/// tracking state, which is why it is the entry point for a jj-managed repo.
fn link_stack(layers: &[Layer], renderer: &Renderer) -> Result<()> {
    if layers.len() < 2 {
        return Ok(());
    }

    let output = Command::new("gh")
        .arg("stack")
        .arg("link")
        .args(layers.iter().map(|l| l.name.as_str()))
        .output()
        .context("Failed to run gh stack link")?;

    if output.status.success() {
        renderer.success(&format!("Linked {} PRs into a stack", layers.len()));
        return Ok(());
    }

    if output.status.code() == Some(STACKS_UNAVAILABLE) {
        renderer.info("Stacked pull requests are not enabled on this repository");
        renderer.info("The PRs are still chained by base branch");
        return Ok(());
    }

    renderer.error(&format!(
        "gh stack link failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    ));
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

/// Local bookmarks on the closest ancestor carrying any. A change without a
/// bookmark is carried by the PR above it, so the base is found by walking
/// past such changes rather than by reading the immediate parent.
fn nearest_bookmarked_ancestor(short_id: &str) -> Result<Vec<String>> {
    let output = jj::run_jj(&[
        "log",
        "-r",
        &format!("heads(::{}- & bookmarks())", short_id),
        "-T",
        r#"bookmarks ++ "\n""#,
        "--no-graph",
        "--limit",
        "1",
    ])?;

    Ok(output
        .split_whitespace()
        // jj marks a bookmark out of sync with its remote with a trailing '*'
        .map(|b| b.trim_end_matches('*'))
        .filter(|b| !b.is_empty() && !b.contains('@'))
        .map(|b| b.to_string())
        .collect())
}

fn get_base_branch_for_change(change_id: &str, config: &Config) -> Result<String> {
    let short_id = &change_id[..8.min(change_id.len())];

    if let Some(bookmark) = nearest_bookmarked_ancestor(short_id)?.into_iter().next() {
        return Ok(bookmark);
    }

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
    let stack = jj::get_stack(&revset, &config.remote.name)?;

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
