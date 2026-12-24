# Instructions for agents working in this repo

## Worktrees are ephemeral

A worktree under `.claude/worktrees/` can be deleted at any moment, without
warning, by the user, the app or another session. This has already killed a
training run midway and destroyed the only copies of the detector's
checkpoints.

- **NEVER depend on another worktree.** Don't run its Python environment or
  binaries, don't read models, checkpoints or data from it, and don't symlink
  into it. If you need something that is only there, copy it out first and
  use the copy. Make your own environment (`uv sync` in `ml/`).
- **NEVER leave the only copy of something important in a worktree**, your
  own included. That means whatever git doesn't hold and would take real time
  or work to make again: checkpoints, exported models, training logs, the
  evaluation results behind reported numbers.
- **Copy such artifacts to the main checkout as soon as they exist**, and
  check that they are there before you call the task done. The main checkout is the
  first entry of `git worktree list`. Checkpoints and logs go in its
  `ml/runs/<name>/`, which is git-ignored. Use a new name for each run and
  don't overwrite what is there.
- Scratch and temporary directories are no safer than worktrees.
- During a long run, save often, and copy what it saves out as it goes, not
  only at the end.

Checkpoints and models are trained on the corpus, which can't be
redistributed (see `ml/README.md`): keep them local, never commit them, and
publish a model only when the user asks.

## Try the app headless

**Don't take over the user's computer to test or look at the app.** No computer
use, no clicking, typing or taking screenshots on their screen, unless they ask
for it. Everything needed runs in the background, also while the screen is
locked. In `crates/transcribr-app`, after `npm run build`:

- **The window**: `npm run smoke`, headless Chrome with a stand-in for the Rust
  side. Extend it with what you add. To see a screen, have headless Chrome save
  a picture (`--screenshot=file.png`) and look at that.
- **The real app**, with its webview, commands, windows and files (macOS):
  `npm run trial -- steps.js [file…]`. It uses a build and settings of its own.
  Keep the steps in your scratch directory.
- **MuseScore**: its command line (`mscore -o out.musicxml in.mscz`), not its
  window.

Say plainly what can't be checked that way, such as the system's open and save
dialogs, and leave it to the user. Stop only processes you started.
