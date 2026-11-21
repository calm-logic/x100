# x100 client protocol

How a client (the desktop app, the terminal interface, a command) talks to the daemon. The types are in this
crate; this document is the reference for the wire, for anyone writing a client or changing a method.

A test (`tests/protocol/document.rs`) fails if a method or notification is here and not in the types or the
other way round, if a method's listed errors differ from the types, or if an example is not accepted by its
type. The Methods, Notifications and Worked example sections are printed from the types; regenerate them
after a change with `X100_REFERENCE=<file> cargo test -p x100-proto print_reference -- --ignored` and paste
them in, rather than editing by hand.

## Transport and framing

- The transport is a Unix domain socket whose path the daemon owns (M5). A client that cannot reach the socket,
  such as a Windows program with the daemon inside WSL, runs `x100d relay`, which carries the same bytes between
  its standard input and output and the socket. The same messages go over a network transport later.
- The wire is JSON-RPC 2.0, **one JSON object per line**: UTF-8, ended by `\n`, with no newline inside it
  (JSON escapes the newlines in strings). JSON-RPC batches (arrays) are not used and are refused with
  `invalid_request`.
- A request has `id` and `method`. A response has the same `id` and either `result` or `error`, never both.
  A notification has `method` and no `id` and is never answered. A `result` is never `null`; a method that
  only does something returns `{}`. An `id` is a number or a string and is the client's to choose.
- A line is at most 64 MiB. The daemon refuses a larger one with `too_large` and closes the connection,
  since it cannot find the next line. A file's bytes are base64 in one request, so this is also the largest
  upload; the daemon may set a lower limit and answer `too_large`.
- A line that is not JSON gets `parse_error` with a `null` id. A request that cannot be read gets an error
  carrying its `id` whenever the id could be read.
- Requests on one connection may be sent without waiting. Responses may arrive in any order, and notifications
  are interleaved with them. The `id` pairs a response with its request.

## Values

- Ids are a kind prefix and a ULID: `prj_01JC6Q4ZB0Q1V7XK4N5W1D8M3E`. An id of the wrong kind for its field is
  `invalid_params`.
- A time is milliseconds since the Unix epoch, as an integer. Money is an integer count of millionths of a US
  dollar. A duration is `{"secs": n, "nanos": n}`.
- Every record and event is the type of `x100-core` serialised as it is there, and the examples below are
  produced from the types. Enums are snake_case: a unit variant is a string, a variant with a value is an
  object with one key.
- Bytes are standard base64 text.
- A credential's value appears in exactly four requests: `credentials.add` and `credentials.replace`
  (`value`), `decision_model.connect` (`key`), and `integrations.connect_homebox` with `address` (`key`). A key
  minted by a local Homebox never crosses the wire. No response, event or notification has a field that can
  hold one, and the type that carries it in cannot be serialised by accident (see `secret.rs`).

## Connecting

The first request is `hello`. The wire carries no promise between builds: a client and a daemon talk only when
they are the same build, and anything else is refused, never bridged. So a hello carries two things besides
the client's name:

- `protocol`, the version of the handshake itself: the shape of `hello` and `welcome`. This document describes
  version 2. It is raised whenever either changes shape, and a test (`tests/protocol/handshake.rs`) fails
  until it is.
- `build`, the client's build id: 12 hex digits of a hash of the sources that decide what crosses the wire,
  which are this crate's and `x100-core`'s (see `build_id.rs`). `build.rs` makes it, a test checks it against
  the sources, and line endings do not count, so a Windows checkout of a commit has the WSL checkout's id.

Each side reads only `protocol` and `build` from the other's hello or welcome before anything else, so a build
whose handshake is shaped otherwise is still told apart. If both match, the daemon answers with its `welcome`:
its own `protocol`, `build` and process id. If not, it answers `unsupported_protocol` with that welcome as the
error's `data`, and the client ends the connection and names both builds: "this x100 is build 3f9a1c2e5d4b and
the daemon is build 77b0e1d40c2a, and they must be the same build: stop the daemon (kill 4242) and start x100
again, which starts the daemon built with it, or use the x100 built with the daemon". A daemon from before
builds were compared answers protocol 1 with no build, and the client names it so.

## Following the logs

There is one log for the daemon and one for each project. Each counts its events from 1 on its own: a
sequence number is only meaningful with the log it belongs to, and nothing is promised about the order in
which events of different logs arrive.

One subscription, `events.subscribe`, follows all of them.

- **Without `resume`**, the result carries a **snapshot**: the `DaemonState` and the `ProjectState` of every
  project, each as of a sequence number (`seq()` on the state, or `Snapshot.cursor()`). The subscription is
  registered in the same step as the snapshot is taken, so the notifications that follow are exactly the
  events after it: no gap and no repeat, in order within each log, however many events are being appended
  while the client connects.
- **With `resume`**, the client says how far it had read each log. The daemon notifies every later event of
  each log first, then new ones as they come, and the result carries no snapshot. A log the cursor lacks is
  read from its first event. A cursor ahead of a log is `rejected`.
- **Order of result and notices.** The result of `events.subscribe` always arrives before the first
  `events.event` of that subscription, even when the daemon has events ready to send. The same holds for
  `transcript.subscribe` and `transcript.entry`. A client may therefore learn the subscription id from the
  result and treat any notice carrying it as belonging to a subscription it knows.
- **One events subscription per connection.** A connection has at most one live `events.subscribe`. A second
  one is `rejected` until the first is ended with `unsubscribe` or by `subscription.closed`. Transcript
  subscriptions are not limited this way: a connection may follow several agents.
- A project created after the subscription is followed from its first event (`Created`), so a client that
  gets an event for a project it has no state for starts that project's state empty and applies it.
- A new project has no name, intent or code directory. Its log gains `code_dir_set` when it gets one (at
  creation for an existing folder, otherwise when it is set up), `set_up` when the chief names it with
  `set_up_project`, and `renamed` for a later change, so a client shows the name the state holds.
- Each notification is `events.event`, naming the log. The client applies it to the state with the same
  functions the daemon uses (`ProjectState::apply`, `DaemonState::apply`), and a fold error means the client
  missed or repeated an event and must subscribe again.
- A client that reads too slowly is cut off rather than allowed to grow the daemon's memory. It gets
  `subscription.closed` with `lagged` and subscribes again with a cursor.

The Log tab is a project's part of the stream, rendered. It opens at the newest events with `events.read`
(`newest_first`, `before` the last one it has) and then follows the subscription.

An agent's **transcript** is too large for the event log and has a subscription of its own,
`transcript.subscribe`, opened when the agent's view is. The entries after `after` come first, then new ones
as they are written, with none missed or repeated. Positions count from 1 per agent. `unsubscribe` ends
any kind of subscription, and closing the connection ends all of them.

An entry has `at`, the `driver` it came from, and an `item` whose `type` is one of `start_pack`,
`turn_started`, `text`, `tool_call`, `tool_output`, `tool_result`, `usage`, `turn_ended` and `driver_changed`.
Each driver's first entry is its `start_pack`, the `text` it was started from, followed by `driver_changed`.
A `tool_output` is a piece of a running tool's terminal output, `chunk`, paired by `call` with its
`tool_call`. It is how the Team tab shows a tool live; the `tool_result` that follows carries the whole
output. The types are `x100_core::transcript::Entry` and `Item`.

A **terminal driver** runs its harness's own program in a pseudo-terminal, and the daemon records that
terminal per driver. `Driver.view` says which view to open: `terminal` for a driver with a terminal of its
own, `headless` for one without, whose `terminal.read` and `terminal.subscribe` are `not_found`.
`terminal.subscribe` follows a driver's terminal the way `transcript.subscribe` follows an agent's: the
chunks after `after` first, then new ones as they are written, none missed or repeated, positions counting
from 1 per driver, and the result arriving before the first `terminal.chunk`. `terminal.read` pages the same
chunks. A chunk has `at` and a `what` whose `type` is `output`, with `bytes` as standard base64 text since
terminal output is not text and may split a character, or `resize`, with `cols` and `rows`. The first chunk
of every terminal is a `resize`: its starting size. The types are `x100_core::terminal::Chunk` and
`ChunkKind`.

A machine's record in the daemon's state lists the harnesses the last scan registered, and under
`passed_over` those it found and could not register, each with why: a terminal harness whose login
directory does not exist, for one. A scan that changes either appends `machine_harnesses_set`. A
terminal harness's record names the `login` its drivers run on, a directory path the daemon never
opens, and the daemon's `terminal_drivers_per_login` setting caps how many run at once on one login.

A client **replays chunks from the start** into its own terminal emulator, at the size the recorded resizes
give, since both programs draw on the alternate screen with absolute positions and only come out right at
the size they drew at. It resizes its emulator where a `resize` chunk says so, and it must not answer the
program's terminal queries (cursor position, device attributes and the like) while replaying or following:
the daemon's own emulator answered them live, and a second answer would reach no one or confuse the program.

A client **draws a terminal at its own font size and never scales it**. A viewer of a live driver tells
the daemon how many cells its pane holds with `terminal.resize`, and the program redraws itself at that
size, which reaches every follower as a `resize` chunk and the output after it. The rules:

- A terminal driver starts at 100 by 40, which the app's terminal pane holds whole in its usual window,
  before any viewer has said anything.
- A viewer sends a size only when its pane's size in cells changes, and only once that size has held for
  a moment, so dragging a window's edge sends one request, not one per frame.
- With two viewers of different sizes, the last to send wins. The other draws the terminal at that size,
  unscaled: with room to spare, or cut off and scrolled when its pane is smaller. It sends again only when
  its own pane changes.
- A driver that has ended cannot redraw. A viewer shows its terminal at the last recorded size, unscaled,
  scrolled to its bottom, and sends nothing.
- Resizing is the only thing a viewer sends a terminal. No key, click or focus change reaches the program.

## Worked example

The client says hello with its protocol version and build. The daemon is the same build, so it welcomes it with its own.

```json client
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"build":"3f9a1c2e5d4b","client":"x100-app","protocol":2}}
```

```json daemon
{"jsonrpc":"2.0","id":1,"result":{"build":"3f9a1c2e5d4b","pid":4242,"protocol":2}}
```

The client subscribes with no cursor. The result carries the snapshot: the daemon's state and each project's, here a project at its first event.

```json client
{"jsonrpc":"2.0","id":2,"method":"events.subscribe","params":{"resume":null}}
```

```json daemon
{"jsonrpc":"2.0","id":2,"result":{"snapshot":{"daemon":{"allowances":[],"blocked":{},"cool_offs":[],"credentials":{},"harnesses":{},"jobs":{},"machines":{},"projects":{},"seq":null,"settings":{"chief_and_leads_below":97,"cool_off":{"nanos":0,"secs":600},"decision_model":null,"decision_threshold":70,"default_wait_deadline":{"nanos":0,"secs":86400},"desktop_notifications":true,"disk_floor":53687091200,"github":null,"homebox":null,"last_turn_limit":{"nanos":0,"secs":180},"limit_fallback":{"nanos":0,"secs":3600},"memory_floor":2147483648,"minimum_repeat":{"nanos":0,"secs":300},"new_work_below":90,"projects_root":null,"retire_after_age":{"nanos":0,"secs":14400},"retire_after_tasks":10,"retire_at_context":70,"run_without_sandbox":false,"sandbox_programs":[],"stall_timeout":{"nanos":0,"secs":300},"start_pack_share":50,"terminal_drivers_per_login":4,"turns_without_progress":3}},"projects":{"prj_01M74XBRM00000000000000001":{"access":{"denied":{},"grants":{}},"actions":{},"agents":{"agt_01M74XBRM00000000000000001":{"appearance":{"hue":null,"outline":"circle"},"charter":"Own Fernleaf's launch, from brief to a live site.","drivers":[],"id":"agt_01M74XBRM00000000000000001","inbox":{"items":{}},"items":{},"joined":1794387601000,"memories":{},"open_tasks":[],"processes":{},"role":"Chief","skills":[],"spent":{"cost":0,"usage":{"cache_read":0,"cache_write_long":0,"cache_write_short":0,"input":0,"output":0}},"state":"planned","waits":{}}},"budgets_reached":[],"chat":[],"chief_range_set":false,"driver_wait_ran_out":{},"driver_wait_since":{},"drivers":{},"failures_in_row":{},"files":{},"first_message":"awaited","jobs":{},"messages":{},"project":{"ceo":"agt_01M74XBRM00000000000000001","code_dir":null,"created":1794387601000,"homebox":null,"identity":null,"objective":null,"paused":null,"preview":null,"repository":null,"settings":{"allowed":[{"harness":"hns_00000000000000000000000002","model":"claude-opus"},{"harness":"hns_00000000000000000000000002","model":"claude-sonnet"},{"harness":"hns_00000000000000000000000003","model":"gpt-codex"}],"ask_me_about":"high_risk_only","budget":50000000,"lab_share":10,"reflection":{"after_accepted":false,"at_round_end":false,"every":"off","reshape_team":false,"when_stalled":false},"review":{"check":null,"merges":null},"sandbox":{"build_room":null,"env":{},"show":[]},"trial_before_commit":false},"team":{"ceo":"agt_01M74XBRM00000000000000001","members":{"agt_01M74XBRM00000000000000001":{"position":{"ceo":{"effort":{"max":"max","min":"low"}}},"retired":false}}}},"reflections":[],"reminded":[],"rounds":{},"seq":1,"signals":[],"skills":[],"specs":{},"spend":{"lab":0,"leads":{},"project":0},"stops":[],"tasks":{},"team_history":[],"trials":{},"usage":{"cache_read":0,"cache_write_long":0,"cache_write_short":0,"input":0,"output":0}}}},"subscription":1}}
```

Every event after the snapshot follows as a notification, in order, once. The next two events of the project's log are 2 and 3.

```json daemon
{"jsonrpc":"2.0","method":"events.event","params":{"envelope":{"at":1794387602000,"by":"builder","event":{"file_added":{"added_by":"builder","attached_to":"msg_01M74XBSK80000000000000002","evidence":null,"hash":"sha256:sketch","id":"fil_01M74XBSK80000000000000003","media_type":"image/png","name":"sketch.png","size":48213}},"seq":2},"log":"project","project":"prj_01M74XBRM00000000000000001","subscription":1}}
```

```json daemon
{"jsonrpc":"2.0","method":"events.event","params":{"envelope":{"at":1794387603000,"by":"builder","event":{"message_sent":{"attachments":["fil_01M74XBSK80000000000000003"],"body":"A landing page for Fernleaf, a plant shop, with a waitlist. Sketch attached.","id":"msg_01M74XBSK80000000000000002","in_reply_to":null,"route":"builder_to_ceo"}},"seq":3},"log":"project","project":"prj_01M74XBRM00000000000000001","subscription":1}}
```

The builder opens an agent. The client follows its transcript from the start. The same connection carries both subscriptions.

```json client
{"jsonrpc":"2.0","id":3,"method":"transcript.subscribe","params":{"after":null,"agent":"agt_01M74XBRM00000000000000001","project":"prj_01M74XBRM00000000000000001"}}
```

```json daemon
{"jsonrpc":"2.0","id":3,"result":{"subscription":2}}
```

```json daemon
{"jsonrpc":"2.0","method":"transcript.entry","params":{"entry":{"at":1794387630000,"driver":"drv_01M74XBRM00000000000000004","item":{"call":"toolu_01","input":{"command":"cargo test"},"name":"bash","type":"tool_call"}},"position":42,"subscription":2}}
```

The builder denies an action that was already decided. The daemon answers with a typed error.

```json client
{"jsonrpc":"2.0","id":4,"method":"actions.decide","params":{"action":"act_01M74XBRM0000000000000000A","decision":"denied","project":"prj_01M74XBRM00000000000000001"}}
```

```json daemon
{"jsonrpc":"2.0","id":4,"error":{"code":-32002,"message":"action act_01KA... is not held"}}
```

The view closes, and the client ends the transcript subscription.

```json client
{"jsonrpc":"2.0","id":5,"method":"unsubscribe","params":{"subscription":2}}
```

```json daemon
{"jsonrpc":"2.0","id":5,"result":{}}
```

## Methods

### `hello`

The first request on a connection. The client gives its protocol version and build; the daemon answers with its own if they are the same, and refuses with its welcome as the error's data if not.

Params type `Hello`, result type `Welcome`.

Errors: unsupported_protocol

```json params
{
  "build": "3f9a1c2e5d4b",
  "client": "x100-app",
  "protocol": 2
}
```

```json result
{
  "build": "3f9a1c2e5d4b",
  "pid": 4242,
  "protocol": 2
}
```

### `events.subscribe`

Subscribes to the daemon's log and every project's. Without `resume` the result carries a snapshot, and every event notified on the subscription is after it, once, in order, per log. With `resume`, the events after the cursor are notified first and the result carries no snapshot. A project created later is followed from its first event.

Params type `Subscribe`, result type `Subscribed`.

Errors: rejected

```json params
{
  "resume": null
}
```

```json result
{
  "snapshot": {
    "daemon": {
      "allowances": [],
      "blocked": {},
      "cool_offs": [],
      "credentials": {},
      "harnesses": {},
      "jobs": {},
      "machines": {},
      "projects": {},
      "seq": null,
      "settings": {
        "chief_and_leads_below": 97,
        "cool_off": {
          "nanos": 0,
          "secs": 600
        },
        "decision_model": null,
        "decision_threshold": 70,
        "default_wait_deadline": {
          "nanos": 0,
          "secs": 86400
        },
        "desktop_notifications": true,
        "disk_floor": 53687091200,
        "github": null,
        "homebox": null,
        "last_turn_limit": {
          "nanos": 0,
          "secs": 180
        },
        "limit_fallback": {
          "nanos": 0,
          "secs": 3600
        },
        "memory_floor": 2147483648,
        "minimum_repeat": {
          "nanos": 0,
          "secs": 300
        },
        "new_work_below": 90,
        "projects_root": null,
        "retire_after_age": {
          "nanos": 0,
          "secs": 14400
        },
        "retire_after_tasks": 10,
        "retire_at_context": 70,
        "run_without_sandbox": false,
        "sandbox_programs": [],
        "stall_timeout": {
          "nanos": 0,
          "secs": 300
        },
        "start_pack_share": 50,
        "terminal_drivers_per_login": 4,
        "turns_without_progress": 3
      }
    },
    "projects": {
      "prj_01M74XBRM00000000000000001": {
        "access": {
          "denied": {},
          "grants": {}
        },
        "actions": {},
        "agents": {
          "agt_01M74XBRM00000000000000001": {
            "appearance": {
              "hue": null,
              "outline": "circle"
            },
            "charter": "Own Fernleaf's launch, from brief to a live site.",
            "drivers": [],
            "id": "agt_01M74XBRM00000000000000001",
            "inbox": {
              "items": {}
            },
            "items": {},
            "joined": 1794387601000,
            "memories": {},
            "open_tasks": [],
            "processes": {},
            "role": "Chief",
            "skills": [],
            "spent": {
              "cost": 0,
              "usage": {
                "cache_read": 0,
                "cache_write_long": 0,
                "cache_write_short": 0,
                "input": 0,
                "output": 0
              }
            },
            "state": "planned",
            "waits": {}
          }
        },
        "budgets_reached": [],
        "chat": [],
        "chief_range_set": false,
        "driver_wait_ran_out": {},
        "driver_wait_since": {},
        "drivers": {},
        "failures_in_row": {},
        "files": {},
        "first_message": "awaited",
        "jobs": {},
        "messages": {},
        "project": {
          "ceo": "agt_01M74XBRM00000000000000001",
          "code_dir": null,
          "created": 1794387601000,
          "homebox": null,
          "identity": null,
          "objective": null,
          "paused": null,
          "preview": null,
          "repository": null,
          "settings": {
            "allowed": [
              {
                "harness": "hns_00000000000000000000000002",
                "model": "claude-opus"
              },
              {
                "harness": "hns_00000000000000000000000002",
                "model": "claude-sonnet"
              },
              {
                "harness": "hns_00000000000000000000000003",
                "model": "gpt-codex"
              }
            ],
            "ask_me_about": "high_risk_only",
            "budget": 50000000,
            "lab_share": 10,
            "reflection": {
              "after_accepted": false,
              "at_round_end": false,
              "every": "off",
              "reshape_team": false,
              "when_stalled": false
            },
            "review": {
              "check": null,
              "merges": null
            },
            "sandbox": {
              "build_room": null,
              "env": {},
              "show": []
            },
            "trial_before_commit": false
          },
          "team": {
            "ceo": "agt_01M74XBRM00000000000000001",
            "members": {
              "agt_01M74XBRM00000000000000001": {
                "position": {
                  "ceo": {
                    "effort": {
                      "max": "max",
                      "min": "low"
                    }
                  }
                },
                "retired": false
              }
            }
          }
        },
        "reflections": [],
        "reminded": [],
        "rounds": {},
        "seq": 1,
        "signals": [],
        "skills": [],
        "specs": {},
        "spend": {
          "lab": 0,
          "leads": {},
          "project": 0
        },
        "stops": [],
        "tasks": {},
        "team_history": [],
        "trials": {},
        "usage": {
          "cache_read": 0,
          "cache_write_long": 0,
          "cache_write_short": 0,
          "input": 0,
          "output": 0
        }
      }
    }
  },
  "subscription": 1
}
```

### `unsubscribe`

Ends a subscription, of events, of a transcript or of a terminal.

Params type `Unsubscribe`, result type `Done`.

Errors: unknown_subscription

```json params
{
  "subscription": 1
}
```

```json result
{}
```

### `events.read`

Reads a page of the daemon's log or a project's: newest first for the Log tab, or oldest first from a point.

Params type `ReadLog`, result type `LogPage`.

Errors: not_found

```json params
{
  "log": {
    "project": "prj_01M74XBRM00000000000000001"
  },
  "page": {
    "before": null,
    "limit": 2,
    "order": "newest_first"
  }
}
```

```json result
{
  "events": [
    {
      "at": 1794387601000,
      "by": "builder",
      "event": {
        "created": {
          "ceo": "agt_01M74XBRM00000000000000001",
          "charter": "Own Fernleaf's launch, from brief to a live site.",
          "effort": {
            "max": "max",
            "min": "low"
          },
          "settings": {
            "allowed": [
              {
                "harness": "hns_00000000000000000000000002",
                "model": "claude-opus"
              },
              {
                "harness": "hns_00000000000000000000000002",
                "model": "claude-sonnet"
              },
              {
                "harness": "hns_00000000000000000000000003",
                "model": "gpt-codex"
              }
            ],
            "ask_me_about": "high_risk_only",
            "budget": 50000000,
            "lab_share": 10,
            "reflection": {
              "after_accepted": false,
              "at_round_end": false,
              "every": "off",
              "reshape_team": false,
              "when_stalled": false
            },
            "review": {
              "check": null,
              "merges": null
            },
            "sandbox": {
              "build_room": null,
              "env": {},
              "show": []
            },
            "trial_before_commit": false
          }
        }
      },
      "seq": 1
    },
    {
      "at": 1794387602000,
      "by": "builder",
      "event": {
        "file_added": {
          "added_by": "builder",
          "attached_to": "msg_01M74XBSK80000000000000002",
          "evidence": null,
          "hash": "sha256:sketch",
          "id": "fil_01M74XBSK80000000000000003",
          "media_type": "image/png",
          "name": "sketch.png",
          "size": 48213
        }
      },
      "seq": 2
    }
  ],
  "log": "project"
}
```

### `transcript.read`

Reads a page of an agent's transcript, after a position.

Params type `ReadTranscript`, result type `TranscriptPage`.

Errors: not_found

```json params
{
  "after": 40,
  "agent": "agt_01M74XBRM00000000000000002",
  "limit": 100,
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "entries": [
    {
      "entry": {
        "at": 1794387630000,
        "driver": "drv_01M74XBRM00000000000000004",
        "item": {
          "text": "Reading the migration.",
          "type": "text"
        }
      },
      "position": 41
    }
  ]
}
```

### `transcript.subscribe`

Follows an agent's transcript: the entries after `after` are notified first, then new ones as they are written, with none missed or repeated.

Params type `SubscribeTranscript`, result type `TranscriptSubscribed`.

Errors: not_found

```json params
{
  "after": null,
  "agent": "agt_01M74XBRM00000000000000002",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "subscription": 2
}
```

### `terminal.read`

Reads a page of a terminal driver's terminal, after a position.

Params type `ReadTerminal`, result type `TerminalPage`.

Errors: not_found

```json params
{
  "after": null,
  "driver": "drv_01M74XBRM00000000000000004",
  "limit": 100,
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "chunks": [
    {
      "chunk": {
        "at": 1794387630000,
        "what": {
          "cols": 120,
          "rows": 40,
          "type": "resize"
        }
      },
      "position": 1
    },
    {
      "chunk": {
        "at": 1794387630000,
        "what": {
          "bytes": "G1s/MTA0OWgbWzJKJCA=",
          "type": "output"
        }
      },
      "position": 2
    }
  ]
}
```

### `terminal.subscribe`

Follows a terminal driver's terminal: the chunks after `after` are notified first, then new ones as they are written, with none missed or repeated. A driver with no terminal is `not_found`.

Params type `SubscribeTerminal`, result type `TerminalSubscribed`.

Errors: not_found

```json params
{
  "after": 2,
  "driver": "drv_01M74XBRM00000000000000004",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "subscription": 3
}
```

### `terminal.resize`

Sets a live terminal driver's terminal to `cols` by `rows`, the cells a viewer's pane holds, and its program redraws itself at that size. The resize is recorded among the driver's chunks where the program's output starts to follow it, and a size the terminal has already records nothing. It is the only thing a viewer sends a terminal. A driver with no terminal is `not_found`, one that has ended `wrong_state`, and a size outside 20 by 5 to 1000 by 500 `rejected`.

Params type `ResizeTerminal`, result type `Done`.

Errors: not_found, wrong_state, rejected

```json params
{
  "cols": 104,
  "driver": "drv_01M74XBRM00000000000000004",
  "project": "prj_01M74XBRM00000000000000001",
  "rows": 48
}
```

```json result
{}
```

### `daemon.get`

The daemon's state as a one-off read, for a command that does not subscribe.

Params type `GetDaemon`, result type `x100_core::fold::DaemonState`.

Errors: none

```json params
{}
```

```json result
{
  "allowances": [],
  "blocked": {},
  "cool_offs": [],
  "credentials": {},
  "harnesses": {},
  "jobs": {},
  "machines": {},
  "projects": {},
  "seq": null,
  "settings": {
    "chief_and_leads_below": 97,
    "cool_off": {
      "nanos": 0,
      "secs": 600
    },
    "decision_model": null,
    "decision_threshold": 70,
    "default_wait_deadline": {
      "nanos": 0,
      "secs": 86400
    },
    "desktop_notifications": true,
    "disk_floor": 53687091200,
    "github": null,
    "homebox": null,
    "last_turn_limit": {
      "nanos": 0,
      "secs": 180
    },
    "limit_fallback": {
      "nanos": 0,
      "secs": 3600
    },
    "memory_floor": 2147483648,
    "minimum_repeat": {
      "nanos": 0,
      "secs": 300
    },
    "new_work_below": 90,
    "projects_root": null,
    "retire_after_age": {
      "nanos": 0,
      "secs": 14400
    },
    "retire_after_tasks": 10,
    "retire_at_context": 70,
    "run_without_sandbox": false,
    "sandbox_programs": [],
    "stall_timeout": {
      "nanos": 0,
      "secs": 300
    },
    "start_pack_share": 50,
    "terminal_drivers_per_login": 4,
    "turns_without_progress": 3
  }
}
```

### `daemon.set_setting`

Changes one of the daemon's settings. Which decision model classifies is changed with `decision_model.connect` and `.disconnect` only, and Homebox and GitHub with `integrations.*`: each is `rejected` here.

Params type `SetDaemonSetting`, result type `Done`.

Errors: rejected

```json params
{
  "setting": {
    "stall_timeout": {
      "nanos": 0,
      "secs": 600
    }
  }
}
```

```json result
{}
```

### `daemon.set_clock`

Moves the clock of a daemon started with `--fake-clock` to `at`, fires every job then due, and answers once each has been acted on. For tests and scripted runs: a daemon on the real clock answers `wrong_state`, and a time before the clock's is `rejected`.

Params type `SetClock`, result type `Done`.

Errors: wrong_state, rejected

```json params
{
  "at": 1794391200000
}
```

```json result
{}
```

### `machines.set_cap`

Sets the most live drivers a machine may run.

Params type `SetMachineCap`, result type `Done`.

Errors: not_found

```json params
{
  "cap": 8,
  "machine": "mch_01M74XBRM0000000000000000C"
}
```

```json result
{}
```

### `machines.room`

The machine's free memory and disk now, and its live drivers. A client polls it while it shows them: room is measured, not recorded.

Params type `GetRoom`, result type `MachineRoom`.

Errors: none

```json params
{}
```

```json result
{
  "live": 5,
  "machine": "mch_01M74XBRM0000000000000000C",
  "room": {
    "disk_free": 332859965440,
    "disk_total": 1073741824000,
    "memory_free": 12884901888,
    "memory_total": 34359738368
  }
}
```

### `harnesses.rescan`

Looks for harnesses on this machine again, and returns every one found.

Params type `RescanHarnesses`, result type `Rescanned`.

Errors: unavailable

```json params
{}
```

```json result
{
  "harnesses": [
    "hns_01M74XBRM00000000000000002",
    "hns_01M74XBRM0000000000000000D"
  ]
}
```

### `harnesses.try_again`

The builder says a blocked harness may be tried again: after a login, or with its program put back. A harness that is not blocked is `wrong_state`. It is blocked again if it fails the same way.

Params type `TryHarnessAgain`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "harness": "hns_01M74XBRM00000000000000002"
}
```

```json result
{}
```

### `credentials.add`

Adds a credential. The value goes to the vault and is never returned by any method.

Params type `AddCredential`, result type `CredentialAdded`.

Errors: rejected

```json params
{
  "name": "Stripe test key",
  "scope": {
    "commands": [
      "stripe"
    ],
    "hosts": [
      "api.stripe.com"
    ],
    "projects": {
      "only": [
        "prj_01M74XBRM00000000000000001"
      ]
    }
  },
  "value": "sk_test_not_a_real_key"
}
```

```json result
{
  "credential": "ref_01M74XBRM00000000000000008"
}
```

### `credentials.replace`

Replaces a credential's value, keeping its reference and scope.

Params type `ReplaceCredential`, result type `Done`.

Errors: not_found

```json params
{
  "credential": "ref_01M74XBRM00000000000000008",
  "value": "sk_test_another_not_real"
}
```

```json result
{}
```

### `credentials.set_scope`

Sets the hosts, commands and projects a credential may be used for.

Params type `ScopeCredential`, result type `Done`.

Errors: not_found

```json params
{
  "credential": "ref_01M74XBRM00000000000000008",
  "scope": {
    "commands": [
      "stripe"
    ],
    "hosts": [
      "api.stripe.com"
    ],
    "projects": {
      "only": [
        "prj_01M74XBRM00000000000000001"
      ]
    }
  }
}
```

```json result
{}
```

### `credentials.remove`

Removes a credential and its value. Removing the decision model's key disconnects it.

Params type `RemoveCredential`, result type `Done`.

Errors: not_found

```json params
{
  "credential": "ref_01M74XBRM00000000000000008"
}
```

```json result
{}
```

### `decision_model.connect`

Connects a decision model to classify the actions no rule covers and to rate each new project's first message. The key goes to the vault, scoped to the provider's host alone and to no project, so no agent can use it, and is never returned by any method. A decision model already connected is replaced and its key removed. A key too short to tell apart in output is `rejected`.

Params type `ConnectDecisionModel`, result type `DecisionModelConnected`.

Errors: rejected

```json params
{
  "key": "ts_not_a_real_key_0000",
  "provider": "jev"
}
```

```json result
{
  "credential": "ref_01M74XBRM00000000000000008"
}
```

### `decision_model.disconnect`

Disconnects the decision model and removes its key. With none connected, nothing is classified: an unruled read goes through and an unruled write waits for the builder.

Params type `DisconnectDecisionModel`, result type `Done`.

Errors: none

```json params
{}
```

```json result
{}
```

### `integrations.list`

Lists the integrations x100 supports, Homebox and GitHub, each with its connection if it has one and the ways it can be connected on this machine now. Finding a local Homebox and a logged-in `gh` only reads: neither key nor token is read.

Params type `ListIntegrations`, result type `IntegrationList`.

Errors: none

```json params
{}
```

```json result
{
  "github": {
    "connected": {
      "account": "ada",
      "way": "local_gh"
    },
    "default_way": "local_gh",
    "ways": [
      "local_gh"
    ]
  },
  "homebox": {
    "connected": {
      "address": "http://127.0.0.1:7765",
      "credential": "ref_01M74XBRM00000000000000008",
      "github_accounts": [
        "ada"
      ],
      "primary_domain": "box.example.com",
      "way": "local"
    },
    "default_way": "local",
    "local": "http://127.0.0.1:7765"
  }
}
```

### `integrations.connect_homebox`

Connects Homebox, replacing one connected before. `local` runs one fixed command in the Homebox container on this machine, which mints an edit key named x100; the client asks the builder first. `address` takes a host address and an API key made there, checked with Homebox before it is kept. Either key goes to the vault, scoped to that Homebox's host and port and to no project, and is never returned by any method. No local Homebox, or a key Homebox refuses, is `rejected`.

Params type `ConnectHomebox`, result type `HomeboxConnected`.

Errors: rejected, unavailable

```json params
{
  "address": "https://homebox.example.com",
  "key": "hbk_not_a_real_key_0000",
  "way": "address"
}
```

```json result
{
  "connection": {
    "address": "https://homebox.example.com",
    "credential": "ref_01M74XBRM00000000000000008",
    "github_accounts": [
      "ada"
    ],
    "primary_domain": "box.example.com",
    "way": "address"
  }
}
```

### `integrations.connect_github`

Connects GitHub, where a project's repository is created and pushed so Homebox can deploy it. `local_gh` uses the `gh` command line logged in here, whose token the daemon never reads. `device_flow` starts GitHub's device flow and answers with the code the builder enters at GitHub; it is `unavailable` until an OAuth app for x100 is registered and its client id given to the daemon.

Params type `ConnectGitHub`, result type `GitHubConnecting`.

Errors: rejected, unavailable

```json params
{
  "way": "device_flow"
}
```

```json result
{
  "approve": {
    "user_code": "WDJB-MJHT",
    "verification_uri": "https://github.com/login/device"
  }
}
```

### `integrations.disconnect`

Disconnects an integration and removes its key from the vault. Projects keep their links. A key minted in a local Homebox stays there until removed in Homebox's Identities.

Params type `DisconnectIntegration`, result type `Done`.

Errors: none

```json params
{
  "integration": "git_hub"
}
```

```json result
{}
```

### `integrations.homebox_projects`

The connected Homebox's projects, for a project's link to be chosen from. With none connected, `wrong_state`; when Homebox cannot be asked, `unavailable`.

Params type `ListHomeboxProjects`, result type `HomeboxProjects`.

Errors: wrong_state, unavailable

```json params
{}
```

```json result
{
  "projects": [
    {
      "environments": [
        "production",
        "dev"
      ],
      "managed": true,
      "name": "fernleaf",
      "repo_full_name": "ada/fernleaf"
    }
  ]
}
```

### `projects.list`

Lists projects with the sidebar's line for each.

Params type `ListProjects`, result type `ProjectList`.

Errors: none

```json params
{}
```

```json result
{
  "projects": [
    {
      "agents": 4,
      "dir": "/home/ada/x100/fernleaf",
      "live": true,
      "name": "Fernleaf",
      "project": "prj_01M74XBRM00000000000000001"
    }
  ]
}
```

### `projects.get`

One project's state as a one-off read.

Params type `GetProject`, result type `x100_core::fold::ProjectState`.

Errors: not_found

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "access": {
    "denied": {},
    "grants": {}
  },
  "actions": {},
  "agents": {
    "agt_01M74XBRM00000000000000001": {
      "appearance": {
        "hue": null,
        "outline": "circle"
      },
      "charter": "Own Fernleaf's launch, from brief to a live site.",
      "drivers": [],
      "id": "agt_01M74XBRM00000000000000001",
      "inbox": {
        "items": {}
      },
      "items": {},
      "joined": 1794387601000,
      "memories": {},
      "open_tasks": [],
      "processes": {},
      "role": "Chief",
      "skills": [],
      "spent": {
        "cost": 0,
        "usage": {
          "cache_read": 0,
          "cache_write_long": 0,
          "cache_write_short": 0,
          "input": 0,
          "output": 0
        }
      },
      "state": "planned",
      "waits": {}
    }
  },
  "budgets_reached": [],
  "chat": [],
  "chief_range_set": false,
  "driver_wait_ran_out": {},
  "driver_wait_since": {},
  "drivers": {},
  "failures_in_row": {},
  "files": {},
  "first_message": "awaited",
  "jobs": {},
  "messages": {},
  "project": {
    "ceo": "agt_01M74XBRM00000000000000001",
    "code_dir": null,
    "created": 1794387601000,
    "homebox": null,
    "identity": null,
    "objective": null,
    "paused": null,
    "preview": null,
    "repository": null,
    "settings": {
      "allowed": [
        {
          "harness": "hns_00000000000000000000000002",
          "model": "claude-opus"
        },
        {
          "harness": "hns_00000000000000000000000002",
          "model": "claude-sonnet"
        },
        {
          "harness": "hns_00000000000000000000000003",
          "model": "gpt-codex"
        }
      ],
      "ask_me_about": "high_risk_only",
      "budget": 50000000,
      "lab_share": 10,
      "reflection": {
        "after_accepted": false,
        "at_round_end": false,
        "every": "off",
        "reshape_team": false,
        "when_stalled": false
      },
      "review": {
        "check": null,
        "merges": null
      },
      "sandbox": {
        "build_room": null,
        "env": {},
        "show": []
      },
      "trial_before_commit": false
    },
    "team": {
      "ceo": "agt_01M74XBRM00000000000000001",
      "members": {
        "agt_01M74XBRM00000000000000001": {
          "position": {
            "ceo": {
              "effort": {
                "max": "max",
                "min": "low"
              }
            }
          },
          "retired": false
        }
      }
    }
  },
  "reflections": [],
  "reminded": [],
  "rounds": {},
  "seq": 1,
  "signals": [],
  "skills": [],
  "specs": {},
  "spend": {
    "lab": 0,
    "leads": {},
    "project": 0
  },
  "stops": [],
  "tasks": {},
  "team_history": [],
  "trials": {},
  "usage": {
    "cache_read": 0,
    "cache_write_long": 0,
    "cache_write_short": 0,
    "input": 0,
    "output": 0
  }
}
```

### `projects.create`

Creates a project, and with it the chief. A new project has no name, no intent and no code directory: the chief sets it up once the builder's messages say what it is. With `dir`, it starts on that existing folder, which is its code directory from the start, and a git repository is started there if there is none. `settings` defaults to the daemon's. A client creates one as the builder sends its first message, then sends that message.

Params type `CreateProject`, result type `ProjectCreated`.

Errors: rejected, unavailable

```json params
{
  "dir": null,
  "settings": {
    "allowed": [
      {
        "harness": "hns_01M74XBRM00000000000000002",
        "model": "claude-sonnet"
      }
    ],
    "ask_me_about": "high_risk_only",
    "budget": 50000000,
    "lab_share": 10,
    "reflection": {
      "after_accepted": false,
      "at_round_end": false,
      "every": "off",
      "reshape_team": false,
      "when_stalled": false
    },
    "review": {
      "check": null,
      "merges": null
    },
    "sandbox": {
      "build_room": null,
      "env": {},
      "show": []
    },
    "trial_before_commit": false
  }
}
```

```json result
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

### `projects.rename`

Renames a project that is set up. Its intent and its code directory stay.

Params type `RenameProject`, result type `Done`.

Errors: not_found, wrong_state, rejected

```json params
{
  "name": "Fernleaf Shop",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `projects.set`

Changes a project setting: Ask me about, the total budget, the lab's share, whether a harness and model are allowed, which merges wait for the builder's review, or the check command that must pass before a merge, with which merges it gates (`rejected` if it fails its checks). Turning one off hands the work of drivers using it on. The Homebox link is changed with `projects.link_homebox` and `.unlink_homebox`, and the repository is x100's to record: each is `rejected` here.

Params type `ChangeProjectSetting`, result type `Done`.

Errors: not_found, rejected

```json params
{
  "change": {
    "budget": 80000000
  },
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `projects.set_objective`

Sets the project's objective, changes it, or clears it with `null`: a command the daemon runs as the builder, outside every sandbox, on a copy of the project's main branch at the end of each round, which prints its score as the last line of its output. Setting one opens a round when none is going and gives the chief a task for it; a change to an open round's objective holds from the next round. Clearing it drops an open round. Before the project is set up, and while a round is being scored, it is `wrong_state`; an objective that fails its checks, or whose round budget is more than the project's, is `rejected`.

Params type `SetObjective`, result type `Done`.

Errors: not_found, wrong_state, rejected

```json params
{
  "objective": {
    "command": "npm run --silent acceptance",
    "dir": "web",
    "direction": "higher",
    "eval_limit": {
      "nanos": 0,
      "secs": 900
    },
    "network": false,
    "round_budget": 10000000,
    "round_time": {
      "nanos": 0,
      "secs": 7200
    }
  },
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `projects.link_homebox`

Links a project to a project of the connected Homebox, found by its name or its repository's full name, deploying to `environment` (production unless named). A name that finds none or several is `rejected` with the choices.

Params type `LinkHomebox`, result type `HomeboxLinked`.

Errors: not_found, wrong_state, rejected, unavailable

```json params
{
  "environment": null,
  "homebox_project": "fernleaf",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "link": {
    "environment": "production",
    "instance": "http://127.0.0.1:7765",
    "project_id": "12",
    "project_name": "fernleaf",
    "repo_full_name": "ada/fernleaf"
  }
}
```

### `projects.unlink_homebox`

Removes a project's link to Homebox.

Params type `UnlinkHomebox`, result type `Done`.

Errors: not_found

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `projects.deploy`

The builder deploys a project's main branch through Homebox, and the answer comes when it is live or has failed. A project not on GitHub yet gets a private repository first, is added to Homebox and linked. Without Homebox and GitHub connected it is `wrong_state`, and a deploy that fails is `rejected` with why.

Params type `DeployProject`, result type `ProjectDeployed`.

Errors: not_found, wrong_state, rejected

```json params
{
  "environment": null,
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "address": "https://fernleaf.box.example.com",
  "commit": "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
}
```

### `projects.reflect`

Reflect now: delegates a reflection task to the chief over the signals since the last one. It runs beside the chief's other work. `wrong_state` before the project is set up, and while another reflection is still open.

Params type `Reflect`, result type `Reflecting`.

Errors: not_found, wrong_state, unavailable

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "task": "tsk_01M74XBRM00000000000000005"
}
```

### `projects.pause`

The builder pauses a project: no turn starts and no driver is started until it is resumed, and the jobs that would start one wait. A turn already running is left to end. Refused if it is paused already.

Params type `PauseProject`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `projects.resume`

The builder resumes a paused project. The same agents carry on with the same tasks, and the deadlines that fell in the pause move later by its length.

Params type `ResumeProject`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `projects.stop`

The builder stops a task with its whole branch of the tree, or an agent with every task it holds. Every driver working under it ends at once, its work stays on its branch and in its worktree, and the task's delegator is told. Answered once those drivers have ended.

Params type `StopWork`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "project": "prj_01M74XBRM00000000000000001",
  "target": {
    "task": "tsk_01M74XBRM00000000000000005"
  }
}
```

```json result
{}
```

### `projects.start_again`

The builder starts stopped work again: the same agents carry on with the same tasks.

Params type `StartWorkAgain`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "project": "prj_01M74XBRM00000000000000001",
  "target": {
    "agent": "agt_01M74XBRM00000000000000002"
  }
}
```

```json result
{}
```

### `daemon.stop_everything`

The builder stops everything: every project is paused and every driver ends at once. Resuming a project starts its work again. Answered once every driver has ended.

Params type `StopEverything`, result type `Done`.

Errors: none

```json params
{}
```

```json result
{}
```

### `chat.send`

Sends a message to the chief, with files already uploaded attached. The builder talks to no one else. A message opens no task: the chief answers it in the chat, adds it to work under way, or opens new work in the task tree. Each path the body names with `@` (`@/a/path`, `@~/a/path`, or quoted, `@"/a path"`) is granted read-write to every sandbox of the project as the message arrives, before the chief's turn on it, and the answer and a notice in the chat say where each leads. One that does not exist, that is, holds or leads to a credential location, x100's own data or the project's own folder, or that is written without quotes and could be read as a longer path that exists too, is `rejected` naming why, and the message is not sent.

Params type `SendChat`, result type `ChatSent`.

Errors: not_found, rejected

```json params
{
  "attachments": [],
  "body": "Use the green from the sketch.",
  "in_reply_to": "msg_01M74XBRM00000000000000006",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "granted": [
    "/home/b/photos"
  ],
  "message": "msg_01M74XBRM00000000000000006"
}
```

### `projects.revoke_access`

The builder takes back a path given to the project's agents, named as the grant names it. Answered once every driver of the project that might see it has ended, a turn under way too, and every sandbox that showed it is gone; each agent goes on in a new one. A path not granted is `not_found`.

Params type `RevokeAccess`, result type `Done`.

Errors: not_found

```json params
{
  "path": "/home/b/photos",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `tasks.raise`

Raises a task as a new idea, under the task it belongs to, or at the top of the tree naming the part of a spec it serves. One with neither, or naming a section the spec does not have, is `rejected` with what to do.

Params type `RaiseTask`, result type `TaskRaised`.

Errors: not_found, rejected

```json params
{
  "ask": "The footer links 404 on mobile.",
  "attachments": [
    "fil_01M74XBRM00000000000000003"
  ],
  "parent": "tsk_01M74XBRM00000000000000005",
  "part": "Website",
  "project": "prj_01M74XBRM00000000000000001",
  "serves": {
    "section": "Footer",
    "spec": "prd"
  },
  "title": "Footer links are broken"
}
```

```json result
{
  "task": "tsk_01M74XBRM00000000000000005"
}
```

### `comments.post`

Comments on a task at any level, or on a file. The agent that owns it is woken to act on the comment and answer in the same thread. With `at`, the comment is on a line of the task's merge as `merges.diff` showed it, a line it leaves or, with `removed`, one it removes, and goes to the agent the branches' history says wrote the line or removed it. A target that is not in the project is `not_found`; an empty comment, a reply to a comment not in that thread, or a line not in the merge made ready now, `rejected`.

Params type `PostComment`, result type `CommentPosted`.

Errors: not_found, rejected, wrong_state

```json params
{
  "at": {
    "commit": "9f2c4e1a7b3d5f6091a2b3c4d5e6f708192a3b4c",
    "file": "web/footer.html",
    "line": 12,
    "removed": true
  },
  "body": "Keep the links in one row.",
  "in_reply_to": "cmt_00000000000000000000000001",
  "on": "tsk_01M74XBRM00000000000000005",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "comment": "cmt_00000000000000000000000002"
}
```

### `merges.diff`

One page of a task's merge, made ready and not landed: every file it changes with its counts, and this page's files with their lines, against what it goes into as it was when the merge was made. Read from the project's repository, so nothing of it is in the log. A binary file, a generated one and one with over 2,000 changed lines are named, not shown. A task that is not being merged, or a page past the last, is `not_found`; one whose merge is not made ready yet, `wrong_state`.

Params type `ReadMergeDiff`, result type `x100_core::review::MergeDiff`.

Errors: not_found, wrong_state, rejected

```json params
{
  "page": 0,
  "project": "prj_01M74XBRM00000000000000001",
  "task": "tsk_01M74XBRM00000000000000005"
}
```

```json result
{
  "base": "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d",
  "changed": [
    {
      "added": 1,
      "old_path": null,
      "page": 0,
      "path": "web/footer.html",
      "removed": 1,
      "status": "modified"
    }
  ],
  "commit": "9f2c4e1a7b3d5f6091a2b3c4d5e6f708192a3b4c",
  "files": [
    {
      "body": {
        "hunks": [
          {
            "header": "",
            "lines": [
              {
                "kind": "removed",
                "new": null,
                "old": 12,
                "text": "<a>Home</a>"
              },
              {
                "kind": "added",
                "new": 12,
                "old": null,
                "text": "<a>Home</a> <a>About</a>"
              }
            ],
            "new_start": 12,
            "old_start": 12
          }
        ]
      },
      "old_path": null,
      "path": "web/footer.html",
      "status": "modified"
    }
  ],
  "page": 0,
  "pages": 1,
  "task": "tsk_01M74XBRM00000000000000005"
}
```

### `merges.send_back`

The builder sends back a merge held for review, or one whose check could not run, with a note. The task goes back to its assignee; each comment the builder left on a line since the work was reported reopens the task its writer did the line in, and the finished tasks between, so the change comes up the tree as the work did. A merge not waiting for the builder is `wrong_state`.

Params type `SendBackMerge`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "note": "Keep the footer to one row.",
  "project": "prj_01M74XBRM00000000000000001",
  "task": "tsk_01M74XBRM00000000000000005"
}
```

```json result
{}
```

### `merges.check_again`

The builder runs a check that could not run, or ran past its limit, once more, on the merge made ready again on what it goes into now. Answered once it has started. A check not waiting for the builder is `wrong_state`.

Params type `CheckAgain`, result type `Done`.

Errors: not_found, wrong_state, rejected

```json params
{
  "project": "prj_01M74XBRM00000000000000001",
  "task": "tsk_01M74XBRM00000000000000005"
}
```

```json result
{}
```

### `files.upload`

Uploads a file's bytes (base64 in `data`) and records it. Returns the file with its hash, to attach to a message or a task.

Params type `UploadFile`, result type `FileUploaded`.

Errors: not_found, too_large

```json params
{
  "data": "iVBORyBub3QgcmVhbGx5",
  "media_type": "image/png",
  "name": "sketch.png",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "file": {
    "added_by": "builder",
    "attached_to": null,
    "evidence": null,
    "hash": "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
    "id": "fil_01M74XBRM00000000000000003",
    "media_type": "image/png",
    "name": "sketch.png",
    "size": 48213
  }
}
```

### `files.read`

Reads a file's bytes.

Params type `ReadFile`, result type `FileContent`.

Errors: not_found

```json params
{
  "file": "fil_01M74XBRM00000000000000003",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "data": "iVBORyBub3QgcmVhbGx5",
  "file": {
    "added_by": "builder",
    "attached_to": null,
    "evidence": null,
    "hash": "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
    "id": "fil_01M74XBRM00000000000000003",
    "media_type": "image/png",
    "name": "sketch.png",
    "size": 48213
  }
}
```

### `files.remove`

Removes a file to save space. The removal is logged.

Params type `RemoveFile`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "file": "fil_01M74XBRM00000000000000003",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `jobs.cancel`

Cancels a scheduled job. A job that has fired, or was cancelled, is `wrong_state`.

Params type `CancelJob`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "job": "job_01M74XBRM00000000000000009",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `actions.decide`

Approves or denies a held action, and returns once what it calls for is done: on Approve a held tool call is carried out (a deploy is started, and its result reaches the agent when it is done), a held merge's approval is recorded as of the change it was held with and it lands (or, when what it goes into moved meanwhile, it is made again, and lands once its check passes only if it carries the same change, and is held for review again if not), and a held command or request out is allowed once, for the agent's next try; on Deny nothing runs, and a held merge is sent back as by `merges.send_back` with no note. Either way the agent is told through its inbox. An action that is not held is `wrong_state`; a merge whose change cannot be read from the repository is `rejected`, and stays held.

Params type `DecideAction`, result type `Done`.

Errors: not_found, wrong_state, rejected

```json params
{
  "action": "act_01M74XBRM0000000000000000A",
  "decision": "approved",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `agents.set_budget`

Sets a lead's budget. All leads' budgets together may not pass the project's total.

Params type `SetLeadBudget`, result type `Done`.

Errors: not_found, rejected

```json params
{
  "budget": 15000000,
  "lead": "agt_01M74XBRM00000000000000002",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `agents.set_effort`

Sets an agent's effort range. A driver outside the new range is handed on.

Params type `SetEffortRange`, result type `Done`.

Errors: not_found, rejected

```json params
{
  "agent": "agt_01M74XBRM00000000000000002",
  "project": "prj_01M74XBRM00000000000000001",
  "range": {
    "max": "high",
    "min": "low"
  }
}
```

```json result
{}
```

### `agents.set_appearance`

Sets how an agent looks: the outline of its face and its colour. A retired agent is `wrong_state`.

Params type `SetAppearance`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "agent": "agt_01M74XBRM00000000000000002",
  "appearance": {
    "hue": "teal",
    "outline": "hexagon"
  },
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `team.revert`

Reverts a change to the team from its history, named by the event that made it. The change that undoes it is worked out from the log and applied as one event, and the chief is told. A change the team has moved on from, because an agent it touched is at work, has moved or has had its charter rewritten since, or one already reverted, is `wrong_state` with why. The first team is not reverted.

Params type `RevertTeamChange`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "change": 42,
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `agents.replace_driver`

Replaces the driver acting for an agent. The work hands off the way any handoff does.

Params type `ReplaceDriver`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "agent": "agt_01M74XBRM00000000000000002",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `agents.inbox`

What has been delivered to an agent and not yet handled.

Params type `ReadInbox`, result type `Inbox`.

Errors: not_found

```json params
{
  "agent": "agt_01M74XBRM00000000000000002",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "items": [
    {
      "being_handled": false,
      "id": "inb_01M74XBRM0000000000000000E",
      "item": {
        "task": {
          "task": "tsk_01M74XBRM00000000000000005"
        }
      }
    }
  ]
}
```

### `agents.waits`

What an agent is waiting for, each with its deadline.

Params type `ReadWaits`, result type `Waits`.

Errors: not_found

```json params
{
  "agent": "agt_01M74XBRM00000000000000002",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "waits": [
    {
      "deadline": 1794474000000,
      "deadline_job": "job_01M74XBRM00000000000000009",
      "id": "wai_01M74XBRM0000000000000000B",
      "on": {
        "report": "tsk_01M74XBRM00000000000000005"
      }
    }
  ]
}
```

### `drivers.stop`

Stops a driver. Its work is handed to another.

Params type `StopDriver`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "driver": "drv_01M74XBRM00000000000000004",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `drivers.start_pack`

The start pack a driver was given.

Params type `ReadStartPack`, result type `StartPack`.

Errors: not_found

```json params
{
  "driver": "drv_01M74XBRM00000000000000004",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "text": "# Charter\n..."
}
```

### `memories.list`

An agent's memory notes with their text.

Params type `ListMemories`, result type `Memories`.

Errors: not_found

```json params
{
  "agent": "agt_01M74XBRM00000000000000002",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "notes": [
    {
      "body": "Deploys go through `make ship`.",
      "commit": "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
      "name": "deploys.md",
      "sources": [
        12,
        40
      ],
      "written": 1794387601000
    }
  ]
}
```

### `skills.list`

Skills with their text: shared ones, or one scope's.

Params type `ListSkills`, result type `Skills`.

Errors: not_found

```json params
{
  "project": "prj_01M74XBRM00000000000000001",
  "scope": "shared"
}
```

```json result
{
  "skills": [
    {
      "body": "---\nname: deploy\ndescription: How to deploy.\nversion: 3\n---\n",
      "description": "How to deploy.",
      "skill": {
        "name": "deploy",
        "scope": "shared"
      },
      "version": 3
    }
  ]
}
```

### `skills.write`

Writes a skill, new or changed, to the main branch as the builder. It is a git commit and an event, and agents started after it load the new text.

Params type `WriteSkill`, result type `SkillWritten`.

Errors: not_found, rejected, wrong_state

```json params
{
  "project": "prj_01M74XBRM00000000000000001",
  "skill": {
    "name": "deploy",
    "scope": "shared"
  },
  "text": "---\nname: deploy\ndescription: How to deploy.\n---\n"
}
```

```json result
{
  "commit": "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
  "version": 4
}
```

### `trials.list`

Reflection's trials, oldest first, with both arms' runs and scores, the verdict, and why one was discarded or stopped.

Params type `ListTrials`, result type `Trials`.

Errors: not_found

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "trials": []
}
```

## Notifications

### `events.event`

One event of the daemon's log or a project's, on an events subscription.

```json notice
{
  "envelope": {
    "at": 1794387603000,
    "by": "builder",
    "event": {
      "message_sent": {
        "attachments": [
          "fil_01M74XBSK80000000000000003"
        ],
        "body": "A landing page for Fernleaf, a plant shop, with a waitlist. Sketch attached.",
        "id": "msg_01M74XBSK80000000000000002",
        "in_reply_to": null,
        "route": "builder_to_ceo"
      }
    },
    "seq": 3
  },
  "log": "project",
  "project": "prj_01M74XBRM00000000000000001",
  "subscription": 1
}
```

### `transcript.entry`

One entry of an agent's transcript, on a transcript subscription.

```json notice
{
  "entry": {
    "at": 1794387630000,
    "driver": "drv_01M74XBRM00000000000000004",
    "item": {
      "call": "toolu_01",
      "input": {
        "command": "cargo test"
      },
      "name": "bash",
      "type": "tool_call"
    }
  },
  "position": 42,
  "subscription": 2
}
```

### `terminal.chunk`

One chunk of a driver's terminal, on a terminal subscription.

```json notice
{
  "chunk": {
    "at": 1794387631000,
    "what": {
      "bytes": "Y2FyZ28gdGVzdA0K",
      "type": "output"
    }
  },
  "position": 3,
  "subscription": 3
}
```

### `subscription.closed`

The daemon ended a subscription itself.

```json notice
{
  "because": "lagged",
  "subscription": 1
}
```

## Errors

An error is `{"code": n, "message": "...", "data": ...}`. The `message` is for people. `data` is there only where
a code says what it holds. The codes are:

| Name | Code | Meaning |
|---|---|---|
| `parse_error` | -32700 | The line was not JSON. |
| `invalid_request` | -32600 | The JSON was not a message this protocol uses. |
| `method_not_found` | -32601 | No such method. |
| `invalid_params` | -32602 | The params do not fit the method, an id is of the wrong kind, or bytes are not base64. |
| `internal` | -32603 | A fault in the daemon, not in the request. |
| `not_found` | -32001 | A project, agent, task, file or other record the request names does not exist. |
| `wrong_state` | -32002 | The record exists but is in a state that does not allow this: deciding an action that is not held, cancelling a job that has fired. |
| `rejected` | -32003 | The request is well formed but breaks a rule: a lead's budgets would pass the project's total, a directory is not usable as a project. The message says which. |
| `too_large` | -32004 | A line or a file over the limit. |
| `unsupported_protocol` | -32005 | The client is another build than the daemon. `data` is the daemon's welcome. |
| `unknown_subscription` | -32006 | The subscription id is not open on this connection. |
| `unavailable` | -32007 | The daemon cannot do it now: it is shutting down, or nothing on this machine can serve the request. |

## Resources

Every resource of the design is reached in one of three ways: read from the snapshot and kept current by the
event stream, read or changed by a method, or both. A method only changes a resource by asking the daemon,
which appends events; the client sees the result in the stream, not in the response.

| Resource | Read | Changed by |
|---|---|---|
| `/machines/` | snapshot, `daemon.get` | `machines.set_cap` |
| `/harnesses/` | snapshot, `daemon.get` | `harnesses.rescan`, `projects.set` (allow or disallow a harness and model) |
| `/credentials/` | snapshot, `daemon.get` (reference, name, scope: never the value) | `credentials.add`, `.replace`, `.set_scope`, `.remove`, `decision_model.connect`, `.disconnect`, `integrations.connect_homebox`, `.connect_github`, `.disconnect` |
| daemon settings | snapshot, `daemon.get` | `daemon.set_setting`; the decision model by `decision_model.connect` and `.disconnect`; Homebox and GitHub by `integrations.connect_homebox`, `.connect_github` and `.disconnect` |
| `/integrations/` | `integrations.list`, `integrations.homebox_projects`; each connection is a daemon setting | `integrations.connect_homebox`, `.connect_github`, `.disconnect` |
| `/projects/` | snapshot, `projects.list`, `projects.get` | `projects.create`, `projects.rename`, `projects.set`, `projects.reflect`, `projects.link_homebox`, `.unlink_homebox`, `projects.deploy` |
| `/events` | `events.subscribe`, `events.read` | not changed by clients |
| `/agents/` | snapshot (team, state, look, current task and driver) | `agents.set_budget`, `agents.set_effort`, `agents.set_appearance`, `agents.replace_driver` |
| `/agents/{id}/inbox` | `agents.inbox` | by the daemon |
| `/agents/{id}/waits` | `agents.waits` | by the daemon |
| `/agents/{id}/transcript` | `transcript.read`, `transcript.subscribe` | by the daemon |
| `/drivers/{id}/terminal` | `terminal.read`, `terminal.subscribe` | by the daemon |
| `/drivers/` | snapshot, `drivers.start_pack` | `drivers.stop` |
| `/tasks/` | snapshot: the tree (`ProjectState::roots`, `subtasks`, `rollup`), each task's thread (`ProjectState::thread`) and its merge (`ProjectState::merge_of`); a merge's diff, `merges.diff` | `tasks.raise`, `comments.post`, `merges.send_back`, `merges.check_again`; the chief opens the builder's work |
| `/messages/` | snapshot (the chat) | `chat.send` |
| `/jobs/` | snapshot | `jobs.cancel` |
| `/actions/` | snapshot | `actions.decide` |
| `/specs/` | snapshot | by agents |
| `/files/` | snapshot (each file's thread with `ProjectState::thread`), `files.read` | `files.upload`, `files.remove`, `comments.post` |
| `/ledger/` | snapshot (spend per project, lead and agent, tokens); each charge is an event, read with `events.read` | by the daemon |
| `/memories/` | `memories.list` | by agents |
| `/skills/` | snapshot (loaded skills and committed versions), `skills.list` | by agents and trials |
| `/trials/` | snapshot, `trials.list` | by the lab |
