# x100 mobile: plan (phase 1, plan only)

Status: M1 to M5 are built, except steering an agent (`agents.steer`), which a phone may not do. M6 is built in another form: see "Notifications" in 4.4. Creating a project, not in the first plan, is built too. `docs/STATUS.md` says what was checked. M7 has not started. Sections 1 to 6 are kept as the plan, corrected where the app differs.
Sources read: `x100/docs/PRODUCT.md`, `x100/docs/ARCHITECTURE.md` (Protocol, "Reaching a machine", relay decision of 2026-11-14), `x100/crates/x100-proto/PROTOCOL.md` (protocol 3, 104 methods).

## 1. What the app is

A remote control for the daemon. It controls, it runs nothing. No agent, sandbox or harness runs on the phone. It is a client of x100d, like the desktop app and the terminal.

Covers the product list in the builder's brief: projects and what each does; project lead chat (read, send, answer decision cards, pick model); the cross-project "waiting on you" list (questions, held actions, merges to review); notifications when something starts waiting; following a task or a run thread as it happens.

## 2. Stack choice: Expo (React Native), not One

| | Expo + React Native | One (onestack.dev) |
|---|---|---|
| Maturity | Established, large ecosystem, docs for Android local builds | Labelled **Alpha** on its status page; no version or licence stated |
| Android build here | `npx expo run:android`: prebuild, local Android SDK, device or emulator | Android steps not documented on the quick-start page; the linked guide was not readable |
| Native targets | Android and iOS from one TypeScript code base | iOS, macOS, Android, Linux, web (per its page) |
| Risk | Native modules and SDK upgrades | Unknown Android path and an alpha framework under a daemon that must not go wrong |

**Choose Expo.** It is the lower-risk path to a working Android app built here, and iOS comes from the same code later. Revisit One once its Android guide is readable and it has a release version. Expo is open source (licence to confirm when we install it).

Expo's own docs say WSL 2 is a supported Node host, but they do not say the Android build is supported inside WSL. The plan below works around that (section 6).

## 3. Screens

Phone-first, one column, no sidebar. Built with the design and brand-kit skills in the build phase.

1. **Pair**: scan the QR shown on the desktop (or type the code). Shows the daemon's name and what the phone may do.
2. **Projects** (home): every project, live or idle (a spinner for active, nothing for idle, what waits first), with its last message and a search. **New project** takes a name, or a GitHub or GitLab repository, and the computer it runs on when there are several. Tabs at the bottom lead to Waiting, with its count, and Settings.
3. **Waiting on you**: across all projects of every linked computer. Cards (question with 2 to 4 options), held actions (approve or deny), merges to review (approve, send back, discard). Each row names its project. Actions settle from here.
4. **Project**: opens on the lead's chat. The header holds a conversation switcher, **Tasks**, **Agents**, and a menu with Changes, Specs, Usage and Pause.
5. **Lead chat**: messages, work groups (folded, as the desktop shows them), decision cards above the composer, composer with model/effort picker and "Fix subagents", send and stop. Task numbers are links.
6. **Tasks**: the task tree, status per task, search. **Task**: title, status, assignee, the task's thread list, comment box.
7. **Thread** (a run or subagent): read the thread, follow it live, "waiting on N subagents" in the header. Read-only in phase 1.
8. **Changes**: the commits, and the changed lines of one commit or of a merge to review, with a comment on a line of a merge.
9. **Settings**: appearance, text size, code wrap, haptics, notifications, the computers and whether each can be reached, unpair.

A phone paired with one computer also connects to every computer linked to it, each directly. A project's row names its computer when there is more than one. A computer that is off keeps its last-known projects on screen, marked as such.

Never show stale data as current: when the link drops, a banner says so above the last-known content (PRODUCT's "client never passes off what it held before" rule).

## 4. How the phone reaches the daemon (proposal: needs the owner's yes)

This changes the decided rule that the daemon has no network listener. It is not built until the owner approves.

### 4.1 Gateway

- A gateway inside x100d, started by the owner (`x100d gateway on`, or Settings), off by default. It is a transport, not a second daemon: it carries the same JSON-RPC 2.0 messages as the Unix socket, one message per WebSocket text frame, over **WSS** (TLS).
- It listens only on an address the owner picks: the machine's **Tailscale** address (recommended) or the LAN address. Never `0.0.0.0` by default. The owner can use the LAN without Tailscale, with the same pairing.
- The phone must be on the same tailnet or LAN. No public port, no relay service run by us, no cloud account.
- The TLS certificate is self-signed by the daemon. Its SHA-256 fingerprint is in the pairing QR, so the phone pins it. No public CA is needed.

### 4.2 Pairing and authentication

1. The owner runs "Pair a phone" in the desktop app (or `x100 pair`). The daemon shows a QR with: gateway address, certificate fingerprint, a one-time pairing secret (256-bit), and expiry (2 minutes). The secret is single use.
2. The phone generates an Ed25519 device key in the Android Keystore, and sends the public key plus the secret over the pinned TLS connection.
3. The daemon checks the secret, stores the device's public key and name, and burns the secret. It records the pairing in the Log ("Phone X paired, by the builder").
4. Every later connection: the phone opens WSS (pinned), the daemon sends a random challenge, the phone signs it with the device key together with the pinned certificate's fingerprint, the daemon checks the key against its paired list. Only then does any method other than `hello` and `pair.redeem` run.
5. No bearer tokens travel. A stolen network capture gives nothing reusable. Unpairing removes the key; the next connection is refused at once.
6. Failures: wrong secret, expired secret, unknown key, bad signature all return the same refusal. Repeated failures from one address are throttled and logged.
7. Nothing is reachable without pairing: an unpaired connection gets only `hello` and the pairing method, with no snapshot and no events.

### 4.3 Scopes for a phone

The phone is a paired device with its own scope, not the desktop's trust. Phase 1 proposal:

- **Read**: everything the app shows: `events.subscribe`, `events.read`, `projects.list`, `projects.get`, `threads.list`, `threads.read`, `threads.subscribe`, `runs.list`, `needs.open`, `waiting.list`, `tasks.list`, `chat.overview`, `specs.list`/`specs.read`, `merges.diff`, `git.history` reads, `files.read` for images.
- **Write (phase 1)**: `chat.send` (text, photos, model/effort pick, `choice` answers), `files.upload_image_part`, `actions.decide`, `comments.post`, `merges.send_back` / `merges.check_again`, `agents.interrupt_turn`, `projects.pause`/`resume`/`stop`, `jobs.cancel`, `tasks.update`, `projects.create` by name or from a repository (not from a folder on the machine, and with the default settings).
- **Never from a phone**: credential values (`credentials.*`), harness logins (`harnesses.connect`), `machines.*`, `environments.*`, `integrations.*`, `decision_model.*`, `projects.delete`, `projects.revoke_access`, `daemon.set_setting`, `daemon.stop_everything`, `files.upload` (photos go in parts, and other files are not sent from a phone).

The ask is that the owner approves this list. Changing it later is a daemon change.

### 4.4 Protocol carried

Unchanged: the same methods and results as PROTOCOL.md, protocol 3, `hello` with build check. New, daemon side only:
- `gateway.status`, `gateway.pair` (creates the one-time secret), `pair.redeem`, `devices.list`, `devices.revoke`, and `gateway.set` (address, on/off).

Not carried in phase 1: `terminal.*` (raw terminal bytes are not a phone view).

Notifications: off until turned on. Android then runs a background task about every 15 minutes, which signs in, reads `waiting.list` and `projects.list`, and shows a local notification for each new waiting item and each new message from a lead. The first plan was a foreground service with one open connection: that is faster, but it keeps a permanent notification on the phone and uses more battery. The owner has not chosen between them. A push service (FCM) would need a relay outside the owner's machine. That is a separate decision, not in phase 1.

## 5. Who builds what

- **Daemon side** (gateway, pairing, device keys, scopes, new methods, tests): the **x100-in** project, in the x100 repository. Not here.
- **App side** (this repository): the Expo app, the WSS client speaking the protocol, the screens, the Android build and install. Starts after the daemon side has a gateway to talk to. Until then, M1 can run against the Unix socket through a local shim or a fixture of recorded protocol frames.

## 6. Android build and install here

Machine: WSL2 on Windows, Ubuntu, no Mac. Node 24.22.0 is on the PATH.

- **Not now.** No SDK is installed until the owner says go. The benchmark is running.
- **Toolchain, when approved:** a JDK (17, or the version the chosen Expo SDK names), Android SDK command-line tools with platform-tools, one platform and build-tools; no Android Studio (it is a GUI, not needed in WSL).
- **Device, not emulator.** An emulator in WSL2 needs nested KVM, which is not reliable on this machine. Use the owner's physical Android phone with **wireless debugging** (Android 11+, `adb pair` then `adb connect` to the phone on the same network). No USB passthrough needed. Fallback: `usbipd-win` to pass USB through.
- **Build:** `npx expo run:android` (debug). Installs on the phone. Daily: `npx expo start` and open the app; `run:android` again only for native changes.
- **Cloud alternative (EAS Build):** works without an SDK, but it uploads the source to Expo's servers. Not used unless the owner approves that.
- **Network:** Web requests go through the project proxy. The phone reaches the gateway on Tailscale or the LAN, not through this sandbox.

## 7. Milestones

- **M0 (now)**: this plan. Owner's go on the gateway (section 4) and the stack.
- **M1 Skeleton**: Expo project, Android install on the owner's phone, Pair screen against a recorded or local gateway, WSS client, protocol types generated from PROTOCOL.md. Exit: the phone pairs and shows the project list from a live daemon.
- **M2 Projects and live state**: project list with live/idle, `events.subscribe` with resume, reconnect and stale banner.
- **M3 Lead chat**: read the lead thread, work groups, send, model/effort pick, decision cards.
- **M4 Waiting on you**: cross-project inbox; actions.decide for held actions and merges; `needs.open`.
- **M5 Tasks and threads**: task tree and task page, thread follow, comments, steer.
- **M6 Notifications**: local notifications on new waiting items and lead messages; settings.
- **M7 iOS**: the same code, built on a Mac the owner provides (not in this sandbox). Out of scope until then.

Each milestone ends with a run on the phone and a short report.

## 8. Decisions for the owner

1. Approve the gateway (section 4), including that the daemon gets a network listener, off by default, bound to Tailscale or LAN, with paired devices only.
2. Approve the phone's scope list (4.3).
3. Approve Expo over One for the stack.
4. Approve device-only Android builds (no EAS cloud upload) unless you say otherwise.
5. Choose how notifications arrive in phase 1: a check about every 15 minutes (built), or a foreground service that keeps a connection open. Neither uses push.
