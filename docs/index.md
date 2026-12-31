---
type: index
subject: Eggkeep documentation map
artifact: index
status: active
owner: "@atterdag"
concepts: []
tags: [index]
sources: []
date: 2026-11-01
---

# Eggkeep documentation

This folder is an Obsidian vault and renders on GitHub. Links are standard relative Markdown links, never `[[wikilinks]]`, so both work.

| Area | Start here |
| :-- | :-- |
| Architecture | [Arc42 sections](https://github.com/Eggkeep/eggkeep-architecture/blob/main/arc42/README.md), [Policy semantics](architecture/policy-semantics.md), [C4 workspace](https://github.com/Eggkeep/eggkeep-architecture/blob/main/workspace.dsl) |
| Decisions | [ADR index](https://github.com/Eggkeep/eggkeep-architecture/blob/main/adr/README.md), in the architecture repository; also at `architecture/adr/` in the submodule |
| Spikes (Milestone 0) | [Spikes](https://github.com/Eggkeep/eggkeep-architecture/blob/main/spikes/README.md) |
| Guides | [Trying an alpha of Eggkeep](testers.md), [Trying the first prototype](prototype.md), [Building and installing the packages](packages.md), [Your passkey file](passkey-file.md): the file that holds the passkeys you can copy to another computer, and [Rules for everybody on a computer](policy-files.md): policy files, for administrators |
| Security | [Threat model and properties](security/) |
| Governance | [GOVERNANCE.md](../GOVERNANCE.md), [SECURITY.md](../SECURITY.md), [CONTRIBUTING.md](../CONTRIBUTING.md) |
| Backlog | [How the backlog is ordered and what is next](project/backlog.md) |
| Working with Claude | [Project instructions](project/claude-project-instructions.md) |

## Conventions

- Every note carries the frontmatter from [templates](templates/).
- Diagrams: Mermaid in notes, Structurizr DSL for C4 (`architecture/workspace.dsl`).
- Scripts and commands are marked **tested** or **untested**.
- `main` is protected: edit on a branch, commit, open a pull request. A person signs off each commit with `git commit -s`, which adds a line saying that they may contribute the change. A coding agent never does; [CONTRIBUTING.md](../CONTRIBUTING.md#developer-certificate-of-origin) says who certifies its commits.
