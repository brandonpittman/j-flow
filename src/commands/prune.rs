use anyhow::{Context, Result};
use std::process::Command;

use crate::config::Config;
use crate::jj;
use crate::ui::{get_icon_set, get_theme, Renderer};

pub fn run(config: &Config, bookmark: Option<&str>, dry_run: bool) -> Result<()> {
    let theme = get_theme(&config.display.theme);
    let icons = get_icon_set(&config.display.icons);
    let renderer = Renderer::new(theme, icons);

    // GitHub rebases the branches above a merged one server-side; fetching
    // is what moves the local bookmarks onto that result
    renderer.info(&format!("Fetching from {}...", config.remote.name));
    jj::run_jj(&["git", "fetch", "--remote", &config.remote.name])?;

    let merged = match bookmark {
        Some(name) => {
            if !merged_bookmarks()?.iter().any(|b| b == name) {
                renderer.info(&format!("PR for '{}' is not merged yet", name));
                return Ok(());
            }
            vec![name.to_string()]
        }
        None => merged_bookmarks()?,
    };

    // One lookup each: a bookmark that resolves still exists locally, and
    // where it points is what has to be cleaned up once it is gone
    let local: Vec<(String, String)> = merged
        .into_iter()
        .filter_map(|name| {
            let target = bookmark_target(&name).ok().flatten()?;
            Some((name, target))
        })
        .collect();

    if local.is_empty() {
        renderer.info("No merged PRs found to clean up");
        return Ok(());
    }

    renderer.info(&format!("Found {} merged PR(s)", local.len()));

    if dry_run {
        println!("\nDry run - would clean up:");
        for (name, _) in &local {
            println!("  - {}", name);
        }
        return Ok(());
    }

    for (name, target) in &local {
        renderer.info(&format!("Deleting bookmark '{}'...", name));

        // The bookmark is what makes its commits immutable, so it goes first
        jj::run_jj(&["bookmark", "delete", name])?;
        let _ = jj::run_jj(&["git", "push", "--bookmark", name]);

        abandon_stranded(target, config, &renderer)?;
    }

    reattach_to_trunk(config, &renderer)?;

    renderer.success("Cleanup complete!");
    println!();

    let revset = config.stack_revset();
    let stack = jj::get_stack(&revset, &config.remote.name)?;
    renderer.render_stack(&stack, &config.trunk_ref());

    Ok(())
}

/// Head branches of merged PRs, in one call rather than one per bookmark.
fn merged_bookmarks() -> Result<Vec<String>> {
    let output = Command::new("gh")
        .args([
            "pr",
            "list",
            "--state",
            "merged",
            "--json",
            "headRefName",
            "-q",
            ".[].headRefName",
        ])
        .output()
        .context("Failed to list merged PRs")?;

    if !output.status.success() {
        return Ok(Vec::new());
    }

    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

fn bookmark_target(name: &str) -> Result<Option<String>> {
    let out = jj::run_jj(&[
        "log",
        "-r",
        name,
        "--no-graph",
        "-T",
        "commit_id ++ \"\\n\"",
    ]);
    Ok(match out {
        Ok(s) => s.lines().next().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        Err(_) => None,
    })
}

/// Abandoning a stranded commit drops its descendants onto that commit's
/// parent — the trunk as it stood before the merge. Anything left beside the
/// trunk rather than on it gets moved back.
fn reattach_to_trunk(config: &Config, renderer: &Renderer) -> Result<()> {
    let trunk = config.trunk_ref();
    let adrift = format!("roots(mutable() ~ ::{trunk} ~ {trunk}::)");

    let roots = jj::run_jj(&["log", "-r", &adrift, "--no-graph", "-T", "commit_id ++ \"\\n\""])
        .unwrap_or_default();
    if roots.trim().is_empty() {
        return Ok(());
    }

    jj::run_jj(&["rebase", "-s", &adrift, "-d", &trunk])?;
    renderer.info(&format!("Moved remaining work onto {}", trunk));
    Ok(())
}

/// Commits the merged bookmark left behind: reachable from where it pointed,
/// but on neither the trunk nor any bookmark still in play.
fn abandon_stranded(target: &str, config: &Config, renderer: &Renderer) -> Result<()> {
    // Abandoning these rebases anything still sitting on them onto the
    // surviving parent, so unpushed work moves rather than goes with them
    let revset = format!("(::{}) ~ (::{}) ~ (::bookmarks())", target, config.trunk_ref());

    let stranded = jj::run_jj(&["log", "-r", &revset, "--no-graph", "-T", "commit_id ++ \"\\n\""])
        .unwrap_or_default();
    let stranded: Vec<&str> = stranded.lines().map(str::trim).filter(|l| !l.is_empty()).collect();

    if stranded.is_empty() {
        return Ok(());
    }

    jj::run_jj(&["abandon", &revset])?;
    renderer.info(&format!("Abandoned {} stranded commit(s)", stranded.len()));
    Ok(())
}
