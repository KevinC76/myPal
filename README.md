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

Open source and self-contained: ChironDB and Meridian come with the repository as a Docker
Compose stack, and the agent and app run natively on the Mac. The planned quickstart is:

```bash
git clone <repo-url> && cd <repo>
cp .env.example .env
docker compose up -d     # ChironDB + Meridian (defined, not yet tested)
make run                 # agent + desktop app (not built yet)
```

Bring an LLM provider key (or a local Ollama endpoint) in `.env`; without one Meridian uses its
mock provider (demo mode). The same stack can run on another host and the app can point there.

## Status

Requirements stage. No product code yet. `docker-compose.yml` defines the backend stack; it has not been started
and tested yet (planned on this Mac and on a test host). `make run` does not exist yet.

- [Requirements](docs/requirements.md) — what it does, acceptance criteria, targets, phases.
- [Tech stack and architecture](docs/tech-stack.md) — components, data model, Meridian–ChironDB contract.
