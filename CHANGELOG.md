# Changelog

All notable changes to jflow will be documented in this file.

## [0.6.2] - 2026-08-26

### 🐛 Fixes

- `jf push` names the undescribed commit that blocks a push, and the bookmark it blocks. `jj git push` carries every commit from the remote's position up to the bookmark, so an undescribed commit anywhere beneath one stops the push — typically the empty commit jj leaves as the working copy after a push, once the next `jj new` has buried it under real work. Previously this surfaced as jj's own message, naming a commit id with no indication of which bookmark it sat beneath. The remedy is now printed with it: `jj abandon` when the commit is empty, `jj describe` when it is not.

## [0.6.1] - 2026-08-26

### 🐛 Fixes

- `jf prune` left the work in progress beside the trunk instead of on it. Abandoning a stranded commit makes jj rebase its descendants onto that commit's parent — the trunk as it stood before the merge — so when the merged pull request had nothing stacked above it, the working copy came to rest as a sibling of the new trunk with the merged change reverted in it. Prune now reattaches every mutable chain that is neither an ancestor nor a descendant of the trunk.

## [0.6.0] - 2026-08-26

### 💥 Breaking Changes

- `jf pull` removed. It fetched and then rebased the stack onto trunk; GitHub performs that rebase server-side when a lower pull request merges, and `jj git fetch` adopts the result. What is left of it is `jj git fetch`.
- `jf wip` and `jf reorder` removed.
- `jf land` is now `jf prune`. GitHub merges the stack — `gh stack merge` — so the command that runs afterwards is named for what it does: delete merged bookmarks and abandon the commits they stranded.
- `jf push --squash` and `--append` removed, along with the `[github] push_style` and `append_prefixes` and `[bookmarks] prefix` config keys.
- `jf push -b <name>` now selects a bookmark to push rather than naming one to create. Bookmarks are yours to place; push no longer creates them or prompts for a name.
- `jf init` refuses a repository initialised with `--no-colocate`. `gh` resolves the repository through git, so without a `.git` directory no pull request or stack operation can run.

### ✨ New Features

- `jf push` links the stack on GitHub with `gh stack link`, which keeps no local tracking state and is built for branches managed by an external tool. A repository without stacked pull requests enabled reports exit code 9; the individually based pull requests still stand.
- `jf init` sets the repository's `immutable_heads()` to `builtin_immutable_heads() | remote_bookmarks()`, so anything pushed is history and jj refuses to rewrite it. jj's own default leaves tracked remote bookmarks mutable, which is every bookmark jflow creates. This is what removed the push styles: with no rewrite possible, a push only ever adds or fast-forwards.
- `jf prune` finds merged pull requests with a single `gh pr list` rather than one `gh pr view` per bookmark.

### 📋 Requirements

- `gh` with the `github/gh-stack` extension (`gh extension install github/gh-stack`)
- A colocated jj repository

## [0.5.2] - 2026-07-08

### 🐛 Fixes

- Config merge: an explicit local `push_style = "squash"` now overrides a global `"append"` (previously "squash" was indistinguishable from "not set" and lost)
- `jf push --squash` reliably resets an append-pushed branch back to the change's single commit, even when the remote moved behind jj's back (e.g. append pushes from another machine) — previously this could silently no-op

### ✨ New Features

- `jf push --squash` prints a hint when config still resolves to append for a bookmark (next plain push would append again)
- `jf status` tags append-style bookmarks with `(append)`

## [0.2.0] - 2024-12-20

### ✨ New Features

**`jf init` - Repository Initialization**
- Interactive setup wizard
- Auto-detects main branch and remote
- Checks for gh CLI availability
- Creates `.jflow.toml` with smart defaults
- `--defaults` flag for non-interactive setup

## [0.1.0] - 2024-12-20

### 🎉 Initial Release

Complete implementation of all core commands for jflow - a beautiful workflow tool for Jujutsu.

### ✅ Implemented Features

#### Commands

**`jf status`**
- Beautiful stack visualization with Unicode/ASCII icons
- Color themes: Catppuccin, Nord, Dracula, Default
- Shows change IDs, descriptions, bookmarks
- Detects working copy
- Provides helpful suggestions
- Queries jj using revsets: `::@ ~ ::main@origin`

**`jf pr <change-id> <bookmark-name>`**
- Creates bookmark with configurable prefix
- Pushes bookmark to remote
- Integrates with `gh` CLI for automatic PR creation
- Adds stack context to PR descriptions
- Falls back to manual PR creation if `gh` not available

**`jf sync`**
- Updates all bookmarks to current commit positions
- Pushes all changes to remote
- Handles jj's stable change IDs correctly
- Dry-run mode for preview
- Clear progress output

**`jf pull`**
- Fetches from configurable remote
- Rebases stack onto main
- Shows updated stack after pull
- Equivalent to `jj git fetch && jj rebase -d main@origin`

#### Core Architecture

**Revset-Powered**
- Zero state files - queries jj directly
- Uses jj's powerful revset language
- Stack is always `::@ ~ ::main@origin`

**Beautiful Output**
- 4 color themes with TrueColor support
- Unicode and ASCII icon sets
- Clean box-drawing characters
- Colored change IDs and status indicators

**Configuration System**
- `.jflow.toml` configuration file
- Customizable revsets, themes, icons
- Bookmark prefix configuration
- GitHub integration settings

**Type-Safe JJ Integration**
- Parses jj JSON output
- Structured Change and Bookmark types
- Error handling with context

### 🎨 Themes & Icons

**Themes:**
- Catppuccin Mocha (default) - Warm pastels
- Nord - Cool arctic palette
- Dracula - High contrast
- Default - Terminal colors

**Icon Sets:**
- Unicode: ●○◆→💡✓✗
- ASCII: *o#->!OKXX

### 🛠️ Technical Details

**Language:** Rust
**Dependencies:**
- clap - CLI parsing
- serde - JSON serialization
- colored - Terminal colors
- console - Terminal utilities
- anyhow - Error handling

**Requirements:**
- Jujutsu (jj) installed
- Optional: gh CLI for PR creation
- Rust toolchain for building

### 📦 File Structure

```
jflow/
├── src/
│   ├── main.rs          # CLI entry
│   ├── config.rs        # Configuration
│   ├── commands/        # All 4 commands
│   ├── jj/              # JJ integration
│   └── ui/              # Rendering & themes
├── Cargo.toml
├── README.md
└── .jflow.toml.example
```

### 🚀 Usage

```bash
# View stack
jf status

# Create PR
jf pr abc1234 my-feature

# Sync bookmarks
jf sync

# Pull & rebase
jf pull
```

### 🎯 Design Principles

1. **Query, don't track** - No metadata files
2. **Revset-first** - Leverage jj's query language
3. **Beautiful by default** - Great UX out of the box
4. **Four commands only** - Radical simplicity
5. **Config optional** - Works with defaults

### 📚 Documentation

- README.md - Complete guide
- QUICKSTART.md - Build instructions
- example-workflow.sh - Demo script
- .jflow.toml.example - Config template

### 🙏 Credits

Inspired by:
- Jujutsu by Martin von Zweigbergk
- Drew Deponte's patch stack methodology
- Steve Klabnik's Jujutsu tutorial
- Catppuccin, Nord, and Dracula color schemes

---

## Future Enhancements (Ideas)

- [ ] GitHub API integration (without gh CLI)
- [ ] PR status querying (approvals, CI)
- [ ] Interactive TUI mode
- [ ] Multi-stack support
- [ ] Auto-cleanup merged bookmarks
- [ ] Conflict visualization
- [ ] Integration tests
- [ ] Homebrew/package distribution
