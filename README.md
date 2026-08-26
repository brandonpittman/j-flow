# jflow (jf) — a workflow tool for Jujutsu

A radically simple workflow tool for [Jujutsu](https://github.com/martinvonz/jj) that makes patch-stack development with GitHub effortless.

## Philosophy

**Query, don't track.** jflow has zero state files — it queries jj directly using revsets. Your stack is always `::@ ~ ::main@origin`.

**You place the bookmarks.** A bookmark is a pull request boundary, and that is already how jj works: `jj git push` pushes each bookmark and carries the commits up to it. Five changes with bookmarks on the 2nd and 5th are two pull requests. jflow does not invent bookmarks, prompt for names, or prefix them — it adds the GitHub half.

**Pushed is history.** Anything that reaches the remote is immutable. jj refuses to rewrite it, so a push only ever adds to a branch or fast-forwards it. There is no force-push mode to choose, because there is no rewrite to force.

**Four commands.**

| Command | Does |
| --- | --- |
| `jf` / `jf status` | Show the stack with PR state |
| `jf push` | Push bookmarks, open PRs, link them into a GitHub stack |
| `jf prune` | Clean up after PRs merge |
| `jf init` | Set up the repo |

## Installation

### Prerequisites

- [Jujutsu (jj)](https://github.com/martinvonz/jj)
- [GitHub CLI (`gh`)](https://cli.github.com/) with the stacked-PR extension:
  ```bash
  gh extension install github/gh-stack
  ```
- A **colocated** jj repository (`jj git init --colocate`, the default). `gh` resolves the repository through git, so a `--no-colocate` repo cannot talk to GitHub at all.

### Install

```bash
cargo install jflow   # installs the `jf` binary
```

## Quick start

```bash
jf init                        # configure the repo

jj new -m "Add the API"        # do some work
jj bookmark set api -r @       # this is a pull request

jj new -m "Add the UI"         # more work, stacked on it
jj bookmark set ui -r @        # so is this

jf push                        # both branches, both PRs, one stack
```

When the bottom PR merges, GitHub rebases and retargets the one above it. Fetch to pick that up, then clean out what merged:

```bash
jj git fetch
jf prune
```

## Commands

### `jf status`

Shows the stack, each change's bookmark, and how it stands against the remote. Runs as bare `jf` too.

### `jf push`

```bash
jf push              # push the whole stack
jf push -r <revset>  # push only the given revset
jf push -b api       # push only this bookmark
jf push -n           # dry run
```

Per run, bottom to top:

1. Ensures the primary branch exists on the remote.
2. Pushes every bookmark in the stack in a single `jj git push`. jj reports each one as an add, a fast-forward, or a sideways move, and refuses any whose remote moved since your last fetch.
3. Opens a pull request for any bookmark without one, based on the nearest bookmarked ancestor — or the primary branch for the bottom of the stack.
4. Links them into a [GitHub stack](https://docs.github.com/en/pull-requests/get-started/about-stacked-prs) with `gh stack link`.

Changes without a bookmark are not skipped — they are carried by the pull request of the nearest bookmarked descendant, which is what `jj git push` does anyway.

If the repository does not have stacked pull requests enabled, the link step says so and the individually based pull requests stand on their own.

### `jf prune`

```bash
jf prune             # clean up every merged PR
jf prune api         # clean up one bookmark
jf prune -n          # dry run
```

Fetches, then for each bookmark whose PR has merged: deletes the bookmark locally and on the remote, and abandons the commits it left stranded — the ones on neither the trunk nor any bookmark still in play.

The order matters. A commit is immutable *because* a remote bookmark points at it, so the bookmark has to go before the commits can be abandoned. Abandoning them rebases anything still sitting on top, so unpushed work moves rather than goes with them.

There is no rebase step: when a lower PR merges, GitHub rebases the branches above it server-side, and `jj git fetch` adopts that result.

### `jf init`

```bash
jf init                # interactive
jf init --defaults     # skip prompts
jf init --local        # force a local .jflow.toml even if ~/.jflow.toml exists
jf init --github       # also create the GitHub repo (uses gh)
```

Refuses a non-colocated repository, detects your primary branch and remote, writes `.jflow.toml`, and sets the repo's immutability policy:

```toml
revset-aliases."immutable_heads()" = "builtin_immutable_heads() | remote_bookmarks()"
```

jj's own default leaves tracked remote bookmarks mutable — which is every bookmark jflow creates. With this set, amending or rebasing something you have pushed fails:

```
Error: Commit 715afed2 is immutable
Hint: This operation would rewrite 1 immutable commits.
```

To bring your stack up to date with a moved trunk, merge it in rather than rebasing onto it. `--ignore-immutable` exists if you genuinely mean to rewrite published history; jflow never passes it for you.

## Configuration

`.jflow.toml` in the repo, or `~/.jflow.toml` for global defaults. Local values win.

```toml
[remote]
name = "origin"
primary = "main"

[github]
merge_style = "squash"    # "squash", "merge", or "rebase"
stack_context = true      # add stack info to PR descriptions

[display]
theme = "catppuccin"      # catppuccin, nord, dracula, default
icons = "unicode"         # unicode, ascii, nerdfont
show_commit_ids = false
```

## Merging

`gh pr merge` does not work on stacked pull requests. Use:

```bash
gh stack merge --yes            # merge the whole stack, atomically
gh stack merge 42 --yes         # merge everything up to and including PR #42
```

Then `jj git fetch` and `jf prune`.

## Limitations

GitHub's stacked pull requests are in public preview. They are same-repository only (no cross-fork stacks), and each stack is strictly linear — one parent, one child.

## License

See [LICENSE](LICENSE).
