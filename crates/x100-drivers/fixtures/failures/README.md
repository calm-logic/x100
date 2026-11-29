# Harness failure fixtures

What harnesses really said when an account ran out or a tool host was missing. The classifiers in
`src/failure.rs`, `src/limits.rs`, `src/antigravity/acp.rs` and `src/codex/rpc.rs` are tested against
these files, so a change to a harness's wording shows up as a failing test, not a guess.

| File | What it is | Where it comes from |
|---|---|---|
| `antigravity-third-party-quota.txt` | Antigravity's notice that its third-party (non-Gemini) quota is spent, one per line, with four reset times | Recorded. The builder copied it from x100's transcripts of another project, on an Antigravity login running claude-sonnet-5-5 and claude-opus-5-5, 2026-11-27 (task tsk_01M8J9KHF9YT2GN07GCTQASV6P, comment cmt_01M8JAMBBX26BJK6PKJA6VC3WC). `agy` sent it as ordinary assistant text and the turn ended as completed. The builder gave the whole first line and said that the same text also appears with each of the other three times. |
| `codex-code-mode-host-missing.jsonl` | The `warning` notification Codex's app-server sends when `codex-code-mode-host` is not next to its program | Recorded from Codex 0.171.0 against x100's fake provider on 2026-11-28, with the helper left out of a copy of the install. No request left the machine. The temporary install directory is replaced with `/home/ant/.local/bin`, where the builder's install has it. |
| `codex-code-mode-host-missing-model-text.txt` | What the model said in the same case: its own words, which vary | Recorded. The builder copied it from x100's transcript of another project's Codex driver. x100 does not classify on it, and a test checks that it does not. |
| `antigravity-resource-exhausted.txt` | `agy`'s `agent executor error:` chunk for an HTTP 429 with RPC status `RESOURCE_EXHAUSTED` | **Not a recording of a real quota failure.** No raw line was found in x100's records. The shape is the one `docs/HARNESSES.md` describes, which Antigravity 1.5.14 printed against x100's fake provider, so the `Message` is the fake provider's, not Google's. |
