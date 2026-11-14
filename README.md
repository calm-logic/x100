<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/logo-dark.svg">
    <img alt="x100" src="docs/media/logo-light.svg" width="260">
  </picture>
</p>

<h3 align="center">The agentic management environment</h3>

<p align="center">
  Run teams of coding agents as an organisation. You talk to one CEO; it plans the work, forms a team and reports back.
</p>

<p align="center">
  <a href="https://github.com/calm-logic/x100/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/calm-logic/x100/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-white?style=flat-square&labelColor=0a0a0b"></a>
  <img alt="Rust 1.99" src="https://img.shields.io/badge/rust-1.99-white?style=flat-square&labelColor=0a0a0b&logo=rust">
  <img alt="Linux and macOS" src="https://img.shields.io/badge/platform-Linux%20%7C%20macOS-white?style=flat-square&labelColor=0a0a0b">
  <a href="https://x100.dev"><img alt="x100.dev" src="https://img.shields.io/badge/site-x100.dev-white?style=flat-square&labelColor=0a0a0b"></a>
</p>

<p align="center">
  <img src="docs/media/opening.gif" alt="The x100 desktop app opening on a new project: a drop of glass opens into the window, and the brief waits for you" width="860">
</p>

---

## Contents

- [Why x100](#why-x100)
- [Features](#features)
  - [One CEO per project](#one-ceo-per-project)
  - [A real organisation, live](#a-real-organisation-live)
  - [Everything in one window](#everything-in-one-window)
  - [Bring your own agents](#bring-your-own-agents)
  - [Stay in the loop, or out of it](#stay-in-the-loop-or-out-of-it)
  - [Strict security](#strict-security)
  - [Memory, skills and reflection](#memory-skills-and-reflection)
  - [Fast by construction](#fast-by-construction)
- [Status](#status)
- [Getting started](#getting-started)
- [How it is built](#how-it-is-built)
- [Documents](#documents)
- [Contributing](#contributing)
- [License](#license)

## Why x100

One person can direct one coding agent well. Ten is hard, and a hundred is impossible without structure. x100
gives agents the structure people use: a CEO who owns the project, leads who own an area, and workers who do
the work. You hold one conversation and keep control of everything below it.

The name is the goal: one builder in effective control of 100 agents or more.

## Features

### One CEO per project

Write a brief, attach what you have, and send it. The CEO plans the work, writes the business requirements,
splits them into tasks and reports back. It asks you only what it cannot decide, and an open question waits
in the chat until you answer it.

<p align="center"><img src="docs/media/brief.gif" alt="A new project: the builder sends a brief, and the CEO answers and asks one question" width="860"></p>

### A real organisation, live

The CEO forms a team of leads, and each lead runs its own workers. The Team tab shows the tree. Open any
agent to see its own agents, or what it is doing right now: every turn, tool call and wait, as it happens.
When a driver hands its work to another, the log shows one continuous story.

<p align="center"><img src="docs/media/team.gif" alt="The Team tab: the CEO and three leads, then Tech's workers, Tech's live output, and a research agent's work handed from one driver to the next" width="860"></p>

### Everything in one window

Specs, Tasks, Files, Budget, Log, Preview and Infra each show the same project from a different side. Every
tab is a view of one event log, so nothing disagrees with anything else.

<p align="center"><img src="docs/media/tabs.gif" alt="A tour of the tabs: specs, tasks, raising a task, files, budget, the log, the preview and the infrastructure map" width="860"></p>

### Bring your own agents

x100 runs the agent harnesses you already have, on the logins you already have, subscriptions included.
Claude Code and Codex come first, and any other harness plugs in through one interface. Each agent's driver
runs in a terminal of its own that you can watch.

For every task x100 picks the cheapest driver you allow that meets the effort the task needs. When a driver
crashes, hangs or runs out of context, x100 starts another, from another provider if need be, and the work
carries on where it stood.

<p align="center"><img src="docs/media/drivers.gif" alt="The Drivers table, with each agent's harness, model, effort, machine and cost, then an agent's live terminal" width="860"></p>

### Stay in the loop, or out of it

Classifiers label every action an agent is about to take with a kind and a risk level. One setting, "Ask me
about", decides which wait for you: nothing, high risk only, medium and up, or every decision. A held action
says what it is and why it was flagged, with Approve and Deny.

<p align="center"><img src="docs/media/loop.gif" alt="Held decisions waiting for approval, the four settings of Ask me about, and the credentials form" width="860"></p>

### Strict security

- **Sandboxes.** Every agent runs in its own sandbox with its own files, processes and network rules. A
  destructive command reaches only the sandbox.
- **Credentials stay out of reach.** Agents hold references to credentials, never their values. The real
  credential is added to a request outside the sandbox, so a secret never enters an agent's context,
  transcript or log.
- **High-risk actions wait.** Anything flagged is paused until you answer, then resumed or dropped.

### Memory, skills and reflection

Each agent keeps its memories and skills in a repository of its own, in a documented format, and a skill
written once can be loaded by any agent in the project. On request the CEO reflects: it reads the log of the
last piece of work across every lead and worker, corrects notes the log shows to be wrong, compacts memories,
improves skills and proposes changes to the team. With trial before commit turned on, it first tests a change
in a private lab against real past tasks, and keeps it only if the trial supports it.

The approach builds on research into teams of agents that improve themselves,
[Evolving Agent Teams](https://arxiv.org/abs/2610.36848) (NeurIPS 2026), and on Anthropic's work on
"dreaming", [The components of agent memory](https://www.anthropic.com/research/components-of-agent-memory).

<p align="center"><img src="docs/media/evolve.gif" alt="The CEO's own page in the x100.dev demo: what it remembers from the project, then its skills" width="860"></p>
<p align="center"><sub>From the interactive demo at <a href="https://x100.dev">x100.dev</a>.</sub></p>

### Fast by construction

The interface and the backend are both Rust, with no browser engine in the app's own interface. The desktop
app is drawn with GPUI. A terminal interface shows the same projects, chat and tabs, because every client is
a view onto the same local daemon.

## Status

x100 is in active development and not yet released. Milestones M0 to M16 of the v1 plan are built and
accepted, and a real end-to-end run on live logins has passed: from a one-line brief to a deployed site. The
last milestone, hardening and release, is next. `docs/STATUS.md` has the detail, milestone by milestone.

The GIFs above, apart from the one marked as the demo, are the real app, captured during scripted test runs.
Their model names, such as `fake-brief`, belong to the scripted harness that the tests run on.

## Getting started

You need [rustup](https://rustup.rs); it installs the pinned toolchain from `rust-toolchain.toml` on first use.
On Linux the app and the sandbox also need a few system packages:

```sh
sudo apt-get install pkg-config libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev \
  libwayland-dev libfontconfig-dev libvulkan1 bubblewrap
```

On macOS agents' sandboxes are containers, so Docker or a compatible runtime is needed instead of bubblewrap.

```sh
git clone https://github.com/calm-logic/x100.git
cd x100
cargo build --workspace --release

./target/release/x100-app   # the desktop app
./target/release/x100       # the terminal interface
```

Either client starts the daemon, `x100d`, if it is not already running.

The checks CI runs, on Linux and macOS:

```sh
cargo build --workspace
cargo test --workspace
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
| `x100-drivers` | Drivers for agent harnesses, including terminal drivers on local logins |
| `x100-router` | Picks a driver for each task, keeps budgets and reuses drivers |
| `x100-jobs` | Waiting and scheduled jobs, on a clock tests can control |
| `x100-sandbox`, `x100-vault` | Sandboxes, and the vault and proxy that keep credentials out of them |
| `x100-gate` | Classifies every action and holds the ones that need you |
| `x100-integrations` | Integrations, with Homebox and GitHub first |
| `x100-memory`, `x100-lab` | Memories and skills, and the lab where the CEO tries changes |
| `x100-app`, `x100-tui` | The desktop app and the terminal interface |

## Documents

The design lives in `docs/` and changes with the code:

- [`PRODUCT.md`](docs/PRODUCT.md): what x100 does, feature by feature, and what is in v1.
- [`ARCHITECTURE.md`](docs/ARCHITECTURE.md): how it is built, and which choices are decided.
- [`V1_PLAN.md`](docs/V1_PLAN.md): the milestones and the check each must pass.
- [`STATUS.md`](docs/STATUS.md): what is built, how it was checked, and what is next.

## Contributing

Issues and pull requests are welcome. [`CONTRIBUTING.md`](CONTRIBUTING.md) explains how to set up, what a good
change looks like and how it is reviewed. [`AGENTS.md`](AGENTS.md) has the house rules, written for people and
coding agents alike.

## License

[MIT](LICENSE). x100 is free and open source.
