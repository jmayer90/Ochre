# Documentation Map

Each fact has one owning document. Change the owner, then link to it from
anywhere else that needs it.

| Folder or file | Owns |
| --- | --- |
| [`../README.md`](../README.md) | What Ochre is, and how to build, run and use it: the starting point for newcomers. |
| [`../CONTRIBUTING.md`](../CONTRIBUTING.md) | How to report faults and offer changes. |
| [`requirements.md`](requirements.md) | What Ochre must do: principles, workflow, tools, shortcuts, file format, MCP interface. |
| [`roadmap.md`](roadmap.md) | What was built in which order, and the known gaps. |
| [`decisions/`](decisions/README.md) | Choices with options, rationale and status (Proposed, Accepted, Superseded). Each is numbered, such as ADR-0001 ("architecture decision record"). |
| [`file-format.md`](file-format.md) | The `.ochre` file layout, field by field. |
| [`architecture.md`](architecture.md) | How the code is organised: crates, modules, how a command flows, how to add one. |

The working agreement for agents is [`../AGENTS.md`](../AGENTS.md).

Prefer updating a document over adding a new one, and split one by topic when
it passes a few screens.
