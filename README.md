<p align="center"><img src="assets/logo-256.png" width="128" height="128" alt="myPal logo: a smiling bear"></p>

<h1 align="center">myPal</h1>

<p align="center"><b>A writing assistant that learns your mistakes.</b><br>
It checks what you write, remembers what you get wrong, and turns it into practice.</p>

<p align="center">
  <a href="https://github.com/KevinC76/myPal/releases/latest/download/myPal.dmg"><img src="https://img.shields.io/badge/Download-macOS%20(Apple%20Silicon)-92745B?style=for-the-badge&logo=apple&logoColor=white" alt="Download myPal for macOS (Apple Silicon)"></a>
  <a href="https://github.com/KevinC76/myPal/releases/latest/download/myPal-setup.exe"><img src="https://img.shields.io/badge/Download-Windows%20(x64)-92745B?style=for-the-badge" alt="Download myPal for Windows (x64)"></a>
</p>

<p align="center">Free and MIT licensed. No subscription: you bring your own AI.<br>
On Windows, myPal checks text in its own window only, not yet inside other apps.</p>

<p align="center">
  <a href="https://github.com/KevinC76/myPal/actions/workflows/build.yml"><img src="https://github.com/KevinC76/myPal/actions/workflows/build.yml/badge.svg" alt="Build status"></a>
</p>

<p align="center"><img src="assets/demo.gif" width="860" alt="myPal in use: Improve finds two mistakes in a sentence and Translate turns Indonesian into English"></p>

## What it does

- **Checks as you write** (macOS). Mistakes get an underline in the app you are typing in. Click one to fix it.
- **Improves your sentences** with rewrites in four tones, and suggests stronger words.
- **Translates**, like a small built-in translator.
- **Remembers your mistakes**, groups them into patterns, and builds practice from them.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/mistakes-mypal.png" alt="Mistakes view with recurring patterns and examples"><br><b>Mistakes.</b> Your patterns, with examples and a trend.</td>
    <td width="50%"><img src="assets/screenshots/improve.png" alt="Improve view with two corrections and their explanations"><br><b>Improve.</b> Explanations and rewrites.</td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/screenshots/translate.png" alt="Translate view turning Indonesian into English"><br><b>Translate.</b> Detects the language.</td>
    <td width="50%"><img src="assets/screenshots/goals.png" alt="Goals view with a goal and its patterns"><br><b>Goals.</b> Spaced practice from your own mistakes.</td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/screenshots/settings.png" alt="Settings, AI model: provider and model for chat and embeddings"><br><b>Any AI provider.</b></td>
    <td width="50%"><img src="assets/screenshots/mistakes-dark.png" alt="The Mistakes view in the dark theme"><br><b>Three themes.</b></td>
  </tr>
</table>

The screenshots use demo data.

## Bring your own AI

myPal has no built-in AI and no account. **You need your own API key, or a local model.**

1. Open **Settings › AI model**.
2. Pick a provider for chat: OpenAI, Google Gemini, Anthropic Claude, DeepSeek, OpenRouter, Ollama,
   vLLM, [GaussMeridian](https://github.com/Gaussian-id/gaussmeridian), or any OpenAI-compatible API.
3. Paste your key and save.
4. Pick a provider for embeddings. Claude and DeepSeek have none, so choose another one here.

Ollama and other local models need no key. Keys are stored in the macOS Keychain or the Windows
Credential Manager. **The text you check is sent to the provider you pick**, under its privacy terms.
Password fields and the apps listed in Settings are never read.

## Install

- **macOS:** open `myPal.dmg` and drag `myPal.app` to Applications.
- **Windows:** run `myPal-setup.exe`. It installs for the current user, with no administrator rights.

**The installers are not signed yet**, so your system warns you the first time:

- macOS: open myPal once, then go to System Settings › Privacy and Security and click
  **Open Anyway**.
- Windows: on "Windows protected your PC", click **More info**, then **Run anyway**.

On macOS, allow **Accessibility** when asked, so myPal can see the text field you type in.

A short tutorial opens on first start. Click **?** at the top right to see it again.

Everything else is included: myPal stores your data with
[ChironDB](https://github.com/Gaussian-id/ChironDB), which ships inside the installer. You do not
need Docker.

## Good to know

- **One user per computer.** myPal uses ports 7410 and 7401, shared by all accounts on the machine.
- **Upgrading:** quit myPal, then install over the old version. Your data stays.
- **Your data:** `~/Library/Application Support/mypal` (macOS) or `%APPDATA%\mypal` (Windows).
- **Uninstalling** keeps your data. To remove it too, delete that folder and the `mypal` keys in
  Keychain Access or Credential Manager.
- **Shortcuts (macOS):** ⌃⌥⌘K checks the selected text, ⌃⌥⌘P pauses.
- **Terminals** are ignored by default. Remove Terminal from the list in Settings to check it too.

## Build from source

Needs Rust, Node 20.19+ or 22.12+, `protoc`, and on macOS the Xcode command line tools.

```bash
git clone https://github.com/KevinC76/myPal.git && cd myPal
make dmg                          # macOS installer in target/release/
scripts/package-windows.sh        # Windows installer (Git Bash)
```

For development with Docker (ChironDB and GaussMeridian):

```bash
cp .env.example .env
docker compose up -d              # the first run builds ChironDB: allow 30 minutes or more
make run
```

GaussMeridian answers with a mock ("demo mode") until you give it a model: set `GEMINI_API_KEY` in
`.env`, or point it at a local model with `scripts/local-llm/run.sh`.

> **Warning:** GaussMeridian 3.0.0 writes the Gemini key into its container logs, inside request
> URLs. Remove every `key=` value before you share a log.

Tests: `cargo test`, `make ui-e2e`, `scripts/smoke.sh`.

## License

myPal is [MIT](LICENSE). The bundled ChironDB is a separate program under AGPL-3.0; see
[third_party/chirondb](third_party/chirondb/SOURCE.md) for its license and source.
