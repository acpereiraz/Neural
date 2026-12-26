# Changelog

## 0.4.2 - 2026-12-25

### Fixed
- The conversation and the Brain show the AI that really classifies the task. They still said Gemini after the change to ChatGPT Luna.
- The longer agent names no longer cover each other in the Brain.

### Changed
- The README screenshots show the current agents.

## 0.4.1 - 2026-12-23

### Removed
- The previous Python and Electron version and its design documents. The last source is in the `v0.4.0` tag.

### Changed
- All tests run with `cargo test` and no longer need Python.
- New default agents: ChatGPT Luna, Terra and Sol take levels 1 to 3, Gemini Hydrogen takes 4 to 6 and Claude keeps
  7 to 9. Luna classifies the tasks. Profiles that define their own `tiers` or `orchestrator` keep them.
- In the default permission mode, Claude can run test commands. They run without a sandbox.

### Fixed
- A Gemini turn that ended on a denied action is no longer marked as done. The task goes to the next AI.
- Gemini receives the list of project files, because it cannot list them in the default mode.
- The offline message no longer tells you to run the old Python server.

## 0.4.0 - 2026-12-22

### Changed
- Neural is now a native Rust app for Windows. The core, the command line (`neural-cli`), the local server and the window no longer need Python, Node.js or Electron.
- The interface is the same page, shown through the Windows WebView2 runtime.
- The Rust app keeps its own profile. `neural-cli --import` copies the history of a previous one.

### Kept
- The Python and Electron version stays in the repository as the reference for the tests.

## 0.3.1 - 2026-12-14

### Fixed
- Title bar menus stay above the window resize handles, so they can be clicked near the edges.

## 0.3.0 - 2026-12-14

### Added
- Plan balances: remaining usage, reset times and local token usage per provider in the desktop app.
- Claude status line shows the five-hour and weekly reset countdowns; limits refresh automatically on Windows through the local usage panel.
- Automatic routing balances tasks across providers using plan windows and active load, and shows live priorities and reserve reasons.
- File and Edit menus in the title bar.

### Changed
- Compact routing icons in the plan balances.
- Brain graph edges are smoother (postprocessing with multisampling).

## 0.2.0 - 2026-12-12

### Added
- Strategies resume from the last completed step after a crash.
- Interrupted integrations report which files were applied, not applied or edited afterwards.
- Queued tasks are resubmitted once after a restart.
- Keyboard, Narrator, 200% zoom and Windows high-contrast improvements.
