<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/logo-dark.svg">
    <img alt="x100" src="docs/media/logo-light.svg" width="260">
  </picture>
</p>

<h3 align="center">The agentic management environment</h3>

<p align="center">
  Run teams of coding agents as an organisation. You talk to one project lead; it plans the work, forms a team and reports back.
</p>

<p align="center">
  <a href="https://github.com/calm-logic/x100/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/calm-logic/x100/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-white?style=flat-square&labelColor=0a0a0b"></a>
  <img alt="Rust 1.99" src="https://img.shields.io/badge/rust-1.99-white?style=flat-square&labelColor=0a0a0b&logo=rust">
  <img alt="Built and run on Linux under WSL2; macOS unchecked" src="https://img.shields.io/badge/runs%20on-Linux%20%28WSL2%29-white?style=flat-square&labelColor=0a0a0b">
  <a href="https://x100.dev"><img alt="x100.dev" src="https://img.shields.io/badge/site-x100.dev-white?style=flat-square&labelColor=0a0a0b"></a>
</p>

<p align="center">
  <img src="docs/media/opening.gif" alt="The x100 desktop app opening on a new project: a drop of glass opens into the window, and the brief waits for you" width="860">
</p>

---

## Contents

- [Why x100](#why-x100)
- [Features](#features)
  - [One project lead per project](#one-project-lead-per-project)
  - [A real organisation, live](#a-real-organisation-live)
  - [Everything in one window](#everything-in-one-window)
  - [Bring your own agents](#bring-your-own-agents)
  - [Stay in the loop, or out of it](#stay-in-the-loop-or-out-of-it)
  - [Strict security](#strict-security)
  - [Skills and reflection](#skills-and-reflection)
  - [Fast by construction](#fast-by-construction)
- [Status](#status)
- [Getting started](#getting-started)
- [How it is built](#how-it-is-built)
- [Documents](#documents)
- [Contributing](#contributing)
- [License](#license)

## Why x100

One person can direct one coding agent well. Ten is hard, and a hundred is impossible without structure. x100
gives agents the structure people use: a project lead who owns the project, leads who own an area, and workers who do
the work. You talk to the project lead and can follow or steer individual tasks.

The name is the goal: one builder in effective control of 100 agents or more.

## Features

### One project lead per project

Write a brief, attach what you have, and send it. The project lead plans the work, writes the business requirements,
splits them into tasks and reports back. It asks you only what it cannot decide, and an open question waits
in the chat until you answer it.

Your first message starts a conversation. Click **+** beside the project name to start another. Each has its own
history, drafts and questions. All share the same team and task board. Agents can start a conversation too,
with your approval when the project settings require it.

<p align="center"><img src="docs/media/brief.gif" alt="A new project: the builder sends a brief, and the project lead answers and asks one question" width="860"></p>

### A real organisation, live

The number beside the agent icon in chat opens the list of subagents. Pick one to open its thread beside
the conversation. Each thread keeps its own draft. The task link at the top stays visible as work scrolls by.

<p align="center"><img src="crates/x100-app/screenshots/threads-subagent.png" alt="Lead chat beside a subagent's thread in its own tab" width="860"></p>

### Everything in one window

Open a file in a tab and click a folder in its path to browse nearby files. Click **main** for the project's
Git history or the commit ID to see what changed. Close the last tab to give chat the full width. The icons
for the project views and the pause button stay in the chat header.

<p align="center"><img src="crates/x100-app/screenshots/project-chats.gif" alt="Starting a project, switching conversations, browsing folders and Git history, then closing the last tab" width="860"></p>

### Bring your own agents

x100 runs the agent harnesses you already have, on the logins you already have, subscriptions included.
Claude Code and Codex come first, and any other harness plugs in through one interface. Each agent's connection
runs in a terminal of its own that you can watch.

For every task x100 picks the cheapest model you allow that meets the effort the task needs. When a connection
crashes, hangs or runs out of context, x100 starts another, from another provider if need be, and the work
carries on where it stood. That handoff is tested on a scripted harness posing as two providers; between the real
Claude Code and Codex it has not been run yet (see [Status](#status)).

<p align="center"><img src="docs/media/connections.gif" alt="The table of live connections, with each agent's harness, model, effort, machine and cost, then an agent's live terminal" width="860"></p>

### Stay in the loop, or out of it

A gate rates what an agent is about to do outside its sandbox (x100's own tools, merges and outbound requests)
with a kind and a risk level: rules first, and a decision model you connect for what the rules miss. One
setting, "Ask me about", decides which wait for you: nothing, high risk only, medium and up, or every decision.
A held action says what it is and why it was flagged, with Approve and Deny. With no decision model connected,
nothing is classified: reads the rules miss go through and writes are held (see [Status](#status)).

<p align="center"><img src="docs/media/loop.gif" alt="Held decisions waiting for approval, the four settings of Ask me about, and the credentials form" width="860"></p>

### Strict security

- **Sandboxes.** Every agent runs in its own sandbox with its own files, processes and network rules. A
  destructive command reaches only the sandbox.
- **Credentials stay out of reach.** Agents hold references to credentials, never their values. The real
  credential is added to a request outside the sandbox, so a secret never enters an agent's context,
  transcript or log.
- **High-risk actions wait.** Anything flagged is paused until you answer, then resumed or dropped.

### Skills and reflection

x100 ships one machine-wide skills library with per-project overrides, stored in git repositories under the daemon's
data directory, plus read-only skill assets mounted into every sandbox at `/x100/skills/<skill>`. In the macOS sandbox,
Seatbelt, which has no mounts, the assets are shown read-only at their real path under the data directory instead, and the
agent is told that path. Built-in skills (`executive-summary`, `build-and-verify`, `design`, `brand-kit`,
`brand-voice`, `orchestrate-plan` and `orchestrate`) seed on startup and refresh when shipped text changes unless the
builder edited them. The two orchestration skills come with a small helper program at
`/x100/skills/orchestrate/orchestrate-helper`, or beside the other assets at their real path in Seatbelt, that checks a
plan graph and keeps its claims and state outside the checkout. On request, or on outcome signals, the project lead
reflects: it reads the log across leads and workers, improves project skills, writes new ones, and proposes changes to
the team. Reflection commits project skill edits directly.

<p align="center"><img src="docs/media/evolve.gif" alt="The project lead's own page in the x100.dev demo: what it remembers from the project, then its skills" width="860"></p>
<p align="center"><sub>From the interactive demo at <a href="https://x100.dev">x100.dev</a>.</sub></p>

### Fast by construction

The interface and the backend are both Rust, with no browser engine in the app's own interface. The desktop
app is drawn with GPUI. A terminal interface shows the same projects, chat and tabs, because every client is
a view onto the same local daemon.

**Measured figures.** These come from one scripted project of 20 agents, run on the fake harness, which calls no
model and spends nothing. Each figure is read on its own basis:

- Daemon memory is `VmHWM`, the daemon's peak resident memory over its whole life, read when the run ends. It is not
  limited to the run.
- Agent memory is the largest sum of the resident memory (`VmRSS`) of the processes the daemon had running, sampled every
  50 ms from just after the brief's send returns until the run is finished. It counts shared pages more than once and can
  miss a spike shorter than a sample.
- Daemon CPU is the change in its own user and system time over that same window.
- Agent CPU is the change over that window in the CPU the daemon has reaped from its children. The kernel credits a
  child's CPU when the daemon waits for it, so this can include CPU a child used before the window began, and it leaves
  out any child still alive at the end, such as a warm connection.

| | Daemon | Agent processes |
|---|---|---|
| Peak memory | 38 to 39 MB (`VmHWM`) | 93 to 97 MB (sampled), at most 66 processes at once |
| CPU in the window | 0.72 to 0.77 s (own time) | 3.20 to 3.56 s (reaped children) |

The workload is a project lead, one lead and 18 workers building an 18-part project. Six connection slots are available, so 24 to
26 connections start and 17 to 20 starts wait for a slot. The run takes 4.3 to 4.6 s of wall time. The ranges are four
runs of a release build on Linux under WSL2 (kernel 5.15, 32 cores, bubblewrap sandboxes available). The one-minute
load average at the start of each run was 5.6 to 6.7, from other work on the machine. Not verified on macOS or the
Windows client. Figures for a real provider are not yet measured.

To reproduce, run the following and read the lines that begin `TWENTY`:

```sh
X100_SKIP=browser,containers cargo test --release -p x100d --test capacity twenty_agents_run -- --nocapture
```

## Status

Version **0.1.0** establishes the daemon storage baseline. Future upgrades must preserve projects and
their history. Update the daemon and clients together.

x100 is in active development. Milestones M0 to M16 of the v1 plan are built and
accepted, and a real end-to-end run on live logins has passed: from a one-line brief to a deployed site. The
last milestone, hardening and release, is next. `docs/STATUS.md` has the detail, milestone by milestone, and is
the authority where this page and it differ.

What has not been shown yet:

- **Teams on real models.** The real end-to-end run used Codex, and its brief was small enough that the project lead
  worked alone. Teams of leads and workers have run only on the scripted harness and fake models.
- **Handoff between real harnesses.** A connection killed mid-task and taken over by another provider's is tested on
  the scripted harness posing as two providers. With the real Claude Code and Codex it has not been run.
- **A real decision model.** No call to a real decision model has been made, so each adapter's request shape is
  unconfirmed. With no decision model connected, nothing is classified. The shell commands an agent runs
  inside its sandbox are not rated by the gate at all; the sandbox is their containment.
- **macOS.** x100 is built and run on Linux under WSL2. macOS is a target, but nobody has run the app or the
  daemon on a Mac. Hosted CI builds and runs the tests on macOS, and does not cover the sandbox, the keychain or
  GPUI there.

The GIFs above, apart from the one marked as the demo, are the real app, captured during scripted test runs.
Their model names, such as `fake-brief`, belong to the scripted harness that the tests run on.

## Getting started

x100 has been built and run on Linux under WSL2 (Ubuntu). On native Linux, hosted CI builds it and runs the
tests, sandbox included, but nobody has run the app there by hand. macOS is a target: hosted CI builds and tests
there, but nobody has run the app or the daemon on a Mac, and the container sandbox macOS needs is unchecked. See
[Status](#status).

You need [rustup](https://rustup.rs); it installs the pinned toolchain from `rust-toolchain.toml` on first use.
On Linux the app and the sandbox also need a few system packages:

```sh
sudo apt-get install pkg-config libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev \
  libwayland-dev libfontconfig-dev libvulkan1 bubblewrap
```

On macOS agents' sandboxes are designed to be containers, so Docker or a compatible runtime would be needed
instead of bubblewrap. That backend has not been checked on macOS.

Agents record their finished work as a GIF with Google Chrome or Chromium, which x100 looks for on the path, in
the usual places and in `CHROME`. Without one, a recording fails and says what to install, and the tests that need
a browser are passed over. Checked with Chromium 156 under WSL2; not verified on macOS.

```sh
git clone https://github.com/calm-logic/x100.git
cd x100
cargo build --workspace --release

./target/release/x100-app   # the desktop app
./target/release/x100       # the terminal interface
```

Either client starts the daemon, `x100d`, if it is not already running.

An outside agent can be the builder too. `x100-mcp` serves the builder's tools over MCP, so Claude Code can run a
project while you watch it in the app. Register it with `claude mcp add x100 -- <path>/x100-mcp`; see
[`docs/MCP.md`](docs/MCP.md).

The Preview tab and browser tabs show web pages inside the app through a helper, `x100-preview`, that the workspace
build leaves out. On Linux it needs WebKitGTK; the app finds it beside its own executable:

```sh
sudo apt-get install libwebkit2gtk-4.1-dev
cargo build --release -p x100-preview --features webkit
```

Without it the tab says why and opens the page in your browser.

The checks CI runs on Linux and macOS use the pinned test runner in
[CONTRIBUTING.md](CONTRIBUTING.md).

```sh
cargo build --workspace
scripts/test.sh
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

## How it is built

A local daemon owns the projects and runs the agents. The desktop app and the terminal interface are clients
of it, so every client shows the same state. The workspace has one crate per area:

| Crate | What it does |
|---|---|
| `x100-core` | Domain types, events and state machines: the contract every other crate builds on |
| `x100-store`, `x100-proto` | The event store, and the protocol between daemon and clients |
| `x100d`, `x100-client` | The daemon, and the library clients use to reach it |
| `x100-orch` | Orchestration: agents, delegation, waiting and handoff |
| `x100-harness` | Adapters for agent harnesses, including terminal adapters on local logins, and the connections they run |
| `x100-router` | Picks a harness, model and effort for each task, keeps budgets and reuses warm connections |
| `x100-jobs` | The real clock, and scheduled jobs: scheduling, cancelling and firing them through the event log |
| `x100-sandbox`, `x100-vault` | Sandboxes, and the vault and proxy that keep credentials out of them |
| `x100-seatbelt` | On macOS, tells which processes a sandbox holds, so that ending it ends them all |
| `x100-gate` | Classifies every action and holds the ones that need you |
| `x100-integrations` | Integrations, with Homebox and GitHub first |
| `x100-remote` | Runs commands on another machine over SSH, ends them with the processes it can find, and says what it could not end |
| `x100-recorder` | Records finished work as a GIF with a headless Chrome or Chromium on your machine |
| `x100-skills` | Skills library, project overrides and embedded read-only skill assets |
| `x100-orchestrate` | The orchestration helper: checks a plan graph and keeps atomic claims and state for a coordinating agent |
| `x100-app`, `x100-tui` | The desktop app and the terminal interface |
| `x100-mcp` | The builder's MCP server: an outside agent, such as Claude Code, does what the builder does |
| `x100-preview` | The helper that shows web pages inside the app, in the Preview tab and browser tabs |
| `x100-bench` | The benchmark's runner, and the program that plays a task's hidden suite in a browser |

## Documents

The design lives in `docs/` and changes with the code:

- [`PRODUCT.md`](docs/PRODUCT.md): what x100 does, feature by feature, and what is in v1.
- [`ARCHITECTURE.md`](docs/ARCHITECTURE.md): how it is built, and which choices are decided.
- [`V1_PLAN.md`](docs/V1_PLAN.md): the milestones and the check each must pass.
- [`STATUS.md`](docs/STATUS.md): what is built, how it was checked, and what is next.
- [`MCP.md`](docs/MCP.md): the builder's MCP server, and how to register it with Claude Code.

## Contributing

Issues and pull requests are welcome. [`CONTRIBUTING.md`](CONTRIBUTING.md) explains how to set up, what a good
change looks like and how it is reviewed. [`AGENTS.md`](AGENTS.md) has the house rules, written for people and
coding agents alike.

## License

[MIT](LICENSE). x100 is free and open source.
