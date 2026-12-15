# Contributing to x100

Thanks for helping. This page covers how to propose a change and what makes one easy to accept. The house
rules, written for people and coding agents alike, are in [`AGENTS.md`](AGENTS.md).

## Ways to help

- **Report a bug.** Open an issue with what you did, what you expected and what happened instead. Include your
  OS, the commit you built, and the relevant part of the daemon's log.
- **Propose a feature or a design change.** Open an issue first. x100 is built from its design documents, so a
  change to behaviour usually starts as a change to `docs/PRODUCT.md` or `docs/ARCHITECTURE.md`.
- **Send a pull request.** For anything larger than a small fix, agree the approach in an issue first, so your
  work is not spent on a direction that will not be taken.
- **Report a security problem privately.** Use the repository's
  [private vulnerability reporting](https://github.com/calm-logic/x100/security/advisories/new), not a public
  issue.

## Set up

Follow [Getting started](README.md#getting-started) in the README: rustup, a few system packages on Linux, then
`cargo build --workspace`. The toolchain is pinned, so everyone builds with the same compiler.

## Making a change

- **Read the design for the area you touch.** `docs/ARCHITECTURE.md` marks each choice **decided** or
  **proposed**. A proposed choice can change in a pull request that explains why. A decided one changes only
  after an issue where a maintainer agrees.
- **Change the code and its document together.** If your change makes a document wrong, fix the document in the
  same pull request. Nothing is kept for compatibility: replace the old form rather than leaving both.
- **Stored data is not kept compatible.** **Decided by the owner, 2026-12-05:** "No backward compatibility
  with existing projects, x100's own included. A change may change any stored shape with no migration.
  Fixtures are regenerated from the current build and checked by a round trip only." A change may give an
  event kind or field a new shape or meaning, or remove it, and a log an earlier build wrote may stop being
  readable. Say so in the pull request. Write no migration script and no code that reads the old shape.
  `cargo test -p x100-store --test stored_logs` plays a daemon through each kind of stored data and reads it
  back, so a build is checked against what it writes. When your change alters the shape of a stored event, a
  transcript entry, a terminal chunk or the daemon's log, commit it, then run `scripts/save-stored-log.sh` on
  that commit with a clean tree. Add the new `crates/x100-store/tests/stored_logs/<commit>/` directory and
  delete the previous one in a follow-up commit of the same pull request. The script replaces this machine's
  paths and stops if anything in the fixtures still names it; read the fixtures before you commit them all
  the same.
- **Test what users can observe.** Tests run on a scripted fake harness and a fake clock, so they are free and
  repeat exactly. Never make a default test call a real model provider; such tests are marked `#[ignore]`.
- **Run the four checks** before you open the pull request. CI runs the same on Linux and macOS:

  ```sh
  cargo build --workspace
  scripts/test.sh
  cargo clippy --workspace --all-targets -- -D warnings
  cargo fmt --check
  ```

  Install the pinned runner with `cargo install cargo-nextest --locked --version 0.9.152`.
  The script runs the default profile and the workspace doctests. Use `scripts/test.sh bench`
  after the workspace build for the end-to-end benchmark, or `scripts/test.sh ci` to run the
  benchmark, the Docker contract and the `sshd` tests together. On Linux, the script starts a systemd user scope and
  uses `TMPDIR=/tmp`. See [AGENTS.md](AGENTS.md) for targeted runs, prerequisite skips and the
  test groups that cap the heavy tests.

- **Keep pull requests focused.** One change per pull request is easier to review and to revert.

## Commits and pull requests

- Write commit subjects as a plain sentence about what is now true, for example "The lead deploys without linking
  when no existing Homebox project is named".
- In the pull request, say why the change is needed, what changed, and how you checked it. Paste what you
  observed. If a check could not run on your machine, say so.
- Prose in documents and pull requests is plain and direct, with no em dashes.
- Write no comments in code, doc comments included. A comment stays only where a check fails without it, such
  as the doc comments on `x100-proto/src/methods.rs` that the `PROTOCOL.md` test reads. A rule that must hold
  goes into a type, an assertion or a test. Existing comments are removed in a later sweep.
- When a pattern is about to get a third copy, refactor so the three share one implementation first. Keep
  code flat: early returns, small functions, no wrapper that only forwards a call.

## Coding agents

Contributions made with coding agents are welcome on the same terms as any other. You are the author: read the
diff, run the checks yourself, and make sure the pull request says what was verified and how. Agents working in
this repository should follow [`AGENTS.md`](AGENTS.md).

## License

x100 is [MIT](LICENSE) licensed. By contributing, you agree that your contributions are licensed the same way.
