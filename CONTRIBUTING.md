# Contributing

Thank you for helping. This page says how to propose a change and what every pull
request has to meet. For a large change, open an issue first and agree on the idea
before you write the code.

Report vulnerabilities in private, as [SECURITY.md](SECURITY.md) explains. Never
in an issue or a pull request.

## Start

You need [Rust](https://rustup.rs) 1.92 or later and the
[system packages that Tauri asks for](https://v2.tauri.app/start/prerequisites/).

```sh
rustup component add rustfmt clippy
cargo run
```

The [README](README.md#build) lists what each folder is for. Put a rule that needs
no window in `crates/core`, where a unit test can check it in milliseconds.

## Make a change

1. Fork the repository and start a branch from `main`.
2. Write the test first and see it fail. For a bug, the test reproduces the bug.
3. Make the smallest change that solves the problem.
4. Run the checks below.
5. Open a pull request against `main`.

## Rules for every pull request

A pull request that breaks one of these waits until it is fixed, or until it
explains why it is an exception.

### Scope

- One pull request, one purpose. A refactor and a new feature go apart.
- No leftovers: no unused code, debug output or unrelated formatting.
- If people will notice the change, the README changes with it.

### Code

- **No new `unsafe`.** The workspace denies it. The only exception is
  `app/src/macos.rs`, for calls to macOS that have no safe version. If you think you
  need another one, open an issue first. Each block says in a `// SAFETY:` comment
  why it is sound.
- **No crashes on purpose.** Outside tests, return the error or handle it. Do not
  use `unwrap`, `expect` or `panic!` on anything that can fail while the app runs.
- Do not silence a lint to make CI pass. If the lint is wrong, say why next to the
  `allow`.
- Never load a page on the main thread: on Windows that blocks the app for ever.
- Think of macOS, Windows and Linux. If a change is for one of them, use `cfg` and
  say so in the pull request.
- Comments say why, not what. Code, comments and commits are in English.
- The interface speaks English and Spanish: add each text in both, in `ui/main.js`,
  or in `app/src/macos.rs` if it is of the menu of macOS.

### Security

People sign in to the accounts of their company here, and an Odoo page can run
code from third parties.

- Treat everything that comes from a page or a link as hostile: check it, and limit
  how often it can arrive.
- A new command for Odoo pages needs a reason, a limit and a check of the tab that
  calls it. Give it only the permission it needs.
- Never read, store or log passwords, cookies or tokens. The addresses of tabs can
  carry tokens, so do not log them either.
- No telemetry.
- Tests and screenshots use made-up data, never a real Odoo database.

### Dependencies

- Add one only if writing it yourself would be worse, and say why in the pull
  request.
- It has to come from crates.io, with a license that `deny.toml` accepts.
- Commit the changes to `Cargo.lock`.

### Tests

- New behaviour comes with a test that fails without the change.
- Rules go in the unit tests of `crates/core`. What needs a window goes in the
  self-test, `app/src/selftest.rs`.
- Do not remove or weaken a check to make it pass.

## Checks

CI runs these, and all of them have to pass:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --locked
cargo deny check        # cargo install cargo-deny
```

Run the self-test too. It opens the real app and drives it:

```sh
cargo run -p ohdoo --features selftest    # Windows and Linux
dev/selftest-macos.sh                     # macOS, needs Node.js and an unlocked screen
```

**Pull requests do not run on macOS in CI.** If you touch `app/src/macos.rs`, the
shortcuts or the window, run the self-test on a Mac and paste the last line of the
result. If you have no Mac, say so and a maintainer will run it.

## Write the pull request

The title says what changes for the person who uses the app, in the imperative:
"Keep the app running when its window closes on macOS". The description has:

- **What and why**: the problem, and what happens now.
- **Security**: what a page, a link or another program can do now that it could
  not do before. Leave it out if nothing changes.
- **Checks**: what you ran and the result, with the number of checks that passed,
  failed and were skipped. Also say what you did **not** test.
- A picture, before and after, if the interface changes.

You answer for all the code you send, also for what a tool wrote for you. Read it
and understand it before you ask someone else to.

## Review and merge

- CI is green and every comment has an answer before the merge.
- Pull requests are squashed into one commit, so the title becomes the history of
  `main`.
- If `main` fails only because GitHub had no macOS machine, run that job again with
  `gh run rerun <id> --failed`.

Contributions are published under the license of the project,
[LGPL-3.0-or-later](COPYING.LESSER).
