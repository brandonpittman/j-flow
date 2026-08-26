//! Integration tests for the `jf push` squash workflow.
//!
//! These exercise the real (non-dry-run) push path against a local bare
//! git remote, with `gh` controlled via a PATH shim (see tests/common).

mod common;

use assert_cmd::Command;
use common::*;
use predicates::prelude::*;

#[test]
fn test_push_creates_remote_branch() {
    let (repo, remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());
    jj(&repo, &["describe", "-m", "Add feature"]);
    let (_shim, path, _log) = gh_shim();

    jj(&repo, &["bookmark", "create", "add-feature", "-r", "@"]);

    Command::cargo_bin("jf")
        .unwrap()
        .args(["push", "-b", "add-feature"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    let sha = git_rev_parse(remote.path(), "refs/heads/add-feature");
    assert_eq!(sha, jj_commit_id(&repo, "@"));
}

#[test]
fn test_push_after_amend_moves_remote_ref() {
    let (repo, remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());
    jj(&repo, &["describe", "-m", "Add feature"]);
    let (_shim, path, _log) = gh_shim();

    jj(&repo, &["bookmark", "create", "feat", "-r", "@"]);

    Command::cargo_bin("jf")
        .unwrap()
        .args(["push", "-b", "feat"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();
    let sha1 = git_rev_parse(remote.path(), "refs/heads/feat");

    // Rewrite the commit; the bookmark follows the change
    jj(&repo, &["describe", "-m", "Amended message"]);

    Command::cargo_bin("jf")
        .unwrap()
        .args(["push"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();
    let sha2 = git_rev_parse(remote.path(), "refs/heads/feat");

    assert_ne!(sha1, sha2, "squash push must move the remote ref");
    assert_eq!(sha2, jj_commit_id(&repo, "@"));
}

#[test]
fn test_push_stack_creates_prs_with_correct_bases() {
    let (repo, _remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());
    jj(&repo, &["describe", "-m", "Feature A"]);
    jj(&repo, &["bookmark", "create", "feat-a", "-r", "@"]);
    jj(&repo, &["new", "-m", "Feature B"]);
    jj(&repo, &["bookmark", "create", "feat-b", "-r", "@"]);
    let (_shim, path, log) = gh_shim();

    Command::cargo_bin("jf")
        .unwrap()
        .args(["push"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    let log = std::fs::read_to_string(log).unwrap();
    assert!(
        log.contains("pr create --head feat-a --base main --title Feature A"),
        "bottom PR should be based on main; gh log:\n{log}"
    );
    assert!(
        log.contains("pr create --head feat-b --base feat-a --title Feature B"),
        "stacked PR should be based on parent bookmark; gh log:\n{log}"
    );
    assert_eq!(log.matches("pr create").count(), 2);
}

#[test]
fn test_push_without_gh_skips_pr_creation() {
    let (repo, remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());
    jj(&repo, &["describe", "-m", "Add feature"]);
    let (_bin, path) = path_without_gh();

    jj(&repo, &["bookmark", "create", "feat", "-r", "@"]);

    Command::cargo_bin("jf")
        .unwrap()
        .args(["push", "-b", "feat"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Creating pull request").not());

    assert!(git_ref_exists(remote.path(), "refs/heads/feat"));
}

#[test]
fn test_push_creates_primary_when_remote_empty() {
    // Remote exists but has no branches yet — jf push must create main first
    let (repo, remote) = create_jj_repo_with_empty_remote();
    create_jflow_config(repo.path());
    jj(&repo, &["describe", "-m", "Initial commit"]);
    jj(&repo, &["new", "-m", "Feature"]);
    let (_shim, path, _log) = gh_shim();

    jj(&repo, &["bookmark", "create", "feat", "-r", "@"]);

    Command::cargo_bin("jf")
        .unwrap()
        .args(["push", "-b", "feat"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    assert!(git_ref_exists(remote.path(), "refs/heads/main"));
    assert!(git_ref_exists(remote.path(), "refs/heads/feat"));
}

#[test]
fn test_push_skips_empty_undescribed_changes() {
    let (repo, remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());
    std::fs::write(repo.path().join("f.txt"), "v1").unwrap();
    jj(&repo, &["describe", "-m", "Add feature"]);
    // Fresh empty working copy on top — jj's natural resting state
    jj(&repo, &["new"]);
    let (_shim, path, _log) = gh_shim();

    jj(&repo, &["bookmark", "create", "feat", "-r", "@-"]);

    Command::cargo_bin("jf")
        .unwrap()
        .args(["push", "-b", "feat"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    // The real change was pushed; the empty placeholder was ignored
    assert!(git_ref_exists(remote.path(), "refs/heads/feat"));
}

#[test]
fn test_push_rejects_empty_description() {
    let (repo, _remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());
    // Non-empty change, but no description
    std::fs::write(repo.path().join("f.txt"), "x").unwrap();
    jj(&repo, &["bookmark", "create", "feat", "-r", "@"]);
    let (_shim, path, _log) = gh_shim();

    Command::cargo_bin("jf")
        .unwrap()
        .args(["push"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("must have descriptions"));
}

#[test]
fn test_push_dry_run_touches_no_remote() {
    // The remote has no branches at all, so anything jf creates shows up
    let (repo, remote) = create_jj_repo_with_empty_remote();
    create_jflow_config(repo.path());
    jj(&repo, &["describe", "-m", "Add feature"]);
    jj(&repo, &["bookmark", "create", "feat", "-r", "@"]);
    let (_shim, path, log) = gh_shim();

    Command::cargo_bin("jf")
        .unwrap()
        .args(["push", "--dry-run"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    assert!(
        !git_ref_exists(remote.path(), "refs/heads/main"),
        "a dry run must not create the primary branch on the remote"
    );
    assert!(!git_ref_exists(remote.path(), "refs/heads/feat"));
    assert_eq!(
        std::fs::read_to_string(log).unwrap_or_default().matches("pr create").count(),
        0
    );
}

#[test]
fn test_push_bases_pr_on_nearest_bookmarked_ancestor() {
    // An unbookmarked change is carried by the PR above it, so the base is
    // the bookmark below it — not the trunk
    let (repo, _remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());
    jj(&repo, &["describe", "-m", "Feature A"]);
    jj(&repo, &["bookmark", "create", "feat-a", "-r", "@"]);
    jj(&repo, &["new", "-m", "Groundwork for B"]);
    jj(&repo, &["new", "-m", "Feature B"]);
    jj(&repo, &["bookmark", "create", "feat-b", "-r", "@"]);
    let (_shim, path, log) = gh_shim();

    Command::cargo_bin("jf")
        .unwrap()
        .args(["push"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    let log = std::fs::read_to_string(log).unwrap();
    assert!(
        log.contains("pr create --head feat-b --base feat-a"),
        "the upper PR must target the bookmark below it; gh log:\n{log}"
    );
}

/// Two bookmarks in the stack are bound into a GitHub stack, bottom first —
/// `gh stack link` takes them in the order they must merge.
#[test]
fn test_push_links_stack_bottom_to_top() {
    let (repo, _remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());

    std::fs::write(repo.path().join("a.txt"), "a").unwrap();
    jj(&repo, &["describe", "-m", "Lower change"]);
    jj(&repo, &["bookmark", "create", "feat-a", "-r", "@"]);
    jj(&repo, &["new"]);
    std::fs::write(repo.path().join("b.txt"), "b").unwrap();
    jj(&repo, &["describe", "-m", "Upper change"]);
    jj(&repo, &["bookmark", "create", "feat-b", "-r", "@"]);

    let (_shim, path, log) = gh_shim();
    Command::cargo_bin("jf")
        .unwrap()
        .args(["push"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(
        calls.lines().any(|l| l == "stack link feat-a feat-b"),
        "expected a bottom-to-top stack link, got: {}",
        calls
    );
}

/// A lone bookmark is not a stack, so nothing is linked.
#[test]
fn test_push_single_bookmark_is_not_linked() {
    let (repo, _remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());
    std::fs::write(repo.path().join("a.txt"), "a").unwrap();
    jj(&repo, &["describe", "-m", "Only change"]);
    jj(&repo, &["bookmark", "create", "feat", "-r", "@"]);

    let (_shim, path, log) = gh_shim();
    Command::cargo_bin("jf")
        .unwrap()
        .args(["push"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success();

    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(!calls.contains("stack link"), "got: {}", calls);
}

/// A repository without stacked PRs enabled reports exit 9. The individually
/// based pull requests still stand, so the push succeeds and says so.
#[test]
fn test_push_survives_stacks_not_enabled() {
    let (repo, _remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());

    std::fs::write(repo.path().join("a.txt"), "a").unwrap();
    jj(&repo, &["describe", "-m", "Lower change"]);
    jj(&repo, &["bookmark", "create", "feat-a", "-r", "@"]);
    jj(&repo, &["new"]);
    std::fs::write(repo.path().join("b.txt"), "b").unwrap();
    jj(&repo, &["describe", "-m", "Upper change"]);
    jj(&repo, &["bookmark", "create", "feat-b", "-r", "@"]);

    let (_shim, path, _log) = gh_shim_without_stacks();
    Command::cargo_bin("jf")
        .unwrap()
        .args(["push"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("not enabled"));
}

/// jj leaves an empty working-copy commit behind after a push; the next
/// `jj new` buries it under real work, where it blocks the whole range.
/// The report must name the bookmark it blocks, not just a commit id.
#[test]
fn test_push_names_the_undescribed_commit_blocking_the_range() {
    let (repo, _remote) = create_jj_repo_with_remote();
    create_jflow_config(repo.path());

    jj(&repo, &["new"]); // empty, undescribed — the leftover
    jj(&repo, &["new"]);
    std::fs::write(repo.path().join("real.txt"), "v1").unwrap();
    jj(&repo, &["describe", "-m", "Real work"]);
    jj(&repo, &["bookmark", "create", "feat", "-r", "@"]);

    let (_shim, path, _log) = gh_shim();
    Command::cargo_bin("jf")
        .unwrap()
        .args(["push"])
        .env("PATH", &path)
        .current_dir(repo.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("feat"))
        .stderr(predicate::str::contains("jj abandon"));
}
