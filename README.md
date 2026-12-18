<p align="center"><img src="docs/assets/logo-256.png" width="128" height="128" alt="myPal logo: a smiling bear"></p>

<h1 align="center">myPal</h1>

<p align="center"><b>A writing assistant that learns your mistakes.</b><br>
It checks what you write, remembers what you get wrong, and turns it into practice.</p>

<p align="center">
  <a href="https://github.com/KevinC76/myPal/actions/workflows/build.yml"><img src="https://github.com/KevinC76/myPal/actions/workflows/build.yml/badge.svg" alt="Build status"></a>
  <img src="https://img.shields.io/badge/macOS-Apple%20Silicon-92745B" alt="macOS, Apple Silicon">
  <img src="https://img.shields.io/badge/Windows-x64%20(phase%201)-92745B" alt="Windows x64, phase 1">
  <img src="https://img.shields.io/badge/storage-ChironDB-C092AD" alt="Storage: ChironDB">
  <img src="https://img.shields.io/badge/LLM-any%20provider-C092AD" alt="LLM: any provider">
</p>

<p align="center"><img src="docs/assets/demo.gif" width="860" alt="myPal in use: Improve finds two mistakes in a sentence, one is fixed, a rewrite is copied; Translate turns Indonesian into English; the Mistakes view lists the patterns it learned"></p>

> Working name (repository `myPal`).

A background writing assistant. Like Grammarly, it watches the text field you are typing in and
underlines mistakes in place (macOS). Unlike Grammarly, it remembers every mistake: recurring
patterns show up as your common mistakes, practice is built from your own history, and because
checking is done by an LLM it works in any language. The desktop app adds a DeepL-style
translator, sentence and word improvement, and a goal mode for deliberate learning.

It is a showcase for the Gaussian stack: **ChironDB** stores everything (relational tables,
vectors, and BM25 + vector hybrid search in one engine) and ships inside the installer;
**GaussMeridian** routes LLM calls, or you pick any OpenAI-compatible provider (OpenAI, Gemini,
Claude, DeepSeek, OpenRouter, Ollama, vLLM, or your own gateway).

## What it looks like

<table>
  <tr>
    <td width="50%"><img src="docs/assets/screenshots/mistakes-mypal.png" alt="Mistakes view: recurring patterns such as 'Verbs take -es with he, she, or it' with examples, a trend line and how often each happened"><br><b>Mistakes.</b> Every mistake you fix is grouped into a pattern you can learn from, with examples and a trend.</td>
    <td width="50%"><img src="docs/assets/screenshots/improve.png" alt="Improve view: 'go' corrected to 'went' and 'discuss about' to 'discuss', each with an explanation and Fix and Not a mistake buttons"><br><b>Improve.</b> Finds mistakes with an explanation, rewrites in four tones, and copies the result.</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/assets/screenshots/translate.png" alt="Translate view: Indonesian text detected and translated into English, with a copy button"><br><b>Translate.</b> Detects the language, translates in natural, formal or informal style, and offers other words on a click.</td>
    <td width="50%"><img src="docs/assets/screenshots/goals.png" alt="Goals view: the goal 'Use past tense correctly in my weekly reports' with its patterns, drill results and next review"><br><b>Goals.</b> Practice built from your own mistakes, with spaced review.</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/assets/screenshots/settings.png" alt="Settings, AI model: GaussMeridian chosen for chat with the model gemini-3.5-flash-lite, embeddings chosen separately"><br><b>Any AI provider.</b> Chat and embeddings are chosen separately; keys stay in the Keychain or Credential Manager.</td>
    <td width="50%"><img src="docs/assets/screenshots/mistakes-dark.png" alt="The Mistakes view in the dark theme"><br><b>Three themes.</b> myPal, Light and Dark.</td>
  </tr>
</table>

Screenshots and the demo come from the demo data set (`scripts/demo-seed.sh`), not a real user's
history.

## Install

Two installers, neither needing Docker: each brings its own ChironDB, which myPal starts and
stops itself. myPal starts it only when it opens and nothing answers on ChironDB's port (7401),
and stops it when you Quit myPal. If you also keep the Docker ChironDB, start Docker before you
open myPal: otherwise myPal starts its own, empty ChironDB on 7401 until you Quit it. A ChironDB
myPal did not start (Docker's) is never replaced: when it goes down, myPal says "ChironDB down".

- **macOS** (Apple Silicon): `myPal.dmg`. Open it and drag `myPal.app` to Applications.
- **Windows** (x64): `myPal_0.1.0_x64-setup.exe`. It installs for the current user in
  `%LOCALAPPDATA%\myPal`, with no administrator rights. On Windows myPal is the app window, the
  local API and a tray icon (Open, Quit); it does not check text inside other apps yet.

Download them from the latest run of the
[package workflow](https://github.com/KevinC76/myPal/actions/workflows/package.yml) (Artifacts:
`myPal-macOS`, `myPal-Windows`; each is a zip holding the installer), or from a release once one is
published. Downloading an artifact needs a signed-in GitHub account, and artifacts expire 90 days
after their run. Or build them: `make dmg` on a Mac, `scripts/package-windows.sh` in Git Bash on Windows.

**The installers are not signed.** The first time you open myPal:

- macOS: open it once (macOS refuses), then go to System Settings › Privacy and Security and click
  **Open Anyway**. Or run `xattr -dr com.apple.quarantine /Applications/myPal.app` before opening
  it. On macOS 14 and earlier, right-click `myPal.app` › Open, then Open again, also works.
- Windows: SmartScreen says "Windows protected your PC". Click **More info**, then **Run anyway**.

**One user per Mac or PC.** myPal's ports (7410 for the agent, 7401 for ChironDB) are per
machine, not per account. If a second account on the same machine opens myPal while the first
account's myPal runs, it sees the first account's myPal and data. Use myPal from one account only.

**Upgrading.** Quit myPal first (menu bar on macOS, tray on Windows), then install the new
version over the old one. Your data and settings stay. On Windows the installer also stops a
myPal that is still running.

**Uninstalling.** macOS: Quit myPal and drag `myPal.app` to the Bin. Windows: Settings › Apps ›
myPal › Uninstall. Neither removes your data. On Windows the uninstaller's "Delete the
application data" box removes only `%APPDATA%\id.gaussian.mypal` (the window's cache), not your
myPal data. To remove that too, delete the folder `%APPDATA%\mypal` (settings, API token,
ChironDB's files) and, in Credential Manager › Windows Credentials, the generic credentials
whose names end in `.mypal` (your provider keys; `cmdkey /list` shows them,
`cmdkey /delete:NAME` removes one). On macOS delete `~/Library/Application Support/mypal` and
the Keychain items of service `mypal` (Keychain Access, search "mypal").

**First run.** Open Settings › AI model and pick a provider (OpenAI, Gemini, Claude, Ollama, …)
with its key, for chat and for embeddings. Saving the embeddings choice sets myPal up (the
ChironDB tables); **Set up myPal** in Settings does the same. Meridian is optional: you need it
only if you choose it as the provider. On macOS, grant Accessibility when asked (Settings walks
through it). Your data is in `~/Library/Application Support/mypal` (macOS) or `%APPDATA%\mypal`
(Windows); ChironDB keeps its files in the `chirondb` folder there.

**Moving your data from the Docker setup.** The installed myPal starts its own ChironDB only
when nothing answers on its port (7401), so stop the Docker one first:

1. In the Docker-backed myPal: Settings › **Export everything**, and save the file.
2. `docker compose stop chirondb`
3. Quit myPal, then open the installed myPal from Applications (macOS) or the Start menu
   (Windows); it starts the bundled ChironDB, which is empty.
4. Settings › **Set up myPal** (labelled **Check connection** once myPal was set up before). It
   creates the tables and vector collections in the new ChironDB; Import fails without them. Keep
   the AI model settings you had: the installed app reads the same settings file, and Import
   embeds your data again with the embeddings model chosen there.
5. Settings › **Import an export**, and pick the exported file.

## Quickstart (from source)

Needs Docker (Docker Desktop, OrbStack or Colima), Rust, Node 18+ and the Xcode command line tools.

```bash
git clone https://github.com/KevinC76/myPal.git && cd myPal
cp .env.example .env
docker compose up -d     # ChironDB + Meridian
make run                 # build, first-run setup, open the app (it starts the agent)
```

`make run` creates a local Meridian account and API key (stored in the macOS Keychain) and the
ChironDB schema the first time. Then grant myPal **Accessibility** access when macOS asks
(System Settings › Privacy and Security › Accessibility); Settings in the app walks through it.

> The `kevinchiputra/chirondb:0.7.5` image is not published yet; until it is, build it from the
> ChironDB OSS repository at release 0.7.5 (see `docs/requirements.md`, Risks).

### An LLM

Settings › AI model picks the provider for chat and, separately, for embeddings: GaussMeridian
(the default), OpenAI, Google Gemini, Anthropic Claude, DeepSeek, OpenRouter, Ollama, vLLM, or
Custom for any other OpenAI-compatible API (Token Router, a gateway of your own). Keys go to the
macOS Keychain; the model field lists the provider's own models. Claude and DeepSeek have no
embeddings API, so pick another provider for embeddings. Changing embeddings rebuilds the stored
vectors from your data; nothing is deleted.

With Meridian and no provider behind it, Meridian answers from its mock provider and the app
shows **demo mode**. Give Meridian a model:

- **A provider key** in `.env` (Gemini is the one Meridian 3.0.0 routes reliably), then
  `docker compose up -d meridian`.
- **A local model**, no key and no spend: llama.cpp with a chat GGUF and an embedding GGUF.

  ```bash
  brew install llama.cpp
  CHAT_GGUF=/path/Qwen3-1.7B-Q4_K_M.gguf EMBED_GGUF=/path/Qwen3-Embedding-0.6B-Q8_0.gguf scripts/local-llm/run.sh
  ```

  Then set `OPENAI_BASE_URL=http://host.docker.internal:8081/v1` and `OPENAI_API_KEY=local-llama`
  in `.env` and run `docker compose up -d meridian`. `scripts/local-llm/compat.py` fixes the two
  places where Meridian 3.0.0 and llama.cpp disagree. A 1.7B model works but misses some
  mistakes; a larger or hosted model checks better.

## Using it

- **While you write, in any app:** mistakes get a red underline after you pause. Click one for the
  card: Accept replaces it, Dismiss teaches myPal it was not a mistake, Improve offers rewrites of
  the sentence. A correct but weak word gets a mauve underline with a stronger one ("Better: huge");
  it is never stored as a mistake. A pink badge at the field's top-right corner counts the
  suggestions; click it for the list and pick one to apply it. ⌃⌥⌘K checks the selected text in apps that hide text positions; ⌃⌥⌘P pauses.
  Password fields and the apps listed in Settings are never read. Terminals are on that list by
  default; remove Terminal there and myPal checks what you type in Terminal.app too (a fix is
  retyped on the input line, so it works at a prompt or in `cat`, not in full-screen editors).
- **The app** (menu bar › Open myPal): *Mistakes* (your recurring patterns, trends, examples of
  correct use), *Translate*, *Improve*, *Goals* (practice from your own mistakes, spaced review)
  and *Settings*, the last item of the sidebar (connection, languages, categories, clearer
  sentences, stronger words for correct but weak ones, Tab accepts, apps never read, export, import,
  delete).
- **The CLI**, for scripts: `target/debug/mypal --help`. Every command prints JSON, e.g.
  `mypal check "She go home." --record accepted`, `mypal patterns --days 30`,
  `mypal translate "Selamat pagi" --to en`, `mypal words "The new office is very big."` (stronger
  words for correct but weak ones).

## Tests

```bash
cargo test                 # unit + property tests (span validation, offsets, JSON extraction, grading, …)
PROPTEST_CASES=1000000 cargo test --release props   # long property run
scripts/smoke.sh           # the compose stack: ChironDB SQL/vector/hybrid, Meridian end to end
make diff                  # differential: CLI vs local API on the same data, export/import round trip
make ui-e2e                # every view of the app in headless Chrome against the real agent
make browser-e2e           # the background agent in a Chrome window (underline, Accept, Tab)
make e2e                   # the agent in TextEdit: underline, card, Accept, Dismiss, Improve
make bundle                # target/debug/bundle/macos/myPal.app with the agent and UI inside
CLAUDE_CONFIG_DIR=~/.claude make claude-test   # every feature, tested by Claude Code
```

`make claude-test` runs `claude -p` with the brief in `tests/claude-e2e.md`: Claude exercises
each feature's acceptance criteria through the CLI, the local API and the scripts, and writes a
report to `tests/results/`.

## Brand

The logo (`docs/assets/logo.png`, app icons in `app/src-tauri/icons`) gave the first palette
(2026-12-14: ivory, near-black ink, honey tags). Second iteration (2026-12-17, requirements F9):
four anchors, canvas `#FBEBDA`, pink `#F8BED7`, mauve `#C092AD` and brown `#92745B`, with darker
shades of the brown and the mauve where text and the focus ring need the contrast. Declared once
as tokens in `app/src/styles/tokens.css`.

The app window has three themes, picked in Settings › Appearance and kept in the window's
`localStorage` (`mypal-theme`): **myPal** (the default, the palette above), **Light** and **Dark**
(neutral greys, no brand colour). The agent's overlay always uses myPal. `tests/ui-e2e.mjs` checks
every text in every view against its background in each theme (at least 4.5:1) and the focus ring
(at least 3:1). Ratios below are against the canvas unless named.

| Role | myPal (default) | Light | Dark | Used for |
| --- | --- | --- | --- | --- |
| Canvas | `#FBEBDA` | `#FAFAFA` | `#1A1A1A` | App background |
| Sidebar and quiet surfaces | `#F4E0CB`, `#EBD3BA` | `#F1F1F1`, `#E6E6E6` | `#222222`, `#2D2D2D` | Sidebar, hover, panels, quiet buttons |
| Ink | `#3B2E24` | `#1C1C1C` | `#EDEDED` | Text (11.2:1, 16.3:1, 14.9:1) |
| Muted | `#6E5442` | `#5C5C5C` | `#A6A6A6` | Secondary text (6.0:1, 6.4:1, 7.2:1) |
| Primary action | `#6E5442`, text `#FBEBDA` | `#1C1C1C`, text `#FAFAFA` | `#EDEDED`, text `#1A1A1A` | Primary buttons, selected choices (6.0:1, 16.3:1, 14.9:1) |
| Control edges (myPal: brown) | `#92745B` | `#8A8A8A` | `#7A7A7A` | Borders of text fields and dropdowns (3.7:1, 3.3:1, 4.1:1); in myPal also the agent's chip hairline |
| Where you are (myPal: pink) | `#F8BED7`, text `#3B2E24` | `#D6D6D6`, text `#1C1C1C` | `#4A4A4A`, text `#EDEDED` | The current sidebar item and the selected goal; "improving", "correct", "allowed" and status tags, picked word, selection (8.3:1, 11.7:1, 7.6:1); in myPal also the agent's pal badge |
| Mauve | `#C092AD` | `#A3A3A3` | `#8C8C8C` | Anchor; not used in the app window |
| Mauve, strong | `#9A6A8C` | `#6B6B6B` | `#A6A6A6` | Better-word underline in the agent overlay, which always uses the myPal value |
| Focus | `#8A5C7D` | `#3B3B3B` | `#D2D2D2` | Focus ring (on the sidebar 4.2:1, 9.9:1, 10.5:1; on a hovered item 3.7:1, 9.0:1, 9.1:1) |
| Rules | `#DCC3AA`, `#EBD8C4` | `#DADADA`, `#E6E6E6` | `#3A3A3A`, `#2D2D2D` | Hairlines |

## Status

Built on 2026-12-14 on an Apple Silicon Mac with a local llama.cpp model behind Meridian.
The test results:

- unit and property tests: 61/61 (2026-12-18, `cargo test --workspace`: 43 in mypal-core, 18 in mypal-agent; 56/56 earlier that day, before the sidecar and Windows tests), with the properties also run at a million cases each (2026-12-14) and at 100,000 (2026-12-17);
- the CLI-vs-API differential test: 50/50 (2026-12-17, also with Gemini); 47/47 on 2026-12-18 on the demo store, which has no goal (three progress checks are per goal);
- the UI end-to-end test: 20/20 (2026-12-17, with the brand v2 contrast, layout and theme checks); 2026-12-18 on the demo store: 20 of 21 with the new AI model and language steps, the goals step skipped because that store has no goal;
- the stack smoke test: 21/21 (2026-12-18);
- the packaging smoke (bundled ChironDB): 6/6 on this Mac against `target/debug` and in CI on macos-latest and windows-latest (https://github.com/KevinC76/myPal/actions/runs/50244946471, 2026-12-18, after the final review; step f: a ChironDB myPal did not start is not replaced); in https://github.com/KevinC76/myPal/actions/runs/50244946464 also against the dmg's binaries and the installed Windows files, plus an upgrade and an uninstall over a running agent on Windows. Earlier: 5/5 on this Mac against the binaries inside the release `myPal.app` from `myPal.dmg` (2026-12-18), and in CI on macos-latest and on windows-latest against the files the NSIS installer put in `%LOCALAPPDATA%\myPal` (https://github.com/KevinC76/myPal/actions/runs/50238597352);
- the agent in Chrome: 32/32 (2026-12-18, after the provider change);
- the agent end-to-end test in TextEdit: 18/18 (2026-12-17, with the badge step; the `have -> has` pattern unsuppressed for the run);
- the agent in Chrome: 30/30 (2026-12-17, after fixing the two defects QA found: a sentence typed again in the same field was not checked again, and the badge state was not updated when focus left the field); 32/32 in QA's final pass on the merged branch, with the `have -> has` pattern unsuppressed for the run;
- the overlay seen on screen (QA final pass, TextEdit): red, mauve and blue underlines, the canvas chip and the pink badge;
- the latest acceptance test by Claude Code (run 7, 2026-12-17, Gemini): 46 of 55 criteria pass, 0 partial, 3 failing (those two browser steps and that suite's exit), 6 not exercised. QA verdict: `tests/results/qa-2026-12-17.md`. Reports are in
[tests/results](tests/results); per-feature status is in `docs/requirements.md` § 10. Not done yet: a signed release (the `.dmg` and the NSIS `.exe` are unsigned;
no LaunchAgent install), the published ChironDB 0.7.5 and arm64 Meridian images, Meridian on ChironDB (its own
repository), testing on a test host, and the license files for publishing.

- [Requirements](docs/requirements.md) — what it does, acceptance criteria, targets, phases.
- [Tech stack and architecture](docs/tech-stack.md) — components as built, data model, contracts.

Licensed AGPL-3.0 (ChironDB, its client and Meridian are AGPL-3.0).
