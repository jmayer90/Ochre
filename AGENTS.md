# Ochre: Working Agreement

This is the instruction file for coding agents in this repository. It covers
how we work. What Ochre is lives in [`docs/`](docs/README.md); keep this file
short and stable, and put facts in the document that owns them.

## How we work

The maintainer sets goals, priorities and design direction, and judges how
the tool feels to use. An agent implements, debugs, tests and documents.

Work in small, usable changes. Each one can be reviewed on its own and leaves
the editor building and running.

1. Run `git status --short` first and preserve unrelated changes.
2. Read [`docs/README.md`](docs/README.md), then only the documents the task
   needs. If they disagree with the code, raise it before building on either.
3. For anything beyond a small fix, agree the plan with the person you are
   working for before editing.
4. Keep to the task. Report other faults and ideas; don't fix them in the
   same change.
5. Ask only when a choice changes the outcome, cost or direction. Settle
   routine details yourself and say what you chose.

## Documentation

[`docs/README.md`](docs/README.md) says which document owns which fact. Update
the owner of a changed fact in the same change, and link to it from elsewhere
instead of copying it. A choice that is costly to reverse gets a
[decision record](docs/decisions/README.md); only the maintainer accepts one.

## Clean room

- PyxelEdit is studied only by using it as an ordinary user. Never decompile,
  unpack or read its code or files, and never copy its icons, art or wording.
  Screenshots of it stay out of the repository.
- Code under MIT, Apache-2.0 or CC0 may be used with attribution in the code
  and the pull request. GPL code (LibreSprite, rx, GrafX2) and Aseprite's
  proprietary source are ideas only.
  ([ADR-0001](docs/decisions/ADR-0001-build-our-own-editor.md))

## Boundaries

- Free or open-source tools and dependencies only; no paid services, accounts,
  telemetry or online features.
- Name each new dependency with its licence and purpose before adding it.
  Keep dependencies few.
- Do not push, publish or change the licence unless the maintainer asks.
- No destructive Git commands or history rewriting.
- No AI attribution in commits or pull requests: no `Co-Authored-By`,
  session or "generated with" lines.

## Rust

- Rust on the GNU toolchain (`stable-x86_64-pc-windows-gnu`); no Visual
  Studio tools.
- Before handing off code: `cargo fmt --check`, `cargo clippy --all-targets`
  with no warnings, and `cargo test`.
- A change with no code in it needs none of those: check its links.
- Speed: `cargo run --release -p ochre-core --example bench`; MCP round
  trips: `cargo run --release -p ochre --example mcp_bench`.
- MCP: `.mcp.json` runs `target/release/ochre.exe mcp`; rebuild with
  `cargo build --release -p ochre` after changing code.
- Drawing headless: `cargo run --release -p ochre -- run <file.jsonl> --out
  <folder>`; see `samples/` and [`docs/architecture.md`](docs/architecture.md).
- After changing a dependency: `.\scripts\build-notices.ps1`.
- Installer: `.\scripts\build-setup.ps1` makes
  `target\setup\release\Ochre-setup-<version>.exe`; see
  [Installing](docs/architecture.md#installing).
- The window: `cargo run --release -p ochre` (or `target/release/ochre.exe
  [file.ochre]`); while it is open, `ochre mcp` draws in it. Building the
  `ochre` program needs the one-time setup in
  [Building](docs/architecture.md#building).
- `unsafe` is forbidden unless the maintainer agrees to it.
- Fast is a requirement: measure (open, save, stroke, redraw) rather than
  assume, and give the numbers with the change.

## Handing over

Say what changed, what was built, which checks ran with their results, what
was looked at on screen, and what was not checked. Never report a skipped
check as passed. Only a person can say that something feels right to use.
