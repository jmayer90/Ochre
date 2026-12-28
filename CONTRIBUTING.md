# Contributing to Ochre

Thank you for looking. Ochre is one person's project, built in small steps,
so the most useful things you can send are reports from using it.

## Reporting a fault

Open an [issue](https://github.com/jmayer90/Ochre/issues) with:

- what you did, what happened, and what you expected;
- the version (`ochre --version`, or Help > About) and your version of
  Windows;
- the `.ochre` file or a command file that shows it, if you can share one.

If a fault could let someone harm another person's computer, please don't
describe it in a public issue. Use **Report a vulnerability** on the
repository's Security page instead.

## Offering a change

For anything beyond a small fix, open an issue first and wait for a yes.
Not every good idea fits, and it is better to find that out before you have
done the work.

Then:

1. Set up Rust as in [Building](docs/architecture.md#building).
   [Architecture](docs/architecture.md) explains how the code is organised
   and how to add a command.
2. Keep the change small and about one thing, with a test that fails
   without it.
3. Before opening the pull request, run:

   ```
   cargo fmt --check
   cargo clippy --all-targets
   cargo test
   ```

   Clippy should give no warnings. If a window test fails only now and
   then on a busy computer, try `cargo test -p ochre -- --test-threads=1`.
4. If you changed a dependency, run `.\scripts\build-notices.ps1` and say
   in the pull request what the library is for and its licence. Ochre keeps
   dependencies few, and uses only free and open-source ones.

GitHub runs the same checks on every pull request.

## Clean room

Ochre is written without looking inside other editors. Please don't
contribute code, icons, art or wording taken from PyxelEdit, Aseprite or any
GPL editor, or written while reading their source. Code under MIT,
Apache-2.0 or CC0 is welcome with its origin named. See
[ADR-0001](docs/decisions/ADR-0001-build-our-own-editor.md).

## Agents

You may use a coding agent. [AGENTS.md](AGENTS.md) is what it should read.
You are responsible for what you send: read it and run it first.

## Licence

Your contribution is licensed as Ochre is, under MIT or Apache-2.0 at the
user's choice.
