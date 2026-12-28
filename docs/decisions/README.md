# Decision Records

One file per decision: `ADR-NNNN-short-name.md`, numbered in order. A record
states the context, the options considered, the decision and its consequences.

## When to write one

Write one when most of these hold:

1. **A real fork:** at least two options were weighed and some rejected.
2. **Costly to reverse:** code, file formats or much work build on it.
3. **The why matters:** someone will later ask why it was done this way.

Otherwise update the document that owns the fact (see the
[documentation map](../README.md)).

## Status

- **Proposed:** written up and waiting on the maintainer. Not authority yet.
- **Accepted:** the maintainer agreed. Authoritative until superseded.
- **Superseded:** replaced by a later record, which it links to. Kept as history.

Only the maintainer marks a record Accepted, with the date. To change an accepted decision, write a new record that
supersedes it rather than editing the old one.

## Index

| Record | Decision | Status |
| --- | --- | --- |
| [ADR-0001](ADR-0001-build-our-own-editor.md) | Build our own pixel editor, clean-room in Rust, MCP first | Accepted 2026-12-05 |
| [ADR-0002](ADR-0002-document-file-format.md) | A document is one file: a zip of JSON and indexed images | Accepted 2026-12-05 |
| [ADR-0003](ADR-0003-dependencies-for-core-and-mcp.md) | Write our own MCP server and zip code; use serde_json and png | Accepted 2026-12-05 |
