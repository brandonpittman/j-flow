//! Integration tests for jflow
//!
//! These tests create real jj repositories and test the CLI end-to-end.

mod common;

use assert_cmd::Command;
use common::{create_jflow_config, create_jj_repo, create_jj_repo_with_remote};
use predicates::prelude::*;
use std::fs;
use tempfile::tempdir;

#[test]
fn test_jf_version() {
    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains("jf"));
}

#[test]
fn test_jf_help() {
    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("Beautiful workflow tool"));
}

#[test]
fn test_jf_init_creates_config() {
    let dir = create_jj_repo();

    let mut cmd = Command::cargo_bin("jf").unwrap();
    // Use --local to force creating local config even if global exists
    cmd.args(["init", "--defaults", "--local"])
        .current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Created .jflow.toml"));

    // Verify config was created
    assert!(dir.path().join(".jflow.toml").exists());

    // Verify config content
    let content = fs::read_to_string(dir.path().join(".jflow.toml")).unwrap();
    assert!(content.contains("[remote]"));
    assert!(content.contains("primary"));
}

#[test]
fn test_jf_init_sets_immutability_policy() {
    let dir = create_jj_repo();

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.args(["init", "--defaults", "--local"])
        .current_dir(dir.path())
        .assert()
        .success();

    let policy = std::process::Command::new("jj")
        .args(["config", "get", r#"revset-aliases."immutable_heads()""#])
        .current_dir(dir.path())
        .output()
        .expect("Failed to read immutable_heads()");
    let policy = String::from_utf8_lossy(&policy.stdout);

    assert!(
        policy.contains("remote_bookmarks()"),
        "pushed commits must be immutable, got: {:?}",
        policy
    );
}

#[test]
fn test_jf_init_refuses_non_colocated_repo() {
    let dir = tempdir().unwrap();
    std::process::Command::new("jj")
        .args(["git", "init", "--no-colocate"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to init non-colocated jj repo");

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.args(["init", "--defaults", "--local"])
        .current_dir(dir.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("colocated"));

    assert!(!dir.path().join(".jflow.toml").exists());
}

#[test]
fn test_jf_init_fails_outside_jj_repo() {
    let dir = tempdir().unwrap();

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.args(["init", "--defaults"])
        .current_dir(dir.path())
        .assert()
        .success() // Command succeeds but prints error
        .stderr(predicate::str::contains("Not in a jj repository"));
}

#[test]
fn test_jf_init_fails_if_config_exists() {
    let dir = create_jj_repo();
    create_jflow_config(dir.path());

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.args(["init", "--defaults"])
        .current_dir(dir.path())
        .assert()
        .success() // Command succeeds but prints error
        .stderr(predicate::str::contains(".jflow.toml already exists"));
}

#[test]
fn test_jf_status_shows_stack() {
    let dir = create_jj_repo();
    create_jflow_config(dir.path());

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.args(["status"])
        .current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Your Stack"));
}

#[test]
fn test_jf_status_default_command() {
    let dir = create_jj_repo();
    create_jflow_config(dir.path());

    // Running jf with no args should run status
    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Your Stack"));
}

// Tests that require a remote repository use create_jj_repo_with_remote()

#[test]
fn test_jf_prune_dry_run_with_remote() {
    let (repo_dir, _remote_dir) = create_jj_repo_with_remote();
    create_jflow_config(repo_dir.path());

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.args(["prune", "--dry-run"])
        .current_dir(repo_dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("No merged PRs found"));
}

#[test]
fn test_jf_push_dry_run_with_remote() {
    let (repo_dir, _remote_dir) = create_jj_repo_with_remote();
    create_jflow_config(repo_dir.path());

    // Create a change with description to push
    std::process::Command::new("jj")
        .args(["describe", "-m", "Test change"])
        .current_dir(repo_dir.path())
        .output()
        .expect("Failed to describe change");

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.args(["push", "--dry-run"])
        .current_dir(repo_dir.path())
        .assert()
        .success();
}

#[test]
fn test_jf_status_with_changes() {
    let dir = create_jj_repo();
    create_jflow_config(dir.path());

    // Create some changes
    std::process::Command::new("jj")
        .args(["new", "-m", "First change"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to create change");

    std::process::Command::new("jj")
        .args(["new", "-m", "Second change"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to create change");

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Your Stack"))
        .stdout(predicate::str::contains("commits"));
}

// === Edge Case Integration Tests ===

#[test]
fn test_jf_status_marks_empty_changes() {
    let dir = create_jj_repo();
    create_jflow_config(dir.path());

    // A described change with no file modifications — empty
    std::process::Command::new("jj")
        .args(["new", "-m", "Planned but not started"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to create change");

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("(empty)"));
}

#[test]
fn test_jf_status_does_not_mark_nonempty_changes() {
    let dir = create_jj_repo();
    create_jflow_config(dir.path());

    fs::write(dir.path().join("f.txt"), "content").unwrap();
    std::process::Command::new("jj")
        .args(["describe", "-m", "Real work"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to describe");

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Real work"))
        .stdout(predicate::str::contains("(empty)").not());
}

#[test]
fn test_jf_status_empty_repo() {
    // A completely fresh jj repo with no commits
    let dir = create_jj_repo();
    create_jflow_config(dir.path());

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Your Stack"));
}

#[test]
fn test_jf_status_with_unicode_description() {
    let dir = create_jj_repo();
    create_jflow_config(dir.path());

    // Create a change with unicode description
    std::process::Command::new("jj")
        .args(["describe", "-m", "添加功能 🎉"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to describe change");

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Your Stack"));
}

#[test]
fn test_jf_status_with_special_chars_in_description() {
    let dir = create_jj_repo();
    create_jflow_config(dir.path());

    // Create a change with special characters
    std::process::Command::new("jj")
        .args(["describe", "-m", "Fix \"bug\" with 'quotes' & <angles>"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to describe change");

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Fix \"bug\" with 'quotes' & <angles>"))
        .stderr(predicate::str::contains("Failed to parse").not());
}

#[test]
fn test_jf_init_with_custom_primary() {
    let dir = create_jj_repo();

    // Create a master branch instead of main
    std::process::Command::new("jj")
        .args(["bookmark", "create", "master", "-r", "@"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to create master bookmark");

    let mut cmd = Command::cargo_bin("jf").unwrap();
    // Use --local to force creating local config even if global exists
    cmd.args(["init", "--defaults", "--local"])
        .current_dir(dir.path())
        .assert()
        .success();

    // Verify config was created
    let content = fs::read_to_string(dir.path().join(".jflow.toml")).unwrap();
    // Should detect master as primary branch
    assert!(content.contains("[remote]"));
}

#[test]
fn test_jf_status_with_many_changes() {
    let dir = create_jj_repo();
    create_jflow_config(dir.path());

    // Create 10 changes
    for i in 1..=10 {
        std::process::Command::new("jj")
            .args(["new", "-m", &format!("Change {}", i)])
            .current_dir(dir.path())
            .output()
            .expect("Failed to create change");
    }

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Your Stack"));
}

#[test]
fn test_jf_push_no_changes() {
    let (repo_dir, _remote_dir) = create_jj_repo_with_remote();
    create_jflow_config(repo_dir.path());

    // Current commit is empty (no description)
    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.args(["push", "--dry-run"])
        .current_dir(repo_dir.path())
        .assert()
        .success();
}

#[test]
fn test_jf_prune_empty_stack() {
    let (repo_dir, _remote_dir) = create_jj_repo_with_remote();
    create_jflow_config(repo_dir.path());

    // No bookmarks to land
    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.args(["prune", "--dry-run"])
        .current_dir(repo_dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("No merged PRs found"));
}

#[test]
fn test_jf_status_works_without_config() {
    // jf status should work even without .jflow.toml (uses defaults)
    let dir = create_jj_repo();

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Your Stack"));
}

#[test]
fn test_jf_with_long_bookmark_name() {
    let (repo_dir, _remote_dir) = create_jj_repo_with_remote();
    create_jflow_config(repo_dir.path());

    // Create a change and a very long bookmark name
    std::process::Command::new("jj")
        .args(["describe", "-m", "Test change"])
        .current_dir(repo_dir.path())
        .output()
        .expect("Failed to describe");

    let long_name = "feature/very-long-bookmark-name-that-might-cause-issues-with-display-or-parsing-in-various-scenarios";
    std::process::Command::new("jj")
        .args(["bookmark", "create", long_name, "-r", "@"])
        .current_dir(repo_dir.path())
        .output()
        .expect("Failed to create bookmark");

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.current_dir(repo_dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Your Stack"));
}

#[test]
fn test_jf_with_bookmark_special_chars() {
    let (repo_dir, _remote_dir) = create_jj_repo_with_remote();
    create_jflow_config(repo_dir.path());

    std::process::Command::new("jj")
        .args(["describe", "-m", "Test change"])
        .current_dir(repo_dir.path())
        .output()
        .expect("Failed to describe");

    // Create bookmark with slashes (common pattern)
    std::process::Command::new("jj")
        .args(["bookmark", "create", "feature/add-login", "-r", "@"])
        .current_dir(repo_dir.path())
        .output()
        .expect("Failed to create bookmark");

    let mut cmd = Command::cargo_bin("jf").unwrap();
    cmd.current_dir(repo_dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("feature/add-login"));
}
