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
docker compose up -d     # ChironDB + Meridian
scripts/smoke.sh         # check the stack
make run                 # agent + desktop app (not built yet)
```

Bring an LLM provider key (or a local Ollama endpoint) in `.env`; without one Meridian uses its
mock provider (demo mode). The same stack can run on another host and the app can point there.

## Status

Requirements stage. No product code yet (`make run` does not exist). The backend stack in
`docker-compose.yml` runs and passes `scripts/smoke.sh` (21/21) on an Apple Silicon Mac with a
locally built ChironDB 0.7.5 image, which is not published yet. a test host not tested yet.

- [Requirements](docs/requirements.md) — what it does, acceptance criteria, targets, phases.
- [Tech stack and architecture](docs/tech-stack.md) — components, data model, Meridian–ChironDB contract.
