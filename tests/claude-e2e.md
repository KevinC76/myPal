You are the acceptance tester for myPal, a writing assistant built on GaussMeridian (LLM gateway)
and ChironDB (database). Test every feature below against the running system and report the
result. Do not change any source file. Do not stop the Docker stack.

Environment (already running):
- ChironDB on http://127.0.0.1:7401 and Meridian on http://127.0.0.1:8000 (Docker Compose).
- `target/debug/mypal` is the CLI; every command prints JSON. `target/debug/mypal --help` lists them.
- A headless agent serves the local API on http://127.0.0.1:7420. Every /api call needs the header
  `x-mypal-token: <contents of "$MYPAL_HOME/api-token">`. Routes: GET /api/status, /api/agent,
  /api/mistakes, /api/patterns, /api/patterns/{id}/examples, /api/goals, /api/goals/{id}/progress,
  /api/config, /api/export; POST /api/check {text}, /api/suggest {text}, /api/words {text},
  /api/record {span,app,outcome},
  /api/patterns/{id}/suppress {on}, /api/improve {text,tone}, /api/translate {text,to,formality},
  /api/alternatives {phrase,translation,to}, /api/goals {text,lang,target_date},
  /api/goals/{id}/drills {n}, /api/drills/{id}/answer {response}, /api/delete {kind,...},
  /api/import <export json>; PUT /api/config {setting: value}.
- `scripts/smoke.sh` tests the stack; `scripts/agent-e2e.sh` tests the background agent in TextEdit
  (underline, pal badge, card, Accept, Dismiss, Improve) and `node tests/browser-e2e.mjs` in Google
  Chrome, both through Accessibility. Without the Accessibility permission they cannot run: report
  their criteria as not exercised, never as PASS.
- The LLM sits behind Meridian (a small local model, or Gemini when `GEMINI_API_KEY` is set; say
  which in the report), so wording varies; judge behaviour, not exact text.

Features and what to verify (acceptance criteria from docs/requirements.md):
- F8 stack: smoke test passes; `mypal init` is idempotent; `mypal status` shows `chirondb.ok` and
  `llm.ok`, `llm_key` true, embed_dim > 0 and demo_mode false; the API rejects a request without the token
  (401) and a non-loopback Host header (403).
- F1 check: `mypal check` on an English and an Indonesian sentence with mistakes returns spans
  whose offset/length (UTF-16) point at `original` inside the text; a correct sentence returns no
  span or very few; run `scripts/agent-e2e.sh` for the in-app part. It covers underline, suggestion
  chip, card, Accept, Dismiss, Improve, Tab through the API, a real Tab key and a clearer-sentence
  suggestion accepted with Tab. It must end with 0 failed, except the steps that rely on a pattern
  the user marked "not a mistake", which its NOTE line names: report those as PARTIAL with the note.
- F1 in browsers: `node tests/browser-e2e.mjs` drives the agent in a Chrome window, in a textarea and
  in a rich-text editor: underline under the word, Accept, Tab, caret. It must end with 0 failed.
- F1 sentence suggestions: `mypal suggest` on a wordy sentence of 8+ words returns a shorter
  sentence with the same meaning and language (English and Indonesian), and on a clear sentence
  returns null; `POST /api/suggest` agrees with the CLI.
- F1 pal badge (F1-AC13), in the browser and agent e2e runs: `GET /api/agent` has `badge`
  (`{count, rect}` while the focused field has suggestions, null at 0) and `card_list` (chip texts
  of the listed suggestions while the list is open); `POST /api/agent/act {"action":"badge"}` opens
  the list and `{"action":"pick","index":i}` accepts entry i. `node tests/browser-e2e.mjs` covers the
  count, the place at the textarea's top right, the list, a pick, focus kept, a window move,
  scrolling, hidden at 0 and hidden when focus leaves the field; better-word marks there must not
  be stored (`mypal mistakes --limit 1` unchanged), and with `suggest_words` off no word mark
  appears (the test restores the setting).
- F1 better words (F1-AC12): `mypal words "The new office is very big."` returns
  `{"words": [...]}` with spans of category `word` whose offset/length (UTF-16) point at `original`,
  at most 3 per sentence, none overlapping a mistake span from `mypal check` on the same text, and
  a stronger word in the same language with a one-line why (also on an Indonesian sentence);
  `mypal words ""` returns `{"words": []}`; `POST /api/words {text}` agrees with the CLI;
  `mypal words` records nothing (`mypal mistakes --limit 1` is unchanged). `suggest_words` is on
  by default and `mypal config set suggest_words false` persists (restore it after).
- F8 embeddings change (F8-AC10). Never against the ChironDB on 7401. Start a throwaway one:
  `docker run -d --name mypal-qa-chirondb -p 127.0.0.1:7403:7401 -e CHIRONDB_ALLOW_INSECURE_NON_LOOPBACK=true kevinchiputra/chirondb:0.7.5`,
  and use a new `MYPAL_HOME=$(mktemp -d)` with `mypal config set chirondb_url http://127.0.0.1:7403`
  for every command of this item. (a) `mypal init`, then `mypal check "She go home." --record accepted`;
  a second `mypal init` reports `reembedded: 0`. (b) Recreate `mypal_patterns` at size 3
  (`DELETE http://127.0.0.1:7403/v1/collections/mypal_patterns`, then `POST /v1/collections`
  `{"name":"mypal_patterns","vector_dim":3,"metric":"cosine","shards":1,"replicas":1}`); `mypal init`
  succeeds with `reembedded` 1, `GET /v1/collections` shows both collections at the real size, and
  `mypal mistakes` and `mypal patterns` still list the mistake and its pattern. (c) `mypal config set
  embed_model <another model id>` and `mypal config set embed_provider custom` with `embed_url`
  pointing at the same embeddings server (or keep the model and change only `embed_url`): `mypal
  init` re-embeds again. Remove the container and its home after.
- F7 AI provider (F7-AC8 to AC12): `GET /api/providers` lists the nine presets with `key_set` and no
  key; `mypal config set embed_provider deepseek` and `chat_provider nope` are refused;
  `GET /api/models?provider=meridian&url=` returns `ids`; `GET /api/languages` returns 70 codes;
  `node tests/ui-e2e.mjs` steps "settings: languages…" and "settings: AI model…" pass.
- F9 brand v2 and layout: `node tests/ui-e2e.mjs` steps "brand" (every text at least 4.5:1 in light
  and dark, focus ring at least 3:1, the four anchors `#FBEBDA #F8BED7 #C092AD #92745B` in
  `app/src/styles/tokens.css`, no colour literal elsewhere in `app/src`), "shell" (Settings is the
  last sidebar item at the bottom, last in the narrow bar, no gear, the status tag links to
  Settings) and the Settings steps (one item per row, the stronger-words toggle persists) pass.
  F9-AC6: `cargo test overlay_colours_match_tokens` passes; the overlay's look on screen (canvas chip,
  pink badge, mauve better-word underline, red and blue unchanged) needs a screenshot from the
  browser or agent e2e run, else report it as not exercised.
- F2 memory: `mypal check --record accepted` stores mistakes; `mypal mistakes` shows them with
  lang, category, sentence, outcome and a pattern id; similar mistakes share a pattern.
- F2 offline: set chirondb_url to an unused port with `mypal config set`, record a mistake (it is
  queued: `mypal status` shows queued > 0), restore the URL, `mypal flush` delivers it
  exactly once (count the rows, also after several `mypal flush` one after another). Always
  restore chirondb_url to http://127.0.0.1:7401 afterwards.
- F3 common mistakes: `mypal patterns` ranks by count with trend and own examples; filters --days,
  --lang, --category work; `mypal examples <id>` returns correct-usage sentences (source own or
  generated); `mypal suppress <id>` hides the pattern and stops it being flagged, `--undo` restores;
  `mypal master <id>` checks a pattern off (`patterns` shows `mastered` set), `--undo` clears it, and
  an unknown id is refused (exit 1, API 400). Restore every pattern you change.
- F4 improve: `mypal improve` returns 2 to 3 rewrites for each tone (neutral, formal, casual,
  concise) and alternatives for a single word; an invalid tone is rejected.
- F5 translate: Indonesian to English and English to Indonesian; formal vs informal register
  differs where the language has one (Indonesian Anda vs kamu); a less common target such as `sw`
  or `su` is accepted and `xx` is refused; `mypal alternatives` gives other
  wordings for a word of a translation.
- F6 goals: `mypal goal add` attaches relevant patterns; `goal drill` returns drills built from
  the user's own mistakes; a right and a wrong `goal answer` are graded and the right one moves the
  next review out; `goal progress` shows drill counts and the real-world 14-day trend.
- F7 settings and data: `mypal config set` changes and persists a setting (restore it after);
  `mypal export` then `mypal import` of that file reports 0 new rows (ids exist); delete a single
  mistake with `mypal delete mistake <id>` and confirm it is gone; deleting it again answers 0;
  `mypal delete goal <id>` removes a goal and its drills. Delete every goal and mistake you create. Do NOT run `delete all`.
- API parity: repeat one call per feature through the agent API with curl.
- Test suites (each must end with 0 failed): `cargo test --workspace` (unit and property tests),
  `scripts/diff-test.py` (CLI vs API differential, export/import round trip, shared input
  validation) and `node tests/ui-e2e.mjs` (every view of the app in headless Chrome). Run them one
  at a time, not in parallel with other tests.

Output: a Markdown report and nothing else. Start with a one-line verdict, then a table with
columns Feature | Criterion | Result (PASS/FAIL/PARTIAL) | Evidence (the command and the key part
of its output). After the table, list every FAIL or PARTIAL with what you observed. Be strict:
a criterion you could not exercise is not a PASS.
