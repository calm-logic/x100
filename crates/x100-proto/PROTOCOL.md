## Methods

### `hello`

The first request on a connection. The client gives its protocol version and build; the daemon answers with its own if they are the same, and refuses with its welcome as the error's data if not.

Params type `Hello`, result type `Welcome`.

Errors: unsupported_protocol

```json params
{
  "build": "3f9a1c2e5d4b",
  "client": "x100-app",
  "protocol": 3,
  "replace_if_idle": false
}
```

```json result
{
  "build": "3f9a1c2e5d4b",
  "pid": 4242,
  "protocol": 3,
  "replacing": false
}
```

### `events.subscribe`

Subscribes to the daemon's log and every project's. Without `resume` the result carries a snapshot, and every event notified on the subscription is after it, once, in order, per log. With `resume`, the events after the cursor are notified first and the result carries no snapshot. A project created later is followed from its first event. With `only`, just the projects it names are followed, and one created later is not. One of them that `resume` does not name comes whole in `added`, and one that is not open is left out.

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
      "seq": 1,
      "settings": {
        "accounts": [],
        "build_cleanup_margin": 21474836480,
        "build_memory_floor": 8589934592,
        "build_output_cap": 32212254720,
        "build_slots": 2,
        "build_slots_dir": null,
        "compact_at_context": 40,
        "cool_off": {
          "nanos": 0,
          "secs": 600
        },
        "decision_threshold": 70,
        "default_wait_deadline": {
          "nanos": 0,
          "secs": 86400
        },
        "desktop_notifications": true,
        "disk_floor": 26843545600,
        "github": null,
        "gitlab": false,
        "homebox": null,
        "last_turn_limit": {
          "nanos": 0,
          "secs": 180
        },
        "lead_and_delegators_below": 97,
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
        "retire_at_context": 50,
        "run_without_sandbox": false,
        "sandbox_programs": [],
        "stall_timeout": {
          "nanos": 0,
          "secs": 300
        },
        "start_pack_share": 50,
        "stuck_connection_after": {
          "nanos": 0,
          "secs": 3600
        },
        "stuck_renudge_after": {
          "nanos": 0,
          "secs": 14400
        },
        "stuck_review_after": {
          "nanos": 0,
          "secs": 3600
        },
        "terminal_connections_per_login": 4,
        "turns_without_progress": 3,
        "upgrade_wait": {
          "nanos": 0,
          "secs": 1200
        }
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
            "id": "agt_01M74XBRM00000000000000001",
            "inbox": {
              "items": {}
            },
            "items": {},
            "joined": 1794387601000,
            "leases": [],
            "name": "Lead",
            "open_tasks": [],
            "processes": {},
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
        "chat": [],
        "environments": {
          "env_00000000000000000000000001": {
            "id": "env_00000000000000000000000001",
            "kind": {
              "local": {}
            },
            "name": "Local",
            "purpose": "compute",
            "status": "active"
          }
        },
        "failures_in_row": {},
        "files": {},
        "jobs": {},
        "lead_turn": {
          "answered": {},
          "news": [],
          "private": [],
          "switches": [],
          "waits": []
        },
        "leases": {},
        "messages": {},
        "project": {
          "code_dir": null,
          "created": 1794387601000,
          "homebox": null,
          "identity": {
            "intent": "",
            "name": "Fernleaf"
          },
          "lead": "agt_01M74XBRM00000000000000001",
          "paused": null,
          "preview": null,
          "repository": null,
          "settings": {
            "allowed": [
              "hns_00000000000000000000000002",
              "hns_00000000000000000000000003"
            ],
            "ask_me_about": "high_risk_only",
            "budget": 50000000,
            "code_mode": false,
            "effort": {
              "max": "max",
              "min": "low"
            },
            "max_delegation_depth": 4,
            "max_open_children": 32,
            "reflection": {
              "after_accepted": false,
              "every": "off"
            },
            "remote_repo": false,
            "review": {
              "check": null,
              "merges": null
            },
            "sandbox": {
              "build_room": null,
              "env": {},
              "show": []
            },
            "spec_dir": "specs",
            "specs": true
          }
        },
        "reflections": [],
        "reminded": [],
        "room_wait_overdue": {},
        "room_wait_since": {},
        "runs": {},
        "seq": 1,
        "signals": [],
        "skills": [],
        "spent": 0,
        "stops": [],
        "tasks": {},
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

Ends a subscription, of events, of a thread or of a terminal.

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
          "lead": "agt_01M74XBRM00000000000000001",
          "name": "Fernleaf",
          "settings": {
            "allowed": [
              "hns_00000000000000000000000002",
              "hns_00000000000000000000000003"
            ],
            "ask_me_about": "high_risk_only",
            "budget": 50000000,
            "code_mode": false,
            "effort": {
              "max": "max",
              "min": "low"
            },
            "max_delegation_depth": 4,
            "max_open_children": 32,
            "reflection": {
              "after_accepted": false,
              "every": "off"
            },
            "remote_repo": false,
            "review": {
              "check": null,
              "merges": null
            },
            "sandbox": {
              "build_room": null,
              "env": {},
              "show": []
            },
            "spec_dir": "specs",
            "specs": true
          }
        }
      },
      "seq": 1
    },
    {
      "at": 1794387602000,
      "by": "builder",
      "event": {
        "code_dir_set": {
          "dir": "/home/builder/x100/fernleaf"
        }
      },
      "seq": 2
    }
  ],
  "log": "project"
}
```

### `threads.list`

Lists the threads of a project, or of one agent or task: each run's own, across its lease generations, and each subagent's under it, with its task, model, times, state and whether its capture is partial.

Params type `ListThreads`, result type `ThreadList`.

Errors: not_found

```json params
{
  "agent": "agt_01M74XBRM00000000000000002",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "threads": [
    {
      "capture": {
        "type": "whole"
      },
      "effort": "medium",
      "entries": 41,
      "harness": "hns_01M74XBRM00000000000000003",
      "key": {
        "agent": "agt_01M74XBRM00000000000000002",
        "run": "run_01M74XBRM00000000000000004"
      },
      "model": "claude-sonnet-5-5",
      "run": "run_01M74XBRM00000000000000004",
      "started": 1794387620000,
      "state": "running",
      "task": "tsk_01M74XBRM00000000000000005",
      "terminal": true
    },
    {
      "capture": {
        "type": "whole"
      },
      "description": "Find where the log is read",
      "effort": "medium",
      "ended": 1794387640000,
      "entries": 9,
      "harness": "hns_01M74XBRM00000000000000003",
      "how": "completed",
      "key": {
        "agent": "agt_01M74XBRM00000000000000002",
        "call": "toolu_01",
        "run": "run_01M74XBRM00000000000000004"
      },
      "kind": "Explore",
      "model": "claude-sonnet-5-5",
      "run": "run_297R22BPBNZE150MX02NVQJWKT",
      "started": 1794387620000,
      "state": "ended",
      "task": "tsk_01M74XBRM00000000000000005",
      "terminal": false
    }
  ]
}
```

### `usage.tools`

Where an agent's input tokens go, by tool: for every tool call in the project's runs, or in one agent's if `agent` is given, the call's input and result in estimated tokens (about four ASCII characters or one other character a token), and how many later model requests carried the result before the conversation was compacted, resumed as a new one or ended. A subagent's conversation is counted in its own context. The answer holds the totals, a row for each tool and for each shell program (the command's real program, and how many calls were piped through `head` or `tail`), the twenty calls that were carried most with where each sits in its thread, and `input_tokens`, the input the project or agent was billed for, which the shares are read against. It is derived on read from the threads.

Params type `ReadToolUsage`, result type `x100_core::tool_usage::ToolUsage`.

Errors: not_found

```json params
{
  "agent": "agt_01M74XBRM00000000000000002",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "by_program": [
    {
      "calls": 2,
      "carried_tokens": 20000,
      "name": "cargo",
      "result_tokens": 2000,
      "trimmed": 1
    }
  ],
  "by_tool": [
    {
      "calls": 2,
      "carried_tokens": 20000,
      "name": "Bash",
      "result_tokens": 2000,
      "trimmed": 1
    },
    {
      "calls": 1,
      "carried_tokens": 1000,
      "name": "Read",
      "result_tokens": 100,
      "trimmed": 0
    }
  ],
  "input_tokens": 90000,
  "top_calls": [
    {
      "agent": "agt_01M74XBRM00000000000000002",
      "answered": true,
      "at": 1764461400000,
      "call": "toolu_12",
      "carried_requests": 10,
      "carried_tokens": 10000,
      "input_tokens": 9,
      "position": 12,
      "program": "cargo",
      "result_tokens": 1000,
      "shown": "cargo test 2>&1 | tail -40",
      "thread": "agt_01M74XBRM00000000000000002/run_01M74XBRM00000000000000004",
      "tool": "Bash",
      "trimmed": true
    }
  ],
  "total": {
    "calls": 3,
    "carried_tokens": 21000,
    "name": "all",
    "result_tokens": 2100,
    "trimmed": 1
  }
}
```

### `runs.list`

Lists every run of a project, oldest first, as the lineage from the project lead: each run's id, its parent run, its agent's id and name, its purpose, the task it holds and that task's title (the project's name for a run that holds none), its state (opened, working, waiting, warm, ended or failed), its latest lease's harness, model and effort, when it opened, was last active and ended, and what it spent. A run that continues an earlier one names it in `continues`. `reuse_refused` says why its delegator's `delegate` with `reuse` would refuse it, by the same rule `delegate` applies, and is left out when it would not.

Params type `ListRuns`, result type `RunList`.

Errors: not_found

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "runs": [
    {
      "active": 1794387630000,
      "ended": null,
      "lease": null,
      "name": "Lead",
      "opened": 1794387610000,
      "phase": "waiting",
      "run": {
        "agent": "agt_01M74XBRM00000000000000001",
        "id": "run_01M74XBRM00000000000000003",
        "purpose": "lead"
      },
      "spent": 2000000,
      "title": "Fernleaf"
    },
    {
      "active": 1794387640000,
      "ended": null,
      "lease": {
        "effort": "medium",
        "harness": "hns_01M74XBRM00000000000000003",
        "machine": "mch_01M74XBRM0000000000000000C",
        "model": "claude-sonnet-5-5",
        "view": "headless",
        "why": {
          "new_task": {
            "task": "tsk_01M74XBRM00000000000000005"
          }
        }
      },
      "name": "Tech",
      "opened": 1794387620000,
      "phase": "working",
      "reuse_refused": {
        "open": {
          "run": "run_01M74XBRM00000000000000004"
        }
      },
      "run": {
        "agent": "agt_01M74XBRM00000000000000002",
        "id": "run_01M74XBRM00000000000000004",
        "parent": "run_01M74XBRM00000000000000003",
        "purpose": "work",
        "task": "tsk_01M74XBRM00000000000000005"
      },
      "spent": 1000000,
      "title": "Build the site"
    },
    {
      "active": 1794387660000,
      "ended": 1794387660000,
      "lease": null,
      "name": "Docs",
      "opened": 1794387650000,
      "phase": "ended",
      "reuse_refused": {
        "open": {
          "run": "run_01M74XBRM00000000000000008"
        }
      },
      "run": {
        "agent": "agt_01M74XBRM00000000000000006",
        "id": "run_01M74XBRM00000000000000007",
        "parent": "run_01M74XBRM00000000000000004",
        "purpose": "work",
        "task": "tsk_01M74XBRM00000000000000009"
      },
      "spent": 1000000,
      "title": "Write the API docs"
    },
    {
      "active": 1794387680000,
      "ended": null,
      "lease": {
        "effort": "low",
        "harness": "hns_01M74XBRM00000000000000003",
        "machine": "mch_01M74XBRM0000000000000000C",
        "model": "claude-sonnet-5-5",
        "view": "headless",
        "why": {
          "continued": {
            "from": "run_01M74XBRM00000000000000007",
            "why": "no_session"
          }
        }
      },
      "name": "Docs",
      "opened": 1794387670000,
      "phase": "working",
      "reuse_refused": {
        "open": {
          "run": "run_01M74XBRM00000000000000008"
        }
      },
      "run": {
        "agent": "agt_01M74XBRM00000000000000006",
        "continues": "run_01M74XBRM00000000000000007",
        "id": "run_01M74XBRM00000000000000008",
        "parent": "run_01M74XBRM00000000000000004",
        "purpose": "work",
        "task": "tsk_01M74XBRM0000000000000000A"
      },
      "spent": 1000000,
      "title": "Document the new route"
    }
  ]
}
```

### `threads.search`

Searches thread passages or reads a bounded window around a typed reference.

Params type `SearchThreads`, result type `ThreadMatches`.

Errors: not_found

```json params
{
  "filter": {},
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "passages": []
}
```

### `threads.read`

Reads a page of one thread after a per-thread position cursor. Rows come from the unified `thread_items` table in position order, including gate actions and landings. `more` says whether the thread held more than the page.

Params type `ReadThread`, result type `ThreadPage`.

Errors: not_found

```json params
{
  "after": 40,
  "limit": 100,
  "project": "prj_01M74XBRM00000000000000001",
  "thread": {
    "agent": "agt_01M74XBRM00000000000000002",
    "run": "run_01M74XBRM00000000000000004"
  }
}
```

```json result
{
  "info": {
    "capture": {
      "type": "whole"
    },
    "effort": "medium",
    "entries": 41,
    "harness": "hns_01M74XBRM00000000000000003",
    "key": {
      "agent": "agt_01M74XBRM00000000000000002",
      "run": "run_01M74XBRM00000000000000004"
    },
    "model": "claude-sonnet-5-5",
    "run": "run_01M74XBRM00000000000000004",
    "started": 1794387620000,
    "state": "running",
    "task": "tsk_01M74XBRM00000000000000005",
    "terminal": true
  },
  "slice": {
    "cursor": 42,
    "more": false,
    "rows": [
      {
        "after": 912,
        "agent_id": "agt_01M74XBRM00000000000000002",
        "at": 1794387630000,
        "author": "agt_01M74XBRM00000000000000002",
        "body": {
          "text": "Reading the migration first.",
          "type": "thinking"
        },
        "item_id": "msg_41",
        "lease": "run_01M74XBRM00000000000000004/1",
        "position": 41,
        "run_id": "run_01M74XBRM00000000000000004",
        "streaming": false,
        "thread": "agt_01M74XBRM00000000000000002/run_01M74XBRM00000000000000004",
        "thread_kind": "run",
        "visibility": "run_private"
      },
      {
        "after": 912,
        "agent_id": "agt_01M74XBRM00000000000000002",
        "at": 1794387631000,
        "author": "agt_01M74XBRM00000000000000002",
        "body": {
          "action": "act_01M74XBRM00000000000000006",
          "brief": {
            "kind": "command",
            "text": "cargo test"
          },
          "steps": [
            {
              "at": 1794387631000,
              "step": {
                "type": "held"
              }
            }
          ],
          "type": "action"
        },
        "item_id": "action:57",
        "lease": "run_01M74XBRM00000000000000004/1",
        "position": 42,
        "run_id": "run_01M74XBRM00000000000000004",
        "streaming": false,
        "thread": "agt_01M74XBRM00000000000000002/run_01M74XBRM00000000000000004",
        "thread_kind": "run",
        "visibility": "run_private"
      }
    ]
  }
}
```

### `needs.open`

Lists a project's open needs, oldest first: the cards in its lead thread that wait for the builder and are not settled, each the stored row with the ids its buttons act on. Held actions, held merges and questions wait in the dock and are not among them.

Params type `OpenNeeds`, result type `NeedList`.

Errors: not_found

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "needs": [
    {
      "after": 912,
      "agent_id": "agt_01M74XBRM00000000000000002",
      "at": 1794387630000,
      "author": "x100",
      "body": {
        "need": {
          "waiting": {
            "kind": {
              "stopped": {
                "target": {
                  "agent": "agt_01M74XBRM00000000000000002"
                }
              }
            },
            "since": 1794387630000
          }
        },
        "type": "need"
      },
      "item_id": "need:3",
      "position": 57,
      "streaming": true,
      "thread": "lead",
      "thread_kind": "lead",
      "visibility": "shared"
    }
  ]
}
```

### `waiting.list`

Lists everything that waits for the builder in every project that is not archived, oldest first, in the words the clients show: held actions, merges to review, checks that could not run, questions and the cards of `needs.open`. `detail` is what a held action would do, how much a merge changes and what the agent reported of it, or the end of a check's output. `why` is why an action is held, and `risk` how risky it was rated. `cut` says that a text was over 4,000 characters and ends early. `asks_for_a_path` marks a request that a paired phone may deny and not approve.

Params type `ListWaiting`, result type `WaitingList`.

Errors: none

```json params
{}
```

```json result
{
  "waiting": [
    {
      "asks_for_a_path": false,
      "cut": false,
      "detail": null,
      "label": "Held action",
      "name": "Fernleaf",
      "project": "prj_01M74XBRM00000000000000001",
      "risk": "medium",
      "title": "Tech wants to run git push origin main",
      "waiting": {
        "kind": {
          "held": {
            "action": "act_01M74XBRM0000000000000000A",
            "agent": "agt_01M74XBRM00000000000000002"
          }
        },
        "since": 1794387630000
      },
      "why": "A push leaves this machine."
    }
  ]
}
```

### `tasks.list`

Lists a project's tasks without the rest of the project, in the order of the task tree: each task after the task it is part of. `state` is its status in the words the clients show, such as `Check failed` for one in review. `live` says that its agent is at work on it now. `note` is the last progress its agent told. `needs_you` counts what waits for the builder on it. A title or a note over 300 characters is cut. What was said on a task is its own thread, read with `threads.read`.

Params type `ListTasks`, result type `TaskList`.

Errors: not_found

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "tasks": [
    {
      "assignee": "agt_01M74XBRM00000000000000002",
      "assignee_name": "Tech",
      "comments": 2,
      "conversation": null,
      "done": null,
      "level": "epic",
      "live": true,
      "needs_you": 1,
      "note": "The footer is laid out.",
      "number": 4,
      "opened": 1794387620000,
      "parent": null,
      "priority": "normal",
      "state": "In progress",
      "status": "in_progress",
      "task": "tsk_01M74XBRM00000000000000005",
      "title": "Build the site"
    }
  ]
}
```

### `chat.overview`

What a client needs to show and write the project lead's chat without the rest of the project. `run` is the lead's latest run, whose thread holds its work, and `phase` what it is doing. `pick` is the model and effort picked for the lead, and `models` those that the project's harnesses offer. `conversations` are the chat's, and `messages` pairs each message outside the first conversation with the conversation it is in. From each position in `turns` on, the lead's work belongs to the conversation named there, or to the first one if none is. From each position in `narration` on, the lead's own text is shown or hidden. `held_back` are the reports that are not shown before their review ends.

Params type `ReadChatOverview`, result type `ChatOverview`.

Errors: not_found

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "conversations": [
    {
      "target": "primary",
      "title": "Build me a site"
    }
  ],
  "efforts": [
    "medium",
    "high"
  ],
  "held_back": [
    910
  ],
  "lead": "agt_01M74XBRM00000000000000002",
  "messages": [
    [
      "msg_01M74XBRM00000000000000007",
      "msg_01M74XBRM00000000000000006"
    ]
  ],
  "models": [
    {
      "efforts": [
        "medium",
        "high"
      ],
      "label": "Claude Sonnet 5.5",
      "model": "claude-sonnet-5-5",
      "provider": "claude_code",
      "provider_label": "Claude Code",
      "short_label": "Sonnet 5.5"
    }
  ],
  "narration": [
    [
      905,
      false
    ]
  ],
  "phase": "working",
  "pick": {
    "effort": "high",
    "model": "claude-sonnet-5-5"
  },
  "run": "run_01M74XBRM00000000000000004",
  "turns": [
    [
      900,
      "msg_01M74XBRM00000000000000006"
    ]
  ]
}
```

### `threads.subscribe`

Follows a thread: the rows after `after` are notified first, then new or updated rows as `thread_items` gains them. The result returns current rows at the requested `refresh` positions at or before `after`, from the same snapshot as the backlog.

Params type `SubscribeThread`, result type `ThreadSubscribed`.

Errors: not_found

```json params
{
  "after": 42,
  "project": "prj_01M74XBRM00000000000000001",
  "refresh": [
    41
  ],
  "thread": {
    "agent": "agt_01M74XBRM00000000000000002",
    "run": "run_01M74XBRM00000000000000004"
  }
}
```

```json result
{
  "info": {
    "capture": {
      "type": "whole"
    },
    "effort": "medium",
    "entries": 41,
    "harness": "hns_01M74XBRM00000000000000003",
    "key": {
      "agent": "agt_01M74XBRM00000000000000002",
      "run": "run_01M74XBRM00000000000000004"
    },
    "model": "claude-sonnet-5-5",
    "run": "run_01M74XBRM00000000000000004",
    "started": 1794387620000,
    "state": "running",
    "task": "tsk_01M74XBRM00000000000000005",
    "terminal": true
  },
  "refreshed": [
    {
      "after": 912,
      "agent_id": "agt_01M74XBRM00000000000000002",
      "at": 1794387630000,
      "author": "agt_01M74XBRM00000000000000002",
      "body": {
        "text": "Reading the migration first.",
        "type": "thinking"
      },
      "item_id": "msg_41",
      "lease": "run_01M74XBRM00000000000000004/1",
      "position": 41,
      "run_id": "run_01M74XBRM00000000000000004",
      "streaming": false,
      "thread": "agt_01M74XBRM00000000000000002/run_01M74XBRM00000000000000004",
      "thread_kind": "run",
      "visibility": "run_private"
    }
  ],
  "subscription": 4
}
```

### `terminal.read`

Reads a page of a run's terminal, after a position. Each lease generation of the run has its own terminal: `generation` names one, and without it the run's latest generation is read.

Params type `ReadTerminal`, result type `TerminalPage`.

Errors: not_found

```json params
{
  "after": null,
  "generation": 1,
  "limit": 100,
  "project": "prj_01M74XBRM00000000000000001",
  "run": "run_01M74XBRM00000000000000004"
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

Follows the terminal of one lease generation of a run, the latest when `generation` is left out: the chunks after `after` are notified first, then new ones as they are written, with none missed or repeated. A generation with no terminal is `not_found`.

Params type `SubscribeTerminal`, result type `TerminalSubscribed`.

Errors: not_found

```json params
{
  "after": 2,
  "project": "prj_01M74XBRM00000000000000001",
  "run": "run_01M74XBRM00000000000000004"
}
```

```json result
{
  "subscription": 3
}
```

### `terminal.resize`

Sets the terminal of a run's live lease to `cols` by `rows`, the cells a viewer's pane holds, and its program redraws itself at that size. The resize is recorded among the lease's chunks where the program's output starts to follow it, and a size the terminal has already records nothing. It is the only thing a viewer sends a terminal. A run with no terminal is `not_found`, one with no live lease `wrong_state`, and a size outside 20 by 5 to 1000 by 500 `rejected`.

Params type `ResizeTerminal`, result type `Done`.

Errors: not_found, wrong_state, rejected

```json params
{
  "cols": 104,
  "project": "prj_01M74XBRM00000000000000001",
  "rows": 48,
  "run": "run_01M74XBRM00000000000000004"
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
  "seq": 1,
  "settings": {
    "accounts": [],
    "build_cleanup_margin": 21474836480,
    "build_memory_floor": 8589934592,
    "build_output_cap": 32212254720,
    "build_slots": 2,
    "build_slots_dir": null,
    "compact_at_context": 40,
    "cool_off": {
      "nanos": 0,
      "secs": 600
    },
    "decision_threshold": 70,
    "default_wait_deadline": {
      "nanos": 0,
      "secs": 86400
    },
    "desktop_notifications": true,
    "disk_floor": 26843545600,
    "github": null,
    "gitlab": false,
    "homebox": null,
    "last_turn_limit": {
      "nanos": 0,
      "secs": 180
    },
    "lead_and_delegators_below": 97,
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
    "retire_at_context": 50,
    "run_without_sandbox": false,
    "sandbox_programs": [],
    "stall_timeout": {
      "nanos": 0,
      "secs": 300
    },
    "start_pack_share": 50,
    "stuck_connection_after": {
      "nanos": 0,
      "secs": 3600
    },
    "stuck_renudge_after": {
      "nanos": 0,
      "secs": 14400
    },
    "stuck_review_after": {
      "nanos": 0,
      "secs": 3600
    },
    "terminal_connections_per_login": 4,
    "turns_without_progress": 3,
    "upgrade_wait": {
      "nanos": 0,
      "secs": 1200
    }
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

### `machines.list`

Every machine x100 knows: the one the daemon runs on, and those the builder added, each with how it is reached, its confirmed host key's fingerprint, its risk floor and its last known health.

Params type `ListMachines`, result type `MachineList`.

Errors: none

```json params
{}
```

```json result
{
  "machines": [
    {
      "cap": 0,
      "harnesses": [],
      "health": "host_key_changed",
      "id": "mch_01M74XBRM0000000000000000D",
      "name": "mac",
      "passed_over": [],
      "reach": {
        "ssh": {
          "host": "mac-mini",
          "host_key": {
            "algorithm": "ssh-ed25519",
            "sha256": "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU"
          },
          "user": "ant"
        }
      },
      "risk_floor": "medium"
    }
  ]
}
```

### `machines.scan`

Asks a machine for its SSH host keys and returns their fingerprints, for the builder to compare with the machine's own. Nothing is trusted or recorded. `wrong_state` says why the machine gave none.

Params type `ScanMachine`, result type `HostKeysOffered`.

Errors: wrong_state

```json params
{
  "host": "mac-mini",
  "port": 2222,
  "user": "ant"
}
```

```json result
{
  "keys": [
    {
      "algorithm": "ssh-ed25519",
      "sha256": "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU"
    }
  ]
}
```

### `machines.add`

Adds a machine reached over SSH, with the host key the builder compared and confirmed. The key is read again and `rejected` unless the machine still offers it, as is a name or an address another machine has. Every command there is rated at least `risk_floor`. No agent may use the machine until the builder gives a project an environment on it, and it never runs agents.

Params type `AddMachine`, result type `MachineJoined`.

Errors: wrong_state, rejected

```json params
{
  "host": "mac-mini",
  "host_key": {
    "algorithm": "ssh-ed25519",
    "sha256": "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU"
  },
  "name": "mac",
  "risk_floor": "medium",
  "user": "ant"
}
```

```json result
{
  "machine": "mch_01M74XBRM0000000000000000D"
}
```

### `machines.confirm`

Confirms the host key a machine offers now, in place of the one confirmed before. Until then a machine whose key changed runs nothing.

Params type `ConfirmMachine`, result type `Done`.

Errors: not_found, wrong_state, rejected

```json params
{
  "host_key": {
    "algorithm": "ssh-ed25519",
    "sha256": "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU"
  },
  "machine": "mch_01M74XBRM0000000000000000D"
}
```

```json result
{}
```

### `machines.probe`

Connects to a machine once, answers what was found, and records it when it differs from what was known. Once a changed host key was found, the answer stays `host_key_changed` until `machines.confirm`.

Params type `ProbeMachine`, result type `MachineProbed`.

Errors: not_found, wrong_state

```json params
{
  "machine": "mch_01M74XBRM0000000000000000D"
}
```

```json result
{
  "health": {
    "reachable": {
      "architecture": "arm64",
      "system": "Darwin",
      "user": "ant"
    }
  }
}
```

### `machines.set_risk_floor`

Sets the least risk every command on a machine is rated at.

Params type `SetMachineRiskFloor`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "floor": "high",
  "machine": "mch_01M74XBRM0000000000000000D"
}
```

```json result
{}
```

### `machines.remove`

Removes a machine and forgets its host key. `wrong_state` while a project has an environment on it, and for the machine the daemon runs on.

Params type `RemoveMachine`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "machine": "mch_01M74XBRM0000000000000000D"
}
```

```json result
{}
```

### `machines.set_cap`

Sets the most live connections a machine may run.

Params type `SetMachineCap`, result type `Done`.

Errors: not_found, rejected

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

The machine's free memory and disk now, and its live connections. A client polls it while it shows them: room is measured, not recorded.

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

### `harnesses.release_window`

The builder releases an account's usage window that holds work back, when x100 held it wrongly. The window is left empty, with no reset and no limit, until the harness next reports it, and the reply says what it held. A window the account does not have is `not_found`, and one that holds no work back is `wrong_state`.

Params type `ReleaseWindow`, result type `WindowReleased`.

Errors: not_found, wrong_state

```json params
{
  "account": {
    "login": "/home/ada/.claude"
  },
  "window": "7-day"
}
```

```json result
{
  "limit": "Waiting for connection: Login 7-day usage limit 100%, resets Dec 1, 1am",
  "resets_at": 1796101200000,
  "used": 100
}
```

### `harnesses.connect`

Connects a provider account (Claude Code, Codex or Antigravity) with its own local login directory or API key so multiple accounts per provider can run with seamless handover. An API key goes to the vault scoped to the provider's host and is never returned.

Params type `ConnectHarness`, result type `HarnessConnected`.

Errors: rejected, unavailable

```json params
{
  "auth": {
    "login": {
      "dir": "/home/ada/.claude-work"
    }
  },
  "label": "Work Max",
  "provider": "claude_code"
}
```

```json result
{
  "harness": "hns_01M74XBRM0000000000000000D"
}
```

### `harnesses.disconnect`

Disconnects a builder-connected harness account and removes its vault key if it used one.

Params type `DisconnectHarness`, result type `Done`.

Errors: not_found

```json params
{
  "harness": "hns_01M74XBRM0000000000000000D"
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
  "value": "sk_test_not_a_real_key",
  "vault": "global"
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

Disconnects a decision model provider (or all configured providers when `provider` is omitted) and removes its key. With none enabled, nothing is classified: an unruled read goes through and an unruled write waits for the builder.

Params type `DisconnectDecisionModel`, result type `Done`.

Errors: none

```json params
{
  "provider": "jev"
}
```

```json result
{}
```

### `decision_model.set_enabled`

Enables or disables a configured decision model provider without removing its key.

Params type `SetDecisionModelEnabled`, result type `Done`.

Errors: not_found

```json params
{
  "enabled": false,
  "provider": "jev"
}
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
  "gitlab": {
    "connected": false,
    "logged_in": false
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

### `integrations.connect_gitlab`

Connects the local glab CLI after checking its sign-in to gitlab.com.

Params type `ConnectGitLab`, result type `Done`.

Errors: rejected

```json params
{}
```

```json result
{}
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

Lists projects with the sidebar's line for each, and how many things wait for the builder. `last` is the latest message or report in the project's chat, cut at 300 characters.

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
      "archived": false,
      "dir": "/home/ada/x100/fernleaf",
      "last": {
        "at": 1794387630000,
        "by_builder": false,
        "text": "The site is up."
      },
      "live": true,
      "name": "Fernleaf",
      "paused": false,
      "project": "prj_01M74XBRM00000000000000001",
      "waiting": 2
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
      "id": "agt_01M74XBRM00000000000000001",
      "inbox": {
        "items": {}
      },
      "items": {},
      "joined": 1794387601000,
      "leases": [],
      "name": "Lead",
      "open_tasks": [],
      "processes": {},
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
  "chat": [],
  "environments": {
    "env_00000000000000000000000001": {
      "id": "env_00000000000000000000000001",
      "kind": {
        "local": {}
      },
      "name": "Local",
      "purpose": "compute",
      "status": "active"
    }
  },
  "failures_in_row": {},
  "files": {},
  "jobs": {},
  "lead_turn": {
    "answered": {},
    "news": [],
    "private": [],
    "switches": [],
    "waits": []
  },
  "leases": {},
  "messages": {},
  "project": {
    "code_dir": null,
    "created": 1794387601000,
    "homebox": null,
    "identity": {
      "intent": "",
      "name": "Fernleaf"
    },
    "lead": "agt_01M74XBRM00000000000000001",
    "paused": null,
    "preview": null,
    "repository": null,
    "settings": {
      "allowed": [
        "hns_00000000000000000000000002",
        "hns_00000000000000000000000003"
      ],
      "ask_me_about": "high_risk_only",
      "budget": 50000000,
      "code_mode": false,
      "effort": {
        "max": "max",
        "min": "low"
      },
      "max_delegation_depth": 4,
      "max_open_children": 32,
      "reflection": {
        "after_accepted": false,
        "every": "off"
      },
      "remote_repo": false,
      "review": {
        "check": null,
        "merges": null
      },
      "sandbox": {
        "build_room": null,
        "env": {},
        "show": []
      },
      "spec_dir": "specs",
      "specs": true
    }
  },
  "reflections": [],
  "reminded": [],
  "room_wait_overdue": {},
  "room_wait_since": {},
  "runs": {},
  "seq": 1,
  "signals": [],
  "skills": [],
  "spent": 0,
  "stops": [],
  "tasks": {},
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

Creates a named project with its repository ready for work. The source names a new project, an existing folder, or a repository to clone. A local folder takes an optional `name`; without one the daemon infers it, in order, from the Cargo package or workspace package name, `package.json`'s `name`, `pyproject.toml`'s project or Poetry name, the first heading of `README.md`, and the folder name. A provider clone needs an authenticated local CLI connected in Settings. Creation requires an available harness. The first message starts the project lead.

Params type `CreateProject`, result type `ProjectCreated`.

Errors: rejected, unavailable

```json params
{
  "settings": {
    "allowed": [
      "hns_01M74XBRM00000000000000002"
    ],
    "ask_me_about": "high_risk_only",
    "budget": 50000000,
    "code_mode": false,
    "effort": {
      "max": "max",
      "min": "low"
    },
    "max_delegation_depth": 4,
    "max_open_children": 32,
    "reflection": {
      "after_accepted": false,
      "every": "off"
    },
    "remote_repo": false,
    "review": {
      "check": null,
      "merges": null
    },
    "sandbox": {
      "build_room": null,
      "env": {},
      "show": []
    },
    "spec_dir": "specs",
    "specs": true
  },
  "source": {
    "kind": "new",
    "name": "Project"
  }
}
```

```json result
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

### `projects.rename`

Renames a project. Its intent and code directory stay.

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

### `chat.edit`

Renames, removes or forks a project conversation. A fork returns a new target and sends no input. Removal keeps project tasks and the log.

Params type `EditConversation`, result type `EditedConversation`.

Errors: not_found, wrong_state, rejected

```json params
{
  "edit": {
    "rename": "Delivery"
  },
  "project": "prj_01M74XBRM00000000000000001",
  "target": "primary"
}
```

```json result
{
  "target": "primary"
}
```

### `projects.archive`

Archives or unarchives a project in the sidebar.

Params type `ArchiveProject`, result type `Done`.

Errors: not_found

```json params
{
  "archived": true,
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `projects.delete`

Permanently deletes a project and its local x100 data (event log, files, skills, worktrees, and project-scoped credentials). Remote Homebox infrastructure and the remote GitHub repository are preserved unless explicitly requested.

Params type `DeleteProject`, result type `Done`.

Errors: not_found, wrong_state, rejected, unavailable

```json params
{
  "delete_remote_infra": false,
  "delete_remote_repo": false,
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `projects.set`

Changes a project setting: Ask me about, the total budget, the effort range every connection runs within, whether a harness and model are allowed, whether merges wait for the builder's review, the check command that must pass before a merge, the command run after x100 merges into main (`rejected` if either fails its checks), whether the project keeps specs, or the folder its spec files are in (`rejected` if it is not a folder of the repository named from its root). Turning specs off leaves the files as they are. Turning one off hands the work of connections using it on. The Homebox link is changed with `projects.link_homebox` and `.unlink_homebox`, and the repository is x100's to record: each is `rejected` here.

Params type `ChangeProjectSetting`, result type `Done`.

Errors: not_found, rejected

```json params
{
  "change": {
    "effort": {
      "max": "high",
      "min": "low"
    }
  },
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `environments.set_http`

Sets an environment's HTTP capability by vault reference, or removes it with `null`.

Params type `SetEnvironmentHttp`, result type `Done`.

Errors: not_found, wrong_state, rejected

```json params
{
  "capability": null,
  "environment": "env_00000000000000000000000001",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `environments.grant_machine`

Lets a project's agents run commands on a machine, as the account its SSH login uses. Agents call the environment by `name`. Commands start in `workdir`, absolute or from the account's home, which is the default. It is where they start and does not contain them. `purpose` sets how their risk is rated: production always asks.

Params type `GrantMachine`, result type `MachineGranted`.

Errors: not_found, wrong_state, rejected

```json params
{
  "machine": "mch_01M74XBRM0000000000000000D",
  "name": "mac",
  "project": "prj_01M74XBRM00000000000000001",
  "purpose": "development",
  "workdir": "work"
}
```

```json result
{
  "environment": "env_00000000000000000000000009"
}
```

### `environments.withdraw_machine`

Takes a machine environment away from a project.

Params type `WithdrawMachine`, result type `Done`.

Errors: not_found

```json params
{
  "environment": "env_00000000000000000000000009",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `environments.reconcile_http`

Records that the builder checked the upstream outcome of an unknown write.

Params type `ReconcileEnvironmentHttp`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "operation": "act_00000000000000000000000001",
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

### `projects.start_preview`

Starts or restarts the project's preview server on its main branch using its recorded preview command and port, and returns the loopback URL where the builder reaches it. `wrong_state` when the project has no code directory or no recorded preview command.

Params type `StartPreview`, result type `PreviewStarted`.

Errors: not_found, wrong_state, unavailable

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "url": "http://127.0.0.1:41234"
}
```

### `projects.stop_preview`

Stops the project's daemon-managed preview server, if one is running.

Params type `StopPreview`, result type `Done`.

Errors: not_found

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `projects.run_after_merge`

The builder runs the project's after-merge command now, on main as it is, and the answer names the commit it runs for. Its start and end are in the log as a merge's run's are. `wrong_state` when the project has no after-merge command or a run is under way.

Params type `RunAfterMerge`, result type `AfterMergeRunning`.

Errors: not_found, wrong_state

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "commit": "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
}
```

### `projects.reflect`

Reflect now: delegates a reflection task to the project lead over the signals since the last one. It runs beside the project lead's other work. `wrong_state` before the project is set up, and while another reflection is still open.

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

The builder pauses a project: no turn starts and no connection is started until it is resumed, and the jobs that would start one wait. A turn already running is left to end. Refused if it is paused already.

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

The builder stops a task with its whole branch of the tree, or an agent with every task it holds. Every connection working under it ends at once, its work stays on its branch and in its worktree, and the task's delegator is told. Answered once those connections have ended.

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

The builder stops everything: every project is paused and every connection ends at once. Resuming a project starts its work again. Answered once every connection has ended.

Params type `StopEverything`, result type `Done`.

Errors: none

```json params
{}
```

```json result
{}
```

### `chat.send`

Sends a message to the project lead, with files already uploaded attached. A message opens no task. The project lead answers it in the chat, adds it to work under way, or opens new work in the task tree. Each path the body names with `@` (`@/a/path`, `@~/a/path`, or quoted, `@"/a path"`) is granted read-write to every sandbox of the project as the message arrives, before the project lead's turn on it, and the answer and a notice in the chat say where each leads. One that does not exist, that is, holds or leads to a credential location, x100's own data or the project's own folder, or that is written without quotes and could be read as a longer path that exists too, is `rejected` naming why, and the message is not sent. `pick`, the model and effort the builder picked for the project lead, becomes the project's pick (`project.chat_pick`) from this message on, the project lead's only pin; an empty pick is Auto, and no `pick` leaves it as it is. With `fix_subagents` and a model, every other agent of the project runs on that model too, each at its own effort; left out, it is off. A model no allowed harness offers is `rejected`. A question of the project lead's takes one answer: with `in_reply_to` naming one already answered, it is `wrong_state` and the message is not sent. `target` is `"primary"`, `"new"` or `{"thread":"msg_..."}` with the opening message id. Omit it to follow the message being answered or use the first conversation. A different target from the reply is rejected. The first send starts the primary conversation.

Params type `SendChat`, result type `ChatSent`.

Errors: not_found, wrong_state, rejected

```json params
{
  "attachments": [],
  "body": "Use the green from the sketch.",
  "in_reply_to": "msg_01M74XBRM00000000000000006",
  "project": "prj_01M74XBRM00000000000000001",
  "target": "primary"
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

The builder takes back a path given to the project's agents, named as the grant names it. Answered once every connection of the project that might see it has ended, a turn under way too, and every sandbox that showed it is gone; each agent goes on in a new one. A path not granted is `not_found`.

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

### `comments.post`

Comments on a task at any level, or on evidence, which shares its task's thread. The agent that owns the task is woken to act on the comment and answer in the same thread. With `at`, the comment is on a line of the task's merge as `merges.diff` showed it, a line it leaves or, with `removed`, one it removes, and goes to the agent the branches' history says wrote the line or removed it. A target that is not in the project is `not_found`; an empty comment, a reply to a comment not in that thread, or a line not in the merge made ready now, `rejected`.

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

### `tasks.update`

Applies issue patches in order and returns the outcome of each patch.

Params type `UpdateTasks`, result type `Vec<TaskEditResult>`.

Errors: not_found, wrong_state, rejected

```json params
{
  "items": [
    {
      "ask": "Save edits.",
      "task": "tsk_01M74XBRM00000000000000005"
    }
  ],
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
[
  {
    "number": 1,
    "revision": 10,
    "task": "tsk_01M74XBRM00000000000000005"
  }
]
```

### `specs.list`

The project's spec files: each Markdown file under the spec folder at main's head, with its headings, their anchors and the tasks that link each, and the links whose heading main no longer has. Read through git, not a worktree, so a branch's edit is not listed until it lands. With specs off in the project's settings it is `wrong_state`.

Params type `ListSpecs`, result type `x100_core::spec::SpecList`.

Errors: not_found, wrong_state, rejected

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "commit": "9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c",
  "dir": "specs",
  "files": [
    {
      "headings": [
        {
          "anchor": "product",
          "level": 1,
          "tasks": [],
          "text": "Product"
        },
        {
          "anchor": "prd-12-save-edits",
          "level": 2,
          "tasks": [
            "tsk_01M74XBRM00000000000000005"
          ],
          "text": "PRD-12: Save edits"
        }
      ],
      "path": "specs/product.md"
    }
  ],
  "missing": [
    {
      "link": "specs/product.md#undo",
      "task": "tsk_01M74XBRM00000000000000005"
    }
  ]
}
```

### `specs.read`

One spec file's text at main's head and the commit it was read at. A path outside the spec folder, or one main does not have, is `not_found`; with specs off, `wrong_state`.

Params type `ReadSpec`, result type `x100_core::spec::SpecText`.

Errors: not_found, wrong_state, rejected

```json params
{
  "path": "specs/product.md",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "commit": "9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c",
  "path": "specs/product.md",
  "text": "# Product\n\n## PRD-12: Save edits\nEach edit is kept.\n"
}
```

### `tasks.create`

Creates raised tasks in order. The request id identifies a creation across retries.

Params type `CreateTasks`, result type `Vec<TaskEditResult>`.

Errors: not_found, wrong_state, rejected

```json params
{
  "items": [
    {
      "request_id": "edit-001",
      "title": "Save edits"
    }
  ],
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
[
  {
    "number": 1,
    "revision": 8,
    "task": "tsk_01M74XBRM00000000000000005"
  }
]
```

### `tasks.set_size`

The builder sets or changes a task's size, 1 to 5, and says why: the change is an event by the builder and shows in the task's timeline. A size outside 1 to 5 is `invalid_params`; an empty reason, or the size the task already has, is `rejected`; a task that is Done or Discarded is `wrong_state`. The agents change a size with their `task` tool's `size`, and only a task's delegator may.

Params type `ChangeTaskSize`, result type `Done`.

Errors: not_found, wrong_state, rejected

```json params
{
  "project": "prj_01M74XBRM00000000000000001",
  "size": 4,
  "task": "tsk_01M74XBRM00000000000000005",
  "why": "The check is slow and two areas are touched."
}
```

```json result
{}
```

### `tasks.review`

The builder approves or cancels a report that waits on its review: the project lead's report on the builder's own task, which stays In review when it reports the work failed, or a report whose Review run said it cannot see the work (`cannot_see`), which the builder then reviews itself. Approving lands what the task holds, if anything, and the task is Done once it has landed; cancelling closes it Cancelled with the reason, and for a task an agent delegated tells that agent at once. A task whose report waits on anyone else's review, or that is not In review with review requested, is `wrong_state`; a cancel with no reason is `rejected`.

Params type `ReviewReport`, result type `Done`.

Errors: not_found, wrong_state, rejected

```json params
{
  "project": "prj_01M74XBRM00000000000000001",
  "task": "tsk_01M74XBRM00000000000000005",
  "verdict": {
    "cancel": {
      "reason": "Superseded by the new brief."
    }
  }
}
```

```json result
{}
```

### `tasks.look_again`

The builder answers a Review run that said it cannot see the work it reviews: the same Review run gets a new input saying the builder fixed what it could not see, with the builder's `note` if any, and goes on to its verdict. The other answer is `tasks.review`, where the builder decides the task itself. A task with no Review run waiting on the builder is `wrong_state`.

Params type `LookAgain`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "note": "The dev server is up again on port 5173.",
  "project": "prj_01M74XBRM00000000000000001",
  "task": "tsk_01M74XBRM00000000000000005"
}
```

```json result
{}
```

### `tasks.series`

How many of the project's tasks stood in each status at the end of each bucket of a range back from now (`24h`, `7d`, `30d` or `all`, from the project's first event), oldest bucket first: what the Tasks view's chart draws. Worked out by replaying the log, so nothing of it is stored; a status is the one every interface shows: Open, Pending, In progress, In review, Done or Cancelled at the bucket's end. Only the tasks `filter` passes then are counted: the Tasks view's filter, as the `task` tool's `search` reads it, so a status filter keeps the tasks in those statuses at each bucket's end. The bucket follows the range when `bucket_ms` is left out: an hour for a day, six hours for a week, a day for a month, and for all of it the smallest of a minute, five, fifteen, an hour, six hours, a day, a week or thirty days that keeps it to sixty buckets. More than 400 buckets is `rejected`.

Params type `ReadTaskSeries`, result type `x100_core::task_history::Series`.

Errors: not_found, rejected

```json params
{
  "bucket_ms": 43200000,
  "filter": {
    "assignee": [
      "Tech"
    ],
    "level": [
      "story"
    ]
  },
  "project": "prj_01M74XBRM00000000000000001",
  "range": "24h"
}
```

```json result
{
  "bucket_ms": 43200000,
  "buckets": [
    {
      "counts": [
        {
          "status": "open",
          "tasks": 3
        }
      ],
      "end": 1764504000000,
      "start": 1764460800000
    },
    {
      "counts": [
        {
          "status": "open",
          "tasks": 1
        },
        {
          "status": "in_progress",
          "tasks": 1
        },
        {
          "status": "done",
          "tasks": 1
        }
      ],
      "end": 1764547200000,
      "start": 1764504000000
    }
  ],
  "range": "24h"
}
```

### `tasks.times`

When each of the project's tasks was opened, first started, last reported and finished, in opening order, worked out by replaying the log: what the Tasks view's timeline lays out, and the daemon's time as it answered. A time the task has not reached is null, and `finished` is null again once a finished task is reopened.

Params type `ReadTaskTimes`, result type `TaskTimesList`.

Errors: not_found

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "now": 1764547200000,
  "tasks": [
    {
      "finished": null,
      "opened": 1764460800000,
      "reported": 1764468000000,
      "started": 1764461400000,
      "task": "tsk_01M74XBRM00000000000000005"
    }
  ]
}
```

### `tasks.throughput`

The project's tasks over time, read from the task events in its log: for each hour or day (UTC) of the range, how many tasks were opened, done (at a task's first merge, once) and cancelled, how many reflections closed (never in done), and how many tasks were open at the bucket's end, with totals. It counts the tasks the Tasks view's filter passes at each bucket's end, as `tasks.series` does. The range is widened to whole buckets and defaults to the project's whole life in days. A range that ends before it starts, or of more than 10,000 buckets, is `invalid_params`. The CLI and the builder's MCP server show this answer.

Params type `TaskThroughput`, result type `x100_core::task_history::throughput::Throughput`.

Errors: not_found, rejected

```json params
{
  "bucket": "day",
  "filter": {
    "under": "T-004"
  },
  "from": 1796083200000,
  "project": "prj_01M74XBRM00000000000000001",
  "to": 1796256000000
}
```

```json result
{
  "bucket": "day",
  "from": 1796083200000,
  "rows": [
    {
      "cancelled": 1,
      "done": 1,
      "open_at_end": 1,
      "opened": 4,
      "reflections_closed": 1,
      "start": 1796083200000
    },
    {
      "cancelled": 2,
      "done": 2,
      "open_at_end": 0,
      "opened": 2,
      "reflections_closed": 0,
      "start": 1796169600000
    }
  ],
  "to": 1796256000000,
  "totals": {
    "cancelled": 3,
    "done": 3,
    "open_at_end": 0,
    "open_at_start": 0,
    "opened": 6,
    "reflections_closed": 1
  }
}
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

### `files.upload_image_part`

A phone sends an image in parts, since one message to the gateway holds at most 64 KiB. Each part names the image's whole `size` and the `offset` its bytes (base64 in `data`) start at. The parts come in order on one connection, which holds one image at a time, and a part at offset 0 starts again. The last part records the file and returns it, to attach to a message; the others return null. `too_large` over the 5 MiB an agent can read, `wrong_state` for a part that does not follow the one before it, and `rejected` for bytes that are not a PNG, JPEG, GIF or WebP image. Only on the gateway.

Params type `UploadImagePart`, result type `ImagePartTaken`.

Errors: not_found, too_large, wrong_state, rejected, invalid_params

```json params
{
  "data": "dGhlIGxhc3QgYnl0ZXM=",
  "name": "sketch.png",
  "offset": 45000,
  "project": "prj_01M74XBRM00000000000000001",
  "size": 48213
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

### `files.read_path`

Reads a file of the project's repository by path: at main's head (`from` is `main`), or in an agent's worktree as it is now (`worktree` with the agent), the one of its latest run when that run has one. An exact run origin (`run` with agent and run ids) selects that run's worktree or the shared agent worktree for a run without its own branch. An initial read of a file missing from that worktree looks at main's head. Further pages use the source named in the answer. The path is relative to the repository or the worktree; `..`, a link that leaves it, and a path that is or sits in a credential location (`.env` files, private keys, `.git`, and the credential paths the sandbox hides) are `rejected`, the last saying "x100 does not show credential files". The answer has the size, a kind and media type sniffed from the bytes and the name, and the bytes from `offset` up to the kind's cap: 2 MB a page for text, Markdown, CSV, TSV and HTML, cut at a line's end, 25 MB for an image, 50 MB for a PDF, none for any other kind; `cut` says more follows. Uploaded files are read by id with `files.read`.

Params type `ReadPath`, result type `PathContent`.

Errors: not_found, rejected

```json params
{
  "from": {
    "agent": "agt_01M74XBRM00000000000000002",
    "at": "run",
    "run": "run_01M74XBRM00000000000000004"
  },
  "offset": 0,
  "path": "src/main.rs",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "absolute": "/home/ada/fernleaf/.x100/worktrees/0000000002-0000000004/src/main.rs",
  "cut": false,
  "data": "Zm4gbWFpbigpIHt9Cg==",
  "kind": "text",
  "media_type": "text/plain",
  "offset": 0,
  "path": "src/main.rs",
  "read_from": {
    "agent": "agt_01M74XBRM00000000000000002",
    "at": "run",
    "run": "run_01M74XBRM00000000000000004"
  },
  "size": 13
}
```

### `files.find`

Which of some paths named in text are files of the project, in one call: each a path relative to the repository or absolute inside the project's folder or one of its worktrees. A relative path is looked for in `from`'s worktree first, at main's head next, and then in the project lead's worktree. Each answer is the path relative to where it was found, or null. An exact run origin confines the search to its worktree and main. An absolute path in that run's swept worktree can still resolve to its repository-relative path at main's head. With `readable: true`, used for automatic previews, only the requested worktree and main are searched. Each match is checked for project boundaries and credential locations, and a safe symlink resolves to its target. No file contents are returned.

Params type `FindPaths`, result type `FoundPaths`.

Errors: not_found

```json params
{
  "from": {
    "at": "main"
  },
  "paths": [
    "src/main.rs",
    "src/gone.rs"
  ],
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "found": [
    {
      "from": {
        "at": "main"
      },
      "path": "src/main.rs"
    },
    null
  ]
}
```

### `files.list`

Lists one folder of the project's repository: at main's head, or in an agent's or an exact run's worktree as it is now. `path` is relative, and empty for the top folder. The answer names the source it was read from, so a file picked from it is read there with `files.read_path`. Folders come first, then files, links and submodules, each by name, and `cut` says the folder holds more than the 2,000 entries listed. Git's own folder, and x100's in the top folder, are left out. Credential files and folders are left out too, and `withheld` counts them. A missing folder is `not_found`, and nothing else is read in its place. `..`, a link that leaves the source and a credential folder are `rejected`.

Params type `ListFolder`, result type `Folder`.

Errors: not_found, rejected

```json params
{
  "from": {
    "at": "main"
  },
  "path": "brand",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "cut": false,
  "entries": [
    {
      "kind": "folder",
      "name": "marks"
    },
    {
      "kind": "file",
      "name": "studies.md"
    }
  ],
  "path": "brand",
  "read_from": {
    "at": "main",
    "commit": "b345a9ed0c8f4be2a1d7c65930e84f1b2a6d9c07"
  },
  "withheld": 1
}
```

### `git.history`

The commits main's head reaches, newest first, 50 at a time from `skip`. Without `head` the first page is read at main's head now, and the answer names it. Later pages send that `head` back, so they continue the same list when main moves. `head` is a full commit id main reaches. A branch, a tag, a short id or an expression is `rejected`, and a commit main does not reach is `not_found`. A subject is cut at 300 characters. Nothing in the repository changes.

Params type `ReadHistory`, result type `History`.

Errors: not_found, rejected

```json params
{
  "head": null,
  "project": "prj_01M74XBRM00000000000000001",
  "skip": 0
}
```

```json result
{
  "commits": [
    {
      "at": 1794387630000,
      "author": "Ada Countess",
      "commit": "b345a9ed0c8f4be2a1d7c65930e84f1b2a6d9c07",
      "parents": [
        "5a6f2203c1d94e7fb08a36c2e517d4980fb2c6ae"
      ],
      "subject": "Add the brand studies"
    }
  ],
  "head": "b345a9ed0c8f4be2a1d7c65930e84f1b2a6d9c07",
  "more": true,
  "skip": 0
}
```

### `git.commit`

One commit a branch or checkpoint of the project reaches, an agent's or its skills' repository included, with its message and a page of what it changed: against its first parent, or against nothing for a first commit, whose `base` is null. `commit` is a full commit id. A branch, a tag, a short id or an expression is `rejected`, and a commit no ref reaches is `not_found`. `changed` and `files` hold the files on this page and `total` counts every page. Pages, binary, generated and oversized files are as in `merges.diff`. A file that is or was at a credential path is named with the body `credentials`, and its lines are never read. A message is cut at 16,384 characters.

Params type `ReadCommit`, result type `CommitDiff`.

Errors: not_found, rejected

```json params
{
  "commit": "b345a9ed0c8f4be2a1d7c65930e84f1b2a6d9c07",
  "page": 0,
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "base": "5a6f2203c1d94e7fb08a36c2e517d4980fb2c6ae",
  "changed": [
    {
      "added": 1,
      "old_path": null,
      "page": 0,
      "path": "brand/studies.md",
      "removed": 0,
      "status": "added"
    }
  ],
  "commit": {
    "at": 1794387630000,
    "author": "Ada Countess",
    "commit": "b345a9ed0c8f4be2a1d7c65930e84f1b2a6d9c07",
    "parents": [
      "5a6f2203c1d94e7fb08a36c2e517d4980fb2c6ae"
    ],
    "subject": "Add the brand studies"
  },
  "files": [
    {
      "body": {
        "hunks": [
          {
            "header": "",
            "lines": [
              {
                "kind": "added",
                "new": 1,
                "old": null,
                "text": "# Studies"
              }
            ],
            "new_start": 1,
            "old_start": 0
          }
        ]
      },
      "old_path": null,
      "path": "brand/studies.md",
      "status": "added"
    }
  ],
  "message": "Three directions for the mark.",
  "page": 0,
  "pages": 1,
  "total": {
    "added": 1,
    "files": 1,
    "removed": 0
  }
}
```

### `git.find_commits`

The full ids of commits that text names by 7 to 64 lowercase hex digits. Each answer is the one commit that name begins and a branch or checkpoint of the project reaches, or null.

Params type `FindCommits`, result type `FoundCommits`.

Errors: not_found

```json params
{
  "names": [
    "b345a9e",
    "0000000"
  ],
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "found": [
    "b345a9ed0c8f4be2a1d7c65930e84f1b2a6d9c07",
    null
  ]
}
```

### `files.remove`

Removes a file to save space. The removal is logged. With `unless_used`, a file that a message, a task, a comment or evidence names is `wrong_state` and stays. The stored bytes go when no other file has the same.

Params type `RemoveFile`, result type `Done`.

Errors: not_found, wrong_state

```json params
{
  "file": "fil_01M74XBRM00000000000000003",
  "project": "prj_01M74XBRM00000000000000001",
  "unless_used": true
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

### `agents.steer`

Sends a builder message through the agent's inbox. Optional `pick` sets that agent's model or effort at its next routing decision. Omit to keep it or send `{}` for Auto. A pick for the project lead (use `chat.send`), `fix_subagents` or a pick incompatible with Fix subagents, the allowed providers, task or effort range is `rejected` with the message.

Params type `SteerAgent`, result type `Done`.

Errors: not_found, rejected

```json params
{
  "agent": "agt_01M74XBRM00000000000000002",
  "body": "Check the new copy.",
  "pick": {
    "effort": "high",
    "model": "claude-opus-5-5"
  },
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `agents.inbox`

What has been delivered to an agent and not yet handled. Among the items, `turn_failed` tells an agent that a turn of its own failed after its connection started, with the connection's failure in the daemon's own words and the items that turn held, which wait again; and `could_not_start` tells a delegator that a connection for the agent it gave a task could not start, with the failure; and `stuck` is the watchdog's word to an agent about work under it stuck past the daemon's thresholds, each piece with since when, most urgent first.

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

The agent's wait on its inbox, if it has one, with its deadline.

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
      "id": "wai_01M74XBRM0000000000000000B"
    }
  ]
}
```

### `agents.interrupt_turn`

Stops an agent's running turn now, keeping its connection. What the turn was given waits for its next turn. `wrong_state` when no turn of the agent's is running.

Params type `InterruptTurn`, result type `Done`.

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

### `skills.list`

Skills with their text, origin, revision and shadowing: resolved for a project, or one scope's.

Params type `ListSkills`, result type `Skills`.

Errors: not_found, rejected

```json params
{
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "skills": [
    {
      "body": "---\nname: deploy\ndescription: How to deploy.\nversion: 3\n---\n",
      "description": "How to deploy.",
      "name": "deploy",
      "origin": "project",
      "revision": "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
      "shadowed": false,
      "shadows": "library",
      "version": 3
    }
  ]
}
```

### `skills.read`

One skill by name, resolved for a project or read from one scope.

Params type `ReadSkill`, result type `SkillInfo`.

Errors: not_found, rejected

```json params
{
  "name": "deploy",
  "project": "prj_01M74XBRM00000000000000001"
}
```

```json result
{
  "body": "---\nname: deploy\ndescription: How to deploy.\nversion: 3\n---\n",
  "description": "How to deploy.",
  "name": "deploy",
  "origin": "project",
  "revision": "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
  "shadowed": false,
  "shadows": "library",
  "version": 3
}
```

### `skills.write`

Writes a skill, new or changed, to the library or a project override as the builder, guarded by base_revision.

Params type `WriteSkill`, result type `SkillWritten`.

Errors: not_found, rejected, wrong_state

```json params
{
  "base_revision": "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
  "name": "deploy",
  "project": "prj_01M74XBRM00000000000000001",
  "scope": "project",
  "text": "---\nname: deploy\ndescription: How to deploy.\n---\n"
}
```

```json result
{
  "commit": "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
  "version": 4
}
```

### `gateway.status`

The gateway that paired phones connect to: its settings, whether it listens, why not if it does not, its certificate's fingerprint and how many paired phones are connected.

Params type `GetGateway`, result type `GatewayState`.

Errors: none

```json params
{}
```

```json result
{
  "address": "192.168.1.20",
  "connected": 0,
  "enabled": true,
  "fingerprint": "9F:86:D0:81:88:4C:7D:65:9A:2F:EA:A0:C5:5A:D0:15:A3:BF:4F:1B:2B:0B:82:2C:D1:5D:6C:15:B0:F0:0A:08",
  "listening": true,
  "port": 8443
}
```

### `gateway.set`

Turns the gateway on or off and sets where it listens. A field left out keeps its value, and an empty `advertise` clears it. Turning it on needs an IPv4 address that is not `0.0.0.0`, and `rejected` says so. Turning it off closes every phone connection.

Params type `SetGateway`, result type `GatewayState`.

Errors: rejected

```json params
{
  "address": "192.168.1.20",
  "enabled": true,
  "port": 8443
}
```

```json result
{
  "address": "192.168.1.20",
  "connected": 0,
  "enabled": true,
  "fingerprint": "9F:86:D0:81:88:4C:7D:65:9A:2F:EA:A0:C5:5A:D0:15:A3:BF:4F:1B:2B:0B:82:2C:D1:5D:6C:15:B0:F0:0A:08",
  "listening": true,
  "port": 8443
}
```

### `gateway.pair`

Makes a one-time pairing secret, which lasts two minutes and replaces any made before, and the `x100://pair` address a phone scans. `wrong_state` while the gateway is not listening.

Params type `PairGateway`, result type `PairingOffer`.

Errors: wrong_state

```json params
{}
```

```json result
{
  "expires_at": 1794387720000,
  "fingerprint": "9F:86:D0:81:88:4C:7D:65:9A:2F:EA:A0:C5:5A:D0:15:A3:BF:4F:1B:2B:0B:82:2C:D1:5D:6C:15:B0:F0:0A:08",
  "gateway": "wss://192.168.1.20:8443",
  "name": "laptop",
  "secret": "q83vEjRWeJCrze8SNFZ4kKvN7xI0VniQq83vEjRWeJA=",
  "uri": "x100://pair?gateway=wss%3A%2F%2F192.168.1.20%3A8443"
}
```

### `pair.redeem`

A phone pairs its key with the one-time secret. It is the first request of its connection to the gateway, and is `invalid_request` anywhere else. A secret that is wrong, used or expired is `not_found`.

Params type `RedeemPairing`, result type `Done`.

Errors: not_found, invalid_request

```json params
{
  "key": "BAECAw==",
  "name": "Pixel 9",
  "secret": "q83vEjRWeJCrze8SNFZ4kKvN7xI0VniQq83vEjRWeJA="
}
```

```json result
{}
```

### `auth.challenge`

A phone asks for the challenge it signs to sign in. The answer is the same whether or not the key is paired. Only on the gateway.

Params type `ChallengeRequest`, result type `ChallengeIssued`.

Errors: invalid_request

```json params
{
  "key": "BAECAw=="
}
```

```json result
{
  "challenge": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc="
}
```

### `auth.prove`

A phone signs in with its signature of the challenge. A key that is not paired, a signature that does not verify and a challenge used already are all `not_found`. Only on the gateway.

Params type `ProveChallenge`, result type `Done`.

Errors: not_found, invalid_request

```json params
{
  "key": "BAECAw==",
  "signature": "MAYCAQECAQE="
}
```

```json result
{}
```

### `devices.list`

The paired phones.

Params type `ListDevices`, result type `DeviceList`.

Errors: none

```json params
{}
```

```json result
{
  "devices": [
    {
      "connected": true,
      "device": "dev_01M74XBRM00000000000000001",
      "name": "Pixel 9",
      "paired_at": 1794387601000
    }
  ]
}
```

### `devices.revoke`

Unpairs a phone and closes its connections, here and on every linked computer. `still_accepted_on` names the linked computers that have not confirmed it within a few seconds. Such a computer may let the phone in until it next reaches this one.

Params type `RevokeDevice`, result type `RevokedDevice`.

Errors: not_found

```json params
{
  "device": "dev_01M74XBRM00000000000000001"
}
```

```json result
{
  "still_accepted_on": [
    "mac"
  ]
}
```

### `computers.list`

This computer's name and the computers linked to it, with the gateway address and certificate fingerprint of each. A paired phone may read it: its key is known on every linked computer, so it can connect to each of them directly.

Params type `ListComputers`, result type `ComputerList`.

Errors: none

```json params
{}
```

```json result
{
  "computers": [
    {
      "computer": "cmp_01M74XBRM00000000000000001",
      "fingerprint": "9F:86:D0:81:88:4C:7D:65:9A:2F:EA:A0:C5:5A:D0:15:A3:BF:4F:1B:2B:0B:82:2C:D1:5D:6C:15:B0:F0:0A:08",
      "gateway": "wss://192.168.1.21:8443",
      "linked_at": 1794387601000,
      "name": "mac",
      "reachable": true
    }
  ],
  "name": "laptop"
}
```

### `computers.invite`

Makes a code that links one other computer, once, for 2 minutes. `wrong_state` while the gateway is not listening.

Params type `InviteComputer`, result type `PairingOffer`.

Errors: wrong_state

```json params
{}
```

```json result
{
  "expires_at": 1794387720000,
  "fingerprint": "9F:86:D0:81:88:4C:7D:65:9A:2F:EA:A0:C5:5A:D0:15:A3:BF:4F:1B:2B:0B:82:2C:D1:5D:6C:15:B0:F0:0A:08",
  "gateway": "wss://192.168.1.20:8443",
  "name": "laptop",
  "secret": "q83vEjRWeJCrze8SNFZ4kKvN7xI0VniQq83vEjRWeJA=",
  "uri": "x100://link?gateway=wss%3A%2F%2F192.168.1.20%3A8443"
}
```

### `computers.link`

Links this computer to the one that made the code. Both must have their gateway on and reach each other. `rejected` says which side could not be reached.

Params type `LinkComputer`, result type `ComputerInfo`.

Errors: wrong_state, invalid_request, rejected

```json params
{
  "code": "x100://link?gateway=wss%3A%2F%2F192.168.1.21%3A8443"
}
```

```json result
{
  "computer": "cmp_01M74XBRM00000000000000001",
  "fingerprint": "9F:86:D0:81:88:4C:7D:65:9A:2F:EA:A0:C5:5A:D0:15:A3:BF:4F:1B:2B:0B:82:2C:D1:5D:6C:15:B0:F0:0A:08",
  "gateway": "wss://192.168.1.21:8443",
  "linked_at": 1794387601000,
  "name": "mac",
  "reachable": true
}
```

### `computers.unlink`

Ends a link on both computers. The other one hears of it when it is next reached. Phones that came from it are unpaired here.

Params type `UnlinkComputer`, result type `Done`.

Errors: not_found

```json params
{
  "computer": "cmp_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `computers.join`

Another computer redeems a link code. It gives its own address, which this computer calls back before it agrees. Only on the gateway, before signing in. A secret that is wrong, used or expired is `not_found`.

Params type `JoinComputer`, result type `ComputerJoined`.

Errors: not_found, invalid_request, rejected

```json params
{
  "fingerprint": "9F:86:D0:81:88:4C:7D:65:9A:2F:EA:A0:C5:5A:D0:15:A3:BF:4F:1B:2B:0B:82:2C:D1:5D:6C:15:B0:F0:0A:08",
  "gateway": "wss://192.168.1.20:8443",
  "key": "BAECAw==",
  "name": "laptop",
  "secret": "q83vEjRWeJCrze8SNFZ4kKvN7xI0VniQq83vEjRWeJA="
}
```

```json result
{
  "key": "BAECAw==",
  "name": "mac"
}
```

### `computers.read`

What a linked computer may know: this one's name, its paired and revoked phones, and the agents of its projects that can be written to. A phone is revoked by its key, whatever id it has here, unless it was paired later than `at`. The caller may name phones it has just revoked: they are unpaired here first, and `refuses` confirms each. Only for a linked computer.

Params type `ReadComputer`, result type `ComputerView`.

Errors: rejected

```json params
{
  "gateway": "wss://192.168.1.20:8443",
  "revoked": [
    {
      "at": 1794387601000,
      "device": "dev_01M74XBRM00000000000000003",
      "key": "BAECAw=="
    }
  ]
}
```

```json result
{
  "name": "mac",
  "phones": [
    {
      "device": "dev_01M74XBRM00000000000000001",
      "key": "BAECAw==",
      "name": "Pixel 9"
    }
  ],
  "projects": [
    {
      "agents": [
        {
          "agent": "agt_01M74XBRM00000000000000001",
          "lead": true,
          "name": "Lead",
          "on": "Opening hours",
          "working": false
        }
      ],
      "name": "Fernleaf",
      "paused": false,
      "project": "prj_01M74XBRM00000000000000001"
    }
  ],
  "refuses": [
    "dev_01M74XBRM00000000000000003"
  ],
  "revoked": [
    "dev_01M74XBRM00000000000000002"
  ],
  "revoked_phones": [
    {
      "at": 1794387601000,
      "device": "dev_01M74XBRM00000000000000002",
      "key": "BAECAw=="
    }
  ]
}
```

### `computers.deliver`

Gives a message from an agent of the linked computer to an agent here. The same message sent again is taken once. `rejected` when the agent is not here or has finished. Only for a linked computer.

Params type `OutsideMessage`, result type `Done`.

Errors: rejected

```json params
{
  "body": "Which port does the API listen on?",
  "from": "agt_01M74XBRM00000000000000002",
  "id": "msg_01M74XBRM00000000000000001",
  "sender": {
    "agent_name": "Lead",
    "project": "prj_01M74XBRM00000000000000001",
    "project_name": "Harbour"
  },
  "to": "agt_01M74XBRM00000000000000001"
}
```

```json result
{}
```

### `computers.leave`

Ends the link from the other side. Only for a linked computer.

Params type `LeaveComputer`, result type `Done`.

Errors: rejected

```json params
{}
```

```json result
{}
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
      "file_added": {
        "added_by": "builder",
        "attached_to": "msg_01M74XBTJG0000000000000002",
        "evidence": null,
        "hash": "sha256:sketch",
        "id": "fil_01M74XBTJG0000000000000003",
        "media_type": "image/png",
        "name": "sketch.png",
        "size": 48213
      }
    },
    "seq": 3
  },
  "log": "project",
  "project": "prj_01M74XBRM00000000000000001",
  "subscription": 1
}
```

### `threads.rows`

Rows of a followed thread, on a thread subscription.

```json notice
{
  "cursor": 43,
  "rows": [
    {
      "after": 912,
      "agent_id": "agt_01M74XBRM00000000000000002",
      "at": 1794387632000,
      "author": "agt_01M74XBRM00000000000000002",
      "body": {
        "action": "act_01M74XBRM00000000000000006",
        "brief": {
          "kind": "command",
          "text": "cargo test"
        },
        "steps": [
          {
            "at": 1794387632000,
            "step": {
              "type": "held"
            }
          }
        ],
        "type": "action"
      },
      "item_id": "action:57",
      "lease": "run_01M74XBRM00000000000000004/1",
      "position": 43,
      "run_id": "run_01M74XBRM00000000000000004",
      "streaming": false,
      "thread": "agt_01M74XBRM00000000000000002/run_01M74XBRM00000000000000004",
      "thread_kind": "run",
      "visibility": "run_private"
    }
  ],
  "subscription": 4
}
```

### `terminal.chunk`

One chunk of a connection's terminal, on a terminal subscription.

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

## Worked example

The client says hello with its protocol version and build. The daemon is the same build, so it welcomes it with its own.

```json client
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"build":"3f9a1c2e5d4b","client":"x100-app","protocol":3,"replace_if_idle":false}}
```

```json daemon
{"jsonrpc":"2.0","id":1,"result":{"build":"3f9a1c2e5d4b","pid":4242,"protocol":3,"replacing":false}}
```

The client subscribes with no cursor. The result carries the snapshot: the daemon's state and each project's, here a project at its first event.

```json client
{"jsonrpc":"2.0","id":2,"method":"events.subscribe","params":{"resume":null}}
```

```json daemon
{"jsonrpc":"2.0","id":2,"result":{"snapshot":{"daemon":{"allowances":[],"blocked":{},"cool_offs":[],"credentials":{},"harnesses":{},"jobs":{},"machines":{},"projects":{},"seq":1,"settings":{"accounts":[],"build_cleanup_margin":21474836480,"build_memory_floor":8589934592,"build_output_cap":32212254720,"build_slots":2,"build_slots_dir":null,"compact_at_context":40,"cool_off":{"nanos":0,"secs":600},"decision_threshold":70,"default_wait_deadline":{"nanos":0,"secs":86400},"desktop_notifications":true,"disk_floor":26843545600,"github":null,"gitlab":false,"homebox":null,"last_turn_limit":{"nanos":0,"secs":180},"lead_and_delegators_below":97,"limit_fallback":{"nanos":0,"secs":3600},"memory_floor":2147483648,"minimum_repeat":{"nanos":0,"secs":300},"new_work_below":90,"projects_root":null,"retire_after_age":{"nanos":0,"secs":14400},"retire_after_tasks":10,"retire_at_context":50,"run_without_sandbox":false,"sandbox_programs":[],"stall_timeout":{"nanos":0,"secs":300},"start_pack_share":50,"stuck_connection_after":{"nanos":0,"secs":3600},"stuck_renudge_after":{"nanos":0,"secs":14400},"stuck_review_after":{"nanos":0,"secs":3600},"terminal_connections_per_login":4,"turns_without_progress":3,"upgrade_wait":{"nanos":0,"secs":1200}}},"projects":{"prj_01M74XBRM00000000000000001":{"access":{"denied":{},"grants":{}},"actions":{},"agents":{"agt_01M74XBRM00000000000000001":{"id":"agt_01M74XBRM00000000000000001","inbox":{"items":{}},"items":{},"joined":1794387601000,"leases":[],"name":"Lead","open_tasks":[],"processes":{},"skills":[],"spent":{"cost":0,"usage":{"cache_read":0,"cache_write_long":0,"cache_write_short":0,"input":0,"output":0}},"state":"planned","waits":{}}},"chat":[],"environments":{"env_00000000000000000000000001":{"id":"env_00000000000000000000000001","kind":{"local":{}},"name":"Local","purpose":"compute","status":"active"}},"failures_in_row":{},"files":{},"jobs":{},"lead_turn":{"answered":{},"news":[],"private":[],"switches":[],"waits":[]},"leases":{},"messages":{},"project":{"code_dir":null,"created":1794387601000,"homebox":null,"identity":{"intent":"","name":"Fernleaf"},"lead":"agt_01M74XBRM00000000000000001","paused":null,"preview":null,"repository":null,"settings":{"allowed":["hns_00000000000000000000000002","hns_00000000000000000000000003"],"ask_me_about":"high_risk_only","budget":50000000,"code_mode":false,"effort":{"max":"max","min":"low"},"max_delegation_depth":4,"max_open_children":32,"reflection":{"after_accepted":false,"every":"off"},"remote_repo":false,"review":{"check":null,"merges":null},"sandbox":{"build_room":null,"env":{},"show":[]},"spec_dir":"specs","specs":true}},"reflections":[],"reminded":[],"room_wait_overdue":{},"room_wait_since":{},"runs":{},"seq":1,"signals":[],"skills":[],"spent":0,"stops":[],"tasks":{},"usage":{"cache_read":0,"cache_write_long":0,"cache_write_short":0,"input":0,"output":0}}}},"subscription":1}}
```

Every event after the snapshot follows as a notification, in order, once. The next two events of the project's log are 2 and 3.

```json daemon
{"jsonrpc":"2.0","method":"events.event","params":{"envelope":{"at":1794387602000,"by":"builder","event":{"code_dir_set":{"dir":"/home/builder/x100/fernleaf"}},"seq":2},"log":"project","project":"prj_01M74XBRM00000000000000001","subscription":1}}
```

```json daemon
{"jsonrpc":"2.0","method":"events.event","params":{"envelope":{"at":1794387603000,"by":"builder","event":{"file_added":{"added_by":"builder","attached_to":"msg_01M74XBTJG0000000000000002","evidence":null,"hash":"sha256:sketch","id":"fil_01M74XBTJG0000000000000003","media_type":"image/png","name":"sketch.png","size":48213}},"seq":3},"log":"project","project":"prj_01M74XBRM00000000000000001","subscription":1}}
```

The client resumes an agent thread after row 42 and asks for the current row 41. The same connection carries both subscriptions.

```json client
{"jsonrpc":"2.0","id":3,"method":"threads.subscribe","params":{"after":42,"project":"prj_01M74XBRM00000000000000001","refresh":[41],"thread":{"agent":"agt_01M74XBRM00000000000000002","run":"run_01M74XBRM00000000000000004"}}}
```

```json daemon
{"jsonrpc":"2.0","id":3,"result":{"info":{"capture":{"type":"whole"},"effort":"medium","entries":41,"harness":"hns_01M74XBRM00000000000000003","key":{"agent":"agt_01M74XBRM00000000000000002","run":"run_01M74XBRM00000000000000004"},"model":"claude-sonnet-5-5","run":"run_01M74XBRM00000000000000004","started":1794387620000,"state":"running","task":"tsk_01M74XBRM00000000000000005","terminal":true},"refreshed":[{"after":912,"agent_id":"agt_01M74XBRM00000000000000002","at":1794387630000,"author":"agt_01M74XBRM00000000000000002","body":{"text":"Reading the migration first.","type":"thinking"},"item_id":"msg_41","lease":"run_01M74XBRM00000000000000004/1","position":41,"run_id":"run_01M74XBRM00000000000000004","streaming":false,"thread":"agt_01M74XBRM00000000000000002/run_01M74XBRM00000000000000004","thread_kind":"run","visibility":"run_private"}],"subscription":4}}
```

```json daemon
{"jsonrpc":"2.0","method":"threads.rows","params":{"cursor":43,"rows":[{"after":912,"agent_id":"agt_01M74XBRM00000000000000002","at":1794387632000,"author":"agt_01M74XBRM00000000000000002","body":{"action":"act_01M74XBRM00000000000000006","brief":{"kind":"command","text":"cargo test"},"steps":[{"at":1794387632000,"step":{"type":"held"}}],"type":"action"},"item_id":"action:57","lease":"run_01M74XBRM00000000000000004/1","position":43,"run_id":"run_01M74XBRM00000000000000004","streaming":false,"thread":"agt_01M74XBRM00000000000000002/run_01M74XBRM00000000000000004","thread_kind":"run","visibility":"run_private"}],"subscription":4}}
```

The builder denies an action that was already decided. The daemon answers with a typed error.

```json client
{"jsonrpc":"2.0","id":4,"method":"actions.decide","params":{"action":"act_01M74XBRM0000000000000000A","decision":"denied","project":"prj_01M74XBRM00000000000000001"}}
```

```json daemon
{"jsonrpc":"2.0","id":4,"error":{"code":-32002,"message":"action act_01KA... is not held"}}
```

The view closes, and the client ends the thread subscription.

```json client
{"jsonrpc":"2.0","id":5,"method":"unsubscribe","params":{"subscription":4}}
```

```json daemon
{"jsonrpc":"2.0","id":5,"result":{}}
```

## Gateway

The gateway is a second transport inside the daemon, for paired phones. It is off until `gateway.set` turns it on, and it listens only on the IPv4 address given there, on port 8443 unless another is set. It speaks WebSocket over TLS, one JSON-RPC 2.0 message per text frame. A binary frame closes the connection with code 1003, an upgrade request with an `Origin` header is refused, a message to the daemon is at most 64 KiB, and a message from it is at most 8 MiB. A response over the limit is answered `too_large`, and a notification over it closes the connection.

The certificate is self-signed and kept in the data directory. A phone pins its SHA-256 fingerprint, which the pairing address carries, so the certificate does not name an address.

A phone pairs on one connection with `pair.redeem` as its first request. It signs in on another with `auth.challenge`, then `auth.prove`, then `hello`, which for a phone checks only the protocol version. The key is the DER `SubjectPublicKeyInfo` of a P-256 key, and the signature is DER ECDSA with SHA-256 over these bytes in order: the ASCII text `x100 gateway sign-in` and a line feed, the 32 bytes of the SHA-256 of the gateway's certificate, and the 32 bytes of the challenge. The certificate in it is the one the phone pinned, so a signature made for one gateway signs in to no other.

A phone reads `not_found` as being unpaired and forgets its key. So the gateway answers `not_found` only when it refuses the phone, and then closes the connection: a method other than `hello`, `pair.redeem`, `auth.challenge` and `auth.prove` before signing in, a bad pairing secret, an unknown or revoked key, or a bad signature. A signed-in request for something that does not exist is answered `wrong_state`. A method that a phone may not call is answered `rejected`. So is a `chat.send` with a path after an `@`, an `actions.decide` that approves a request for a path, and a `projects.create` from a folder on the daemon's machine or with settings. A phone's `merges.diff` gives a credential file's body as `credentials`, never its lines. A phone's `files.read` gives a PNG, JPEG, GIF or WebP image, judged by its bytes, and is `rejected` for any other file.

A phone's `events.subscribe` shows it the projects and nothing else of the daemon. The snapshot's daemon state holds only its `seq` and the project list: machines, harnesses, credentials, settings, jobs and paired devices are empty or default. Of the daemon's log, a phone is sent only `project_added`, `project_archived`, `project_unarchived` and `project_deleted`, so the daemon `seq` a phone sees skips numbers.

A linked computer signs in as a phone does, with its gateway's own key, and may then call `computers.read`, `computers.deliver` and `computers.leave` and nothing else. Everything else is `rejected`, and so are those three for a phone. Computers are linked with `computers.join` as the first request of a connection. It takes the secret of `computers.invite`, which only links computers, as the secret of `gateway.pair` only pairs phones.

A phone may call `computers.list`. Each linked computer learns the phone's key within seconds, so the phone signs in to each at the `gateway` listed and pins the `fingerprint` listed. Until a computer has learned the key it answers `not_found`, and the phone tries again later rather than forgetting anything.

The daemon pings a phone every 30 seconds and closes a connection it has heard nothing from for 45.

Five failed attempts from one address within a minute make the gateway drop that address's connections for a minute, doubling with each further burst up to 15 minutes. A loopback address is never dropped, because a forwarder on the daemon's machine brings every connection from it. A phone does not count against the daemon being idle.
