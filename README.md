<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
  <img src="docs/assets/logo-light.svg" alt="Neural" width="320">
</picture>

**Three AIs, one brain, no API keys.**

Gemini, ChatGPT and Claude working as a team, paid for by the subscriptions you already have.

[![MIT License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-CE422B)](native/)
[![Windows x64](https://img.shields.io/badge/platform-Windows%20x64-0078D4)](#installation)
[![Gemini × ChatGPT × Claude](https://img.shields.io/badge/Gemini%20%C3%97%20ChatGPT%20%C3%97%20Claude-one%20brain-8A2BE2)](#how-it-works)
[![Tests](https://img.shields.io/badge/tests-51%20passing-brightgreen)](native/tests/)

**Neural is now a native Rust app.** One 11 MB executable for the app and one for the command line, with no Python, Node.js or Electron. [What changed](#built-in-rust)

**English** · [Português](README.pt-BR.md)

[Numbers](#what-we-measured) · [How it works](#how-it-works) · [Install](#installation) · [Commands](#commands) · [FAQ](#faq) · [Limits](#honest-limits)

</div>

---

## Screenshots

The desktop app, with a demo run. Gemini classified the task, escalated it, and Codex and Claude finished it.

![Conversation with the live diff and tests](docs/screenshots/conversation.png)

| The Brain: the route each task took | Settings: effort per agent |
|---|---|
| ![Brain view with the active route](docs/screenshots/brain.png) | ![Settings, agents and models](docs/screenshots/settings.png) |

---

## What we measured

Before the feature list, the numbers. All of them were measured on a single machine with the real CLIs, and
they are orders of magnitude, not a benchmark.

**1. Every CLI call has a fixed toll.** Cost of just answering `pong`:

| CLI / model | Tokens per call | Note |
|---|---:|---|
| Claude Haiku (`claude -p`) | 23,089 | 23,040 are Claude Code's system prompt (cached for 1 h) |
| Gemini Hydrogen (`agy`) | 10,055 | |
| ChatGPT Sol (`codex exec`, effort low) | 4,237 – 6,587 | measured with `gpt-6.2-sol` at effort low |

The lesson that guided the whole project: **the savings come from making fewer calls**, not from squeezing
the prompt.

**2. Classifying is cheap, and sometimes free.** About 16k tokens per task on Luna, most of them cached: around
US$0.0004 at API prices. The same task again hits the cache and costs **0**.

**3. The rubric gets the size of the problem right.** Real classification of 6 tasks, the same level in two runs:

| Task | Level | Who takes it |
|---|:---:|---|
| List the `.py` files | 1 | ChatGPT Luna |
| Rename a variable in `utils.py` | 2 | ChatGPT Terra |
| Script that turns a CSV into a bar chart | 2 | ChatGPT Terra |
| JWT auth on an existing Flask API, with tests | 3 | ChatGPT Sol |
| Django monolith → microservices with queues and observability | 9 | Claude Opus |
| Compiler for a new language, with optimizer and GC | 9 | Claude Opus |

**4. It costs less than one strong model for everything, but does not always use fewer tokens.** We ran 12 small
Python tasks with hidden checks, from a question to a cron parser. Cost is what the same tokens would cost at API
prices in December 2026. Subscriptions do not publish how they count quota, so it is only an approximation.

| Who did the 12 tasks | Correct | Cost per round | Tokens per round |
|---|:---:|---:|---:|
| **Neural** | 24 of 24 | US$0.53 | 1.40M |
| Neural before this change | 10 of 12 | US$4.63 | 1.50M |
| Only ChatGPT Sol | 20 of 20 | US$0.62 | 1.44M |
| Only Claude Sonnet | 12 of 12 | US$2.17 | 1.97M |
| Only Claude Opus | 12 of 12 | US$3.38 | 1.20M |
| Only Gemini Hydrogen | 9 of 12 | US$0.70 | 0.55M |
| Only ChatGPT Luna | 18 of 20 | US$0.03 | 1.23M |

- Against Opus alone it cost 84% less, with 17% **more** tokens. Against Sol alone, only 14% less.
- The models were chosen from the first 8 tasks. The other 4 were new, and the result held on them.
- Each task ran once or twice, and none reached Claude or needed to escalate. Large projects were not measured.

**5. Escalation with a ceiling.** At most **4 attempts** per task. An earlier design could reach 8.

**6. A timeout that actually kills.** On Windows, killing only the npm `.cmd` shim left `node` alive, editing
files and holding the pipe. The old code hung for **30 s**; now it kills the whole process tree in **~2 s**.

---

## Why it exists

You pay for Google, ChatGPT Plus and Claude Pro. In practice you use one at a time: open three terminals,
paste the same task, and burn Opus to rename a variable because that was the tab you had open.

Neural is the colleague who looks at the task, decides who should do it, and only calls the expensive one when
the cheap one can't cope.

| Before | With Neural |
|---|---|
| You pick the AI by gut feeling | The orchestrator scores the task from 1 to 9 with a rubric |
| Opus to list files | Luna to list files, Opus for the compiler |
| Failed? You copy the error to another AI | The task climbs by itself, carrying only the failure reason |
| Claude quota ran out mid-afternoon | The AI without quota is skipped and paused, no call wasted |
| One task at a time | Several in parallel, or one big task split into parts |
| API keys, credits, surprise bills | The official CLIs, logged into your subscription account |

---

## How it works

```mermaid
flowchart TD
    T["Task"] --> C{"Classification cache?"}
    C -- "yes (0 tokens)" --> L["Level 1-9"]
    C -- "no" --> O["Orchestrator: ChatGPT Luna + rubrica.md"]
    O --> L
    L -->|"1-3"| A["ANGEL · ChatGPT<br/>Luna · Terra · Sol"]
    L -->|"4-6"| R["ARCHANGEL · Gemini<br/>Hydrogen Low · Medium · High"]
    L -->|"7-9"| S["SERAPH · Claude<br/>Haiku · Sonnet · Opus"]
    A -- "failed, empty or ESCALAR:" --> R
    R -- "failed, empty or ESCALAR:" --> S
    S -- "Haiku or Sonnet failed" --> X["Opus: last chance"]
    A & R & S & X --> OK["Answer"]
```

**Classification.** The orchestrator is a very cheap model (ChatGPT Luna). It reads
[`rubrica.md`](rubrica.md) and returns `{"level": N}`. It runs outside your project, so it doesn't go reading
files for nothing. If it returns nothing usable, the task goes to level 5 and escalation fixes it if needed.

**The nine agents.** Three tiers, three strengths each:

| Level | Tier | AI | Agent | Model / setting |
|:---:|---|---|---|---|
| 1 | Angel | ChatGPT | Luna | `gpt-6-luna`, effort medium |
| 2 | Angel | ChatGPT | Terra | `gpt-6.1-terra`, effort low |
| 3 | Angel | ChatGPT | Sol | `gpt-6.2-sol`, effort medium |
| 4 | Archangel | Gemini | Hydrogen Low | `gemini-4-hydrogen-low` |
| 5 | Archangel | Gemini | Hydrogen Medium | `gemini-4-hydrogen-medium` |
| 6 | Archangel | Gemini | Hydrogen High | `gemini-4-hydrogen-high` |
| 7 | Seraph | Claude | Haiku | `--model haiku` |
| 8 | Seraph | Claude | Sonnet | `--model sonnet` |
| 9 | Seraph | Claude | Opus | `--model opus` |

**Escalation at the same strength.** If the agent fails, returns empty, or answers `ESCALAR: <reason>`, the
task jumps to the **next AI at the same strength**: Terra → Hydrogen Medium → Sonnet (and Sol → Hydrogen High → Opus). On Claude,
the last chance is Opus. The next AI receives only the failure reason, not the whole output: it doesn't redo
the diagnosis or pay for it.

**Infrastructure failure is not the task's fault.** Quota exhausted, login missing or CLI absent: Neural skips
that AI without passing the error along as a "reason". On quota errors the AI is paused for
`quota_cooldown_minutes` (30 by default), and the next runs don't even try to call it.

**Language.** Agents answer in the language the task was written in.

**What goes in each agent's prompt,** in this order: the enabled skills, the relevant slice of the project map
(if graphify is present), the team rule (`ESCALAR:`), the task and, if applicable, the previous failure reason.

### Orchestration models

The `strategy` defines *how* the team works on a task. Pick it on the command line (`--strategy NAME`), in the chat
selector or in Settings. The models live in `strategies`:

| Model | What it does |
|---|---|
| `hierarquia` (default) | The original: score 1 to 9, the right AI, climbs if it fails |
| `economia` | Always starts at Luna, no triage: doesn't pay for classification |
| `dupla` | The executor does it, Claude Sonnet reviews, fixes and runs the tests |
| `ataque-defesa` | The builder builds, the attacker (Sol) tries to break it, the defender (Sonnet) fixes it |
| `conselho` | Sol + Hydrogen Medium + Sonnet answer in parallel without editing; Opus judges. The most expensive |

Each step receives the previous step's result, and the run stops at the first step that fails. To write your
own, use Settings, Orchestration (the JSON is validated before saving). Each step has
`name`, `level` (1-9 or `"auto"`) or `levels` (a list, to run in parallel) and, optionally, `role`:

```json
"revisao-dupla": {
  "description": "Gemini does it, Claude reviews.",
  "steps": [
    { "name": "Executor", "level": 2 },
    { "name": "Revisor", "level": 8, "role": "REVISOR. Corrija bugs e rode os testes." }
  ]
}
```

```bash
neural-cli "refactor utils.py" --strategy dupla
```

### Multitasking

```bash
# three tasks, each classified and routed to its own AI, at the same time
neural-cli "document utils.py" "create tests for parser.py" "review the README"

# one big task: the orchestrator splits it into independent subtasks and runs them in parallel
neural-cli --plan "add login, password recovery and a profile page"
```

Up to `max_parallel` runs go together (3 by default); the rest wait in the queue. With `--plan`, the
orchestrator generates at most `plan_max_subtasks` parts. Each one edits its own copy of the project, and
Neural merges them at the end. An interrupted plan continues with `--resume ID` or the Resume button.

### Skills

`SKILL.md` files injected into all three AIs, so they all follow the same rules.

- **`neural-core`** is on by default: straight to the point, smallest complete change, run the tests before
  saying "done", close with one line about what was left out.
- **The hub** ([`skills/hub.json`](skills/hub.json)) is a curated list: ponytail, ECC's rules and
  verification-loop, mattpocock's skills (TDD, bug diagnosis, code review and others), `impeccable` (pbakaus,
  Apache-2.0), `security-audit` (Cloudflare, MIT), `hallmark` (Nutlope, MIT) and `anatomy` (wheresryan22, MIT):
  19 entries in total. **`security-audit`, `hallmark` and `anatomy` are large and cost many tokens per call**;
  the page warns you before you turn them on.
- In Settings, Skills, you can install any `SKILL.md` by GitHub URL. It arrives **off**, and the page
  shows how many tokens it costs per call before you turn it on.

### graphify (optional)

If the project has a `graphify-out/` folder, Neural queries the graph and injects **only the relevant slice**
of the project map (up to `graphify_max_chars`). The agent explores less and spends less. Without graphify,
nothing changes.

```bash
uv tool install graphifyy
```

### The app

Open `neural.exe`. It shows the conversations of each project, the change review and the 3D Brain. The interface
respects `prefers-reduced-motion`.

- **Conversations:** send a task, continue it with the same agent, attach files, stop it or resume a plan.
- **Review:** see the diff and the tests of each run, mark it as reviewed or undo it. Undo keeps later edits.
- **Brain:** the route each task took through the nine agents, live or from history.
- **Plan balances:** what is left in each subscription and when it renews.
- **Terminal & MCP:** what the agents are doing and which MCP servers they can use in each project.
- **Usage:** tokens spent and saved, success rate and spend per day.
- **Languages:** Português, English and Español, with light and dark themes.

---

## Installation

Requirements: **Windows 10 or 11 (x64)** and at least one of the subscriptions. The app uses the WebView2 runtime,
which comes with Windows 11 and with Microsoft Edge on Windows 10. Git is needed for change review, undo and
parallel parts. Without Gemini, another AI or level 5 covers the classification and everything else works.

### 1. The three CLIs

```powershell
irm https://antigravity.google/cli/install.ps1 | iex   # Gemini (Antigravity CLI: agy)
npm install -g @openai/codex                           # ChatGPT (needs Node.js)
irm https://claude.ai/install.ps1 | iex                # Claude Code
```

### 2. Log in with the subscription, not a key

| AI | Command | Account |
|---|---|---|
| Gemini | `agy` | your Google account |
| ChatGPT | `codex login` | "Sign in with ChatGPT" |
| Claude | `claude auth login` | Pro or Max |

> Gemini goes through the Antigravity CLI because the Gemini CLI no longer accepts individual accounts.

### 3. Download and open

Download `Neural-native-0.4.0-x64.zip` from the [latest release](https://github.com/acpereiraz/Neural/releases/latest).
Extract the three executables into the same folder and open `neural.exe`. They are unsigned, so Windows may warn on
first run.

To check the CLIs in a terminal, run this in that folder:

```powershell
.\neural-cli --doctor
```

`--doctor` checks, AI by AI, whether the CLI is installed and logged in.

**Build it yourself.** You need [Rust](https://rustup.rs) 1.92 or newer and the Visual Studio C++ Build Tools. The
package is created in `dist/`:

```powershell
git clone https://github.com/acpereiraz/neural
cd neural
powershell -ExecutionPolicy Bypass -File native/package.ps1
```

### 4. Bring your history from 0.3.1 (optional)

Close both apps and run `.\neural-cli --import "$env:APPDATA\Neural"`. The old profile is only read.

---

## Built in Rust

The core, the command line, the local server and the window were rewritten in Rust, in [`native/`](native/).

- The interface is the same. The app shows [`view.html`](view.html) through the Windows WebView2 runtime, served
  by the Rust core on `127.0.0.1`.
- It was tested with real tasks on Gemini and Claude: automatic classification, parallel plans, stop and resume,
  continue, review and undo. ChatGPT was out of quota during that test, so only the switch to another AI was checked.
- The routing gives the same answers as the previous version in 31,104 scenarios.

The previous version, in Python and Electron, is no longer part of this branch. Its last source is in the
[`v0.4.0` tag](https://github.com/acpereiraz/Neural/tree/v0.4.0). See [docs/RUST-NATIVE.md](docs/RUST-NATIVE.md) (Portuguese) for what was tested and the known limits.

---

## Commands

| Command | What it does |
|---|---|
| `neural-cli "task"` | Classifies, routes and solves in the current folder |
| `neural-cli "task" --cwd C:\project` | Agents read and edit files in that folder |
| `neural-cli "task" --level 7` | Skips classification (one call less) |
| `neural-cli "t1" "t2" "t3"` | Several tasks in parallel |
| `neural-cli --plan "big task"` | Splits into independent subtasks and runs them in parallel |
| `neural-cli "task" --strategy dupla` | Picks the orchestration model |
| `neural-cli --doctor` | Install and login of the 3 CLIs (e-mail masked) |
| `neural-cli --backup-to DEST` | Export the idle local profile into a new directory |
| `neural-cli --restore BACKUP DEST` | Verify the exported files and restore into a new directory |
| `neural-cli --stats` | Tokens per AI, success rate, levels, savings, spend per day |
| `neural-cli --resume ID` | Continues an interrupted plan |
| `neural-cli "task" --estimate` | Estimates the tokens without running |
| `.\neural-cli --import DIR` | Brings the history of a previous profile |
| `cargo test --locked` (in `native/`) | Tests with a fake CLI, no quota spent |

The exit code is `0` when it solves the task and `1` when all attempts fail.

---

## Profile recovery and verification

Close Neural before using the backup commands. The app and `neural-cli` share the profile at `%APPDATA%\Neural Rust Preview`. Set `NEURAL_HOME` or use `--home` for another one. Choose a destination outside the profile. Keep exports private. They contain prompts, attachments, preferences, configuration and Git snapshots. Restoration checks SHA-256 and SQLite integrity. It leaves the original profile and your project files untouched. Absolute paths in old conversations still refer to their original locations.

For structured test results, set `verify_cmd` to a command such as `pytest --junitxml="{junit}"`. Neural substitutes a temporary report path and compares test identities before and after each attempt. A previously active test that disappears or becomes skipped blocks verification. Marking a revision as reviewed records a decision. The edits are already on disk.

`prompt_max_chars` limits the worker prompt. Zero disables the limit. When space runs out, Neural omits the optional project map first and asks to split the task if required instructions still do not fit. The CLI permission check verifies advertised options. The provider remains responsible for enforcing its execution mode.

## Plan balances

Click **Plan balances** above **Local core**. Each bar shows the lowest remaining percentage reported for that provider. Open the panel to compare model groups, windows and local reset times. Neural uses yellow at 30% remaining and red at 10%. The local retry cooldown is independent of the provider reset.

While visible, Neural checks [Agy](https://antigravity.google/docs/cli/commands/usage/) and [Codex](https://developers.openai.com/codex/app-server/) every minute. On Windows, Neural starts a private hidden Claude Code console when the app first becomes visible and every five minutes while visible. It runs the [local /usage command](https://code.claude.com/docs/en/commands), closes the panel and reads the status line. It only confirms the command when it recognizes the English menu entry. Login and workspace trust prompts are left unanswered. If the check fails, Neural can still show the last valid reading. A dash means unavailable. Known tokens cover the last 24 hours across local projects. Verified attempts passed checks and belong to successful runs. Account balances include usage outside Neural.

**Automatic routing.** Neural checks each provider’s applicable windows before assigning work. Its target reserve falls from 40% at the start of a window to 5% near reset, with 22.5% used when timing is unknown. The lowest balance minus reserve wins within each plan. For example, 15% with ten minutes left in a five-hour window is comfortable, but 15% with six days left in the week may redirect work. A long task can still exhaust the plan.

Routing keeps the complexity level or moves up the ladder, accounts for concurrent workers and explains changes in the conversation. A confirmed zero excludes that provider from automatic selection. If no eligible provider remains, the run ends with a quota notice. Missing or expired balances keep the normal order. Explicit levels and resumed sessions bypass balance routing. Standalone CLI runs use Claude’s latest local status line reading.

**Optional interactive status line.** To share 5-hour and 7-day windows from an interactive session, adapt this [Claude Code statusLine](https://code.claude.com/docs/en/statusline) example using the absolute path of `neural.exe`. If a status line already exists, keep its command and pass a copy of the same JSON input to Neural.

```json
{
  "statusLine": {
    "type": "command",
    "command": "\"C:/Apps/Neural/neural.exe\" --statusline"
  }
}
```

Neural saves only normalized limits and the timestamp to `~/.neural/claude-limits.json`. Percentages expire after 15 minutes. Use the same account in the terminal and Neural.

## Configuration

`config.json` holds the defaults and is built into the executables. What you change in Settings goes to
`config.local.json` in the profile, and
only keys that already exist in the defaults, with the same type, are accepted.

| Key | Default | What for |
|---|---|---|
| `timeout_seconds` | `1800` | Maximum time per agent |
| `classify_timeout_seconds` | `120` | Maximum time for classification and planning |
| `max_parallel` | `3` | Simultaneous runs |
| `plan_max_subtasks` | `4` | Maximum parts in `--plan` |
| `cache_classification` | `true` | Reuses the score of repeated tasks |
| `quota_cooldown_minutes` | `30` | Pause for an AI that hit its quota |
| `graphify` / `graphify_max_chars` | `true` / `2000` | Project map in the prompt and its maximum size |
| `skills` | `["neural-core"]` | Enabled skills |
| `strategy` / `strategies` | `hierarquia` / see file | Active orchestration model and the available ones |
| `tiers[].agents[].args` | see file | Model and flags of each of the 9 agents |

Want a different scoring criterion? Edit [`rubrica.md`](rubrica.md), which is plain text, and build again.

---

## Security

- **No API billing.** Before calling the CLIs, Neural removes from the environment the variables that would
  make any of them bill by API, Vertex or proxy: `ANTHROPIC_*`, `OPENAI_*`, `GEMINI_API_KEY`,
  `GOOGLE_API_KEY`, `GOOGLE_CLOUD_*` and the like.
- **Local server only.** The app's page talks to the Rust core on `127.0.0.1`. Every `POST` requires a per-session
  token embedded in the page and a local `Host`: another site open in your browser can't send tasks.
- **Only folders you picked.** The app accepts tasks only for projects chosen in the Windows folder dialog.
- **Skills from GitHub only.** Installation accepts only `github.com/.../blob/...` or
  `raw.githubusercontent.com`, with a validated name and a size limit.
- **Your text stays home.** `neural.db` contains the task text and is in `.gitignore`. Don't publish it.

Agent permissions: the default mode accepts file edits without asking for confirmation, Codex runs commands inside
the `workspace-write` sandbox, and Claude can run only test commands (`pytest`, `unittest`, `npm test`, `cargo test`,
`go test`, `dotnet test`). Those tests run your project's code **without a sandbox**. Gemini runs no commands. You can pick another mode in Settings or with `--permission`. Use `--cwd` on a clean git repository, so you can review and undo what they change.

---

## Honest limits

- **Classification isn't free.** Without cache and without `--level`, each task pays ~10.4k extra tokens.
  For a single trivial task, going straight to one CLI is cheaper.
- **Escalating costs.** Each step is a new call, with the fixed toll from the table above.
- **The score is a model's opinion.** Luna can get the level wrong. Escalation fixes it upward; downward,
  nobody fixes it, and you pay for a Claude where a Gemini would do.
- **`--plan` depends on a good split.** Each part works on its own copy and Neural merges the changes. An agent
  resolves conflicts, but if the orchestrator splits badly, two parts may still need each other.
- **Model names and CLI flags change.** When they do, the fix is in Settings or `config.json`, not in the code.
- **On Windows, `agy`'s prompt goes as an argument**, limited to ~32k characters.
- **Windows only for now.** The native app was tested on Windows 10. It is not signed and has no installer.
- **Each plan's terms of use still apply.** Neural only calls the official CLIs; it doesn't extend anyone's
  quota.

---

## FAQ

**`agy` not found right after installing?**
Open a new terminal: PATH only updates in new sessions. Check with `neural-cli --doctor`.

**Do I need all three subscriptions?**
No. With just one, Neural routes, escalates as far as it can and skips the rest. It's less "team" and more "one
employee with a manager", but it works.

**Why is the orchestrator the weakest Gemini?**
Because it only needs to give a score from 1 to 9. Paying for Opus for that would be hiring a surgeon to take
a temperature.

**Isn't Claude offended to be last?**
It's last because it's the most expensive and its quota the scarcest, not for lack of talent. Think of it as the
specialist who only sees patients with a referral.

**What if all three AIs are out of quota?**
Neural answers "all remaining AIs are out of quota right now" and exits with code 1. It organizes the work;
miracles aren't on the roadmap yet.

**Do the tests spend my quota?**
No. The tests that call an AI use [`fake_cli.rs`](native/examples/fake_cli.rs), a fake CLI that pretends to be each AI,
including when it hangs or runs out of quota.

**Can I swap the models?**
Yes, in Settings, Agents and models. Just don't call Haiku "Opus"; the app won't notice, but
your quota bill will.

**Why not use the APIs, which are simpler?**
Because APIs charge per token, and you already pay a monthly fee. Neural exists to use what's already paid for.

---

## Anatomy

```
native/src/        core, neural-cli, local server and window, in Rust
native/tests/      tests, with a fake CLI in native/examples/
view.html          the interface: conversations, review, settings and the 3D brain
vendor/            fonts and three.js, bundled into the executable
rubrica.md         the orchestrator's 1-9 scoring criterion
config.json        CLIs, 9 agents, orchestration models, timeouts and defaults
skills/            neural-core + hub.json with the curated list
```

Each step becomes a row in the `events` table of `neural.db` (`task` → `classified` → `dispatch` → `result` … → `run_end`),
which feeds the app and `--stats`.

## License

[MIT](LICENSE).
