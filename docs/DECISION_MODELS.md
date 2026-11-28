# Decision models

What x100 needs to know to call the three decision models the gate's classifier can use, for anyone working on
the adapters in `crates/x100-gate/src/decision`. The choice of these three is **decided (owner, 2026-11-12)** in
`docs/ARCHITECTURE.md`. Read on 2026-11-12 from each vendor's own documentation.

The same connected model also handles five other daemon calls through the same adapters and proxy path:

- **First-message difficulty rating (`OneOffPurpose::Rate`, R5):** one choice question with four options.
- **Per-turn effort routing (`OneOffPurpose::RouteTurn`):** one choice question (`trivial`, `standard`, `complex`)
  on cold turns when an agent's effort range spans multiple levels.
- **Worker comment wake triage (`OneOffPurpose::TriageComment`):** one choice question (`needs_action`,
  `fyi_only`) on worker comments without `@mentions`; suppresses wakes only when `fyi_only` has confidence >= 0.75.
- **Merge-check failure triage (`OneOffPurpose::TriageFailure`):** one choice question (`code_bug`,
  `transient_flake`, `env_missing`) on a failed or timed-out merge check; auto-retries once only when
  `transient_flake` has confidence >= 0.75.
- **Parallel batch classification (`OneOffPurpose::ClassifyBatch`):** runtime caller-defined choice questions via
  `DynamicAsking` (1 to 64 items against 2 to 32 options, bounded concurrency 8) backing the `classify_batch` tool
  across Gemini, OpenAI, and Jev.

A decision model takes an input and a set of typed questions and returns a typed answer with probabilities. It
writes no text. All three take an API key only; none runs on a subscription login.

| | Gemini Decision 1 | OpenAI Decisions | Jev (TypeSafe AI) |
|---|---|---|---|
| Call | `POST https://generativelanguage.googleapis.com/v1beta/decisions` | `POST https://api.openai.com/v1/decisions` | `POST https://api.typesafe.ai/v1/systemone` |
| Key | header `x-goog-api-key` | `Authorization: Bearer` | `Authorization: Bearer` |
| Model | `gemini-decision-1` | `gpt-6-luna`, the only one accepted | `jev-1.14.0`; `jev-latest` moves, so pin |
| Input | `input`: a string or content blocks | `input`: a string or messages | `state`: a string, object or array |
| Questions | a map of key to question, up to 1,000 | an array with optional `name`, up to 400 | a map of name to question |
| Yes or no | `noul`, optional `criteria` with `true_description`, `false_description` | `predicate`, instructions only | `noul`, optional `criteria` with `true`, `false` |
| Choice | `criteria`: a map of option to description, 2 to 255 | `choices`: an array of `{value, description}`, 2 to 255 | `criteria`: a map of option to description, 1 to 255 |
| Score | `criteria`: an array of level descriptions, lowest first | `levels`: an array of `{label, description}`, 2 to 10 | `criteria`: an array of level descriptions |
| Choice answer | `choice`, `probabilities` (map), `confidence` | `choice`, `probabilities` (array of `{value, probability}`), `confidence` | `choice`, `probabilities` (map), `confidence` |
| Yes or no answer | `noul` from 0.01 to 0.99, `confidence` | `probability` | `noul` from 0 to 1 |
| Answers in the response | keyed by question | an array in question order, with `name` | keyed by name |
| Input tokens | `usage.total_input_tokens` | `usage.input_tokens` | `usage.input_tokens` |
| Price | $0.10 per million input tokens, output free, and a free tier | $0.10 per million input tokens, output free | $0.042 per million input tokens, output free |
| Context | 262,144 tokens | not stated in tokens | 64k a request, 32k a question, by default |
| Status | v1beta, Gemini Developer API only | generally available | keys from the console; third parties call it waitlisted |

The answer and token rows are where the adapters read them. Gemini's request body is inferred from its
reference pages. No real call has confirmed any of the three.

## Details that matter to a client

- **Gemini.** The model never sees a question's key, so the whole question goes in `instructions`. Options are
  sorted by key before they are judged, and a tie goes to the first. A choice always spreads its probability
  over the options even when none fits, so give it a catch-all option. A yes or no never goes above 0.99.
  A blocked input is `prompt_feedback.block_reason` with no answers. Errors are
  `{"error": {"code", "message"}}` with 400, and 429 `RESOURCE_EXHAUSTED`. Free tier: 200 requests a minute,
  10,000 a day.
- **OpenAI.** One question may come back as `{"type": "refusal"}` while the others are answered. Error bodies
  are not documented. A third party saw 403 "Decision API is not enabled for this user" during the beta.
- **Jev.** The question's name is not shown to the model; option names and descriptions are. 400 is
  `{"detail": ...}`, 422 is `{"detail": [...]}`. 429 and 529 are retried with backoff. A paper (arXiv
  2609.26758) reports that it can follow an option's name over the description bound to it, so name options
  for what they mean.

## Not stated, and the vendors' advice

None of them states a latency guarantee or how `confidence` is computed. Google claims 150 to 250 ms end to
end; that is the vendor's figure.

x100 follows the vendors' advice: set thresholds from labelled examples, treat the input as untrusted, and keep
a person on high-stakes actions.
