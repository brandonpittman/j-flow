//! End-to-end tests for `jf prune`: merged-PR detection via a fake `gh`,
//! bookmark/branch cleanup, and rebasing the remaining stack.

mod common;

use assert_cmd::Command;
use common::*;
use predicates::prelude::*;

/// Push a described change as `feat`, then stack a second change on top.
/// Returns the repos; working copy is the "Second change".
fn setup_pushed_stack() -> (tempfile::TempDir, tempfile::TempDir, String) {
    let (repo, remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());
    std::fs::write(repo.path().join("feature.txt"), "v1").unwrap();
    jj(&repo, &["describe", "-m", "Add feature"]);
    jj(&repo, &["bookmark", "create", "feat", "-r", "@"]);

    let (_shim, path, _log) = gh_shim();
    Command::cargo_bin("jf")
        .unwrap()
        .args(["push"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    // Unmerged work stacked on top of the pushed change
    jj(&repo, &["new"]);
    std::fs::write(repo.path().join("second.txt"), "v1").unwrap();
    jj(&repo, &["describe", "-m", "Second change"]);

    (repo, remote, path)
}

fn has_local_bookmark(repo: &tempfile::TempDir, name: &str) -> bool {
    let output = std::process::Command::new("jj")
        .args(["bookmark", "list"])
        .current_dir(repo.path())
        .output()
        .expect("Failed to list bookmarks");
    // Bookmark lines look like "feat: abc123 ..." or "feat (deleted)"
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|l| l.starts_with(&format!("{}:", name)) || l.starts_with(&format!("{} ", name)))
}

#[test]
fn test_prune_noop_when_nothing_merged() {
    let (repo, remote, _push_path) = setup_pushed_stack();
    // Shim with NO merged PRs
    let (_shim, path, _log) = gh_shim();

    Command::cargo_bin("jf")
        .unwrap()
        .args(["prune"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("No merged PRs found"));

    // Nothing was touched
    assert!(git_ref_exists(remote.path(), "refs/heads/feat"));
    assert!(has_local_bookmark(&repo, "feat"));
}

#[test]
fn test_prune_specific_bookmark_not_merged() {
    let (repo, remote, _push_path) = setup_pushed_stack();
    let (_shim, path, _log) = gh_shim();

    Command::cargo_bin("jf")
        .unwrap()
        .args(["prune", "feat"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("not merged"));

    assert!(git_ref_exists(remote.path(), "refs/heads/feat"));
    assert!(has_local_bookmark(&repo, "feat"));
}

#[test]
fn test_prune_cleans_up_merged_pr() {
    let (repo, remote, _push_path) = setup_pushed_stack();

    // GitHub squash-merges the feat PR into main
    let merged_sha = squash_merge_on_remote(remote.path(), "feat", "Add feature (#1)");

    let (_shim, path, _log) = gh_shim_with_merged(&["feat"]);
    Command::cargo_bin("jf")
        .unwrap()
        .args(["prune"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    // Bookmark gone locally and on the remote
    assert!(
        !has_local_bookmark(&repo, "feat"),
        "local bookmark must be deleted"
    );
    assert!(
        !git_ref_exists(remote.path(), "refs/heads/feat"),
        "remote branch must be deleted"
    );

    // Remaining stack rebased onto the new main: "Second change" survives
    // and descends from the squash-merge commit
    let stack = std::process::Command::new("jj")
        .args([
            "log",
            "--no-graph",
            "-T",
            "description.first_line() ++ \"\\n\"",
            "-r",
            "::@ ~ ::main@origin",
        ])
        .current_dir(repo.path())
        .output()
        .expect("Failed to log stack");
    let stack = String::from_utf8_lossy(&stack.stdout);
    assert!(
        stack.contains("Second change"),
        "unmerged work must survive; stack:\n{stack}"
    );
    assert!(
        !stack.contains("Add feature"),
        "merged change must not linger as an emptied duplicate; stack:\n{stack}"
    );

    let main_at_origin = std::process::Command::new("jj")
        .args(["log", "--no-graph", "-T", "commit_id", "-r", "main@origin"])
        .current_dir(repo.path())
        .output()
        .expect("Failed to resolve main@origin");
    assert_eq!(
        String::from_utf8_lossy(&main_at_origin.stdout).trim(),
        merged_sha,
        "local view of main@origin must be the squash-merge commit"
    );
}

#[test]
fn test_prune_dry_run_reports_but_does_not_touch() {
    let (repo, remote, _push_path) = setup_pushed_stack();
    squash_merge_on_remote(remote.path(), "feat", "Add feature (#1)");

    let (_shim, path, _log) = gh_shim_with_merged(&["feat"]);
    Command::cargo_bin("jf")
        .unwrap()
        .args(["prune", "--dry-run"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("feat"));

    assert!(git_ref_exists(remote.path(), "refs/heads/feat"));
    assert!(has_local_bookmark(&repo, "feat"));
}

/// After a lower PR merges, GitHub replays the branch above it onto the new
/// trunk. Fetching adopts that, which leaves the merged bookmark pointing at
/// commits on neither trunk nor the branch above — prune takes them out.
#[test]
fn test_prune_abandons_stranded_commits() {
    let (repo, remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());

    std::fs::write(repo.path().join("a.txt"), "a").unwrap();
    jj(&repo, &["describe", "-m", "Lower change"]);
    jj(&repo, &["bookmark", "create", "feat-a", "-r", "@"]);
    jj(&repo, &["new"]);
    std::fs::write(repo.path().join("b.txt"), "b").unwrap();
    jj(&repo, &["describe", "-m", "Upper change"]);
    jj(&repo, &["bookmark", "create", "feat-b", "-r", "@"]);

    let (_shim, path, _log) = gh_shim();
    Command::cargo_bin("jf")
        .unwrap()
        .args(["push"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    let stranded = jj_commit_id(&repo, "feat-a");

    // GitHub: squash-merge the lower PR, replay the upper branch onto trunk
    squash_merge_on_remote(remote.path(), "feat-a", "Lower change (#1)");
    rebase_branch_on_remote(remote.path(), "feat-b", "main");

    let (_shim, path, _log) = gh_shim_with_merged(&["feat-a"]);
    Command::cargo_bin("jf")
        .unwrap()
        .args(["prune"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    assert!(!has_local_bookmark(&repo, "feat-a"));

    let log = std::process::Command::new("jj")
        .args(["log", "-r", "all()", "--no-graph", "-T", "commit_id ++ \" \" ++ bookmarks ++ \" \" ++ description.first_line() ++ \"\\n\""])
        .current_dir(repo.path())
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&log.stdout);
    assert!(
        !log.contains(&stranded),
        "stranded commit {} still present:\n{}",
        stranded,
        log
    );
}

/// A merged PR with nothing stacked above it: the only thing descending from
/// the stranded commits is the work in progress, and it must end up on the new
/// trunk rather than beside it.
#[test]
fn test_prune_reattaches_work_left_below_the_merge() {
    let (repo, remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());

    std::fs::write(repo.path().join("feature.txt"), "v1").unwrap();
    jj(&repo, &["describe", "-m", "Add feature"]);
    jj(&repo, &["bookmark", "create", "feat", "-r", "@"]);

    let (_shim, path, _log) = gh_shim();
    Command::cargo_bin("jf")
        .unwrap()
        .args(["push"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    // Unmerged work on top — no second bookmark, so nothing above it merges
    jj(&repo, &["new"]);
    std::fs::write(repo.path().join("second.txt"), "v1").unwrap();
    jj(&repo, &["describe", "-m", "Second change"]);

    squash_merge_on_remote(remote.path(), "feat", "Add feature (#1)");

    let (_shim, path, _log) = gh_shim_with_merged(&["feat"]);
    Command::cargo_bin("jf")
        .unwrap()
        .args(["prune"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    let on_trunk = std::process::Command::new("jj")
        .args([
            "log",
            "-r",
            "@ & main@origin::",
            "--no-graph",
            "-T",
            "commit_id ++ \"\\n\"",
        ])
        .current_dir(repo.path())
        .output()
        .unwrap();
    let on_trunk = String::from_utf8_lossy(&on_trunk.stdout);

    let graph = std::process::Command::new("jj")
        .args([
            "log",
            "-r",
            "all()",
            "--no-graph",
            "-T",
            "commit_id.short() ++ \" \" ++ bookmarks ++ \" \" ++ description.first_line() ++ \"\\n\"",
        ])
        .current_dir(repo.path())
        .output()
        .unwrap();

    assert!(
        !on_trunk.trim().is_empty(),
        "working copy must descend from the merged trunk; graph:\n{}",
        String::from_utf8_lossy(&graph.stdout)
    );

    // and the merged change must still be present in the working copy
    assert!(
        repo.path().join("feature.txt").exists(),
        "merged content must not be reverted in the working copy"
    );
}
