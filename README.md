# Meridian x Chiron — Writing Assistant

> Working name. Final product name is TBD.

A background writing assistant for macOS that learns *your* mistakes. Like Grammarly, it watches
the text field you are typing in and underlines errors inline. Unlike Grammarly, every mistake is
remembered: recurring patterns surface as "common mistakes", practice is generated from your own
history, and because checking is done by an LLM it works in any language. The desktop app adds a
DeepL-style translator, sentence/word improvement, and a goal mode for deliberate learning.

It is a showcase for the Gaussian stack: **GaussMeridian** routes every LLM call, and **ChironDB**
stores everything (relational, vector, BM25/hybrid, graph and temporal in one engine). Meridian
itself is planned to run on ChironDB, so no third-party infrastructure is required.

Open source and self-contained: the app bundles ChironDB and Meridian and runs them locally.
The planned quickstart is:

```bash
git clone --recursive <repo-url>
cd <repo>
make run
```

Bring an LLM provider key (or a local Ollama endpoint); without one it starts in demo mode.
Alternatively, point it at your own ChironDB and Meridian server.

## Status

Requirements stage. No product code yet — the quickstart above does not work yet.

- [Requirements](docs/requirements.md) — what it does, acceptance criteria, targets, phases.
- [Tech stack and architecture](docs/tech-stack.md) — components, data model, Meridian–ChironDB contract.
