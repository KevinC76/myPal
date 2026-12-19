# myPal: `docker compose up -d` starts ChironDB + Meridian; `make run` builds and starts the rest.
.PHONY: run build app bundle dmg agent test e2e diff ui-e2e browser-e2e claude-test

build:
	cargo build -p mypal-core -p mypal-agent -p mypal-app

app:
	npm --prefix app ci
	npm --prefix app run build

# First run creates the Meridian account/key (Keychain) and the ChironDB schema; later runs only check.
run: build app
	target/debug/mypal init
	target/debug/mypal-app

# myPal.app with the agent and the UI it serves inside (debug, ad-hoc signed). Copied in after
# `tauri build` rather than declared as externalBin/resources, so a plain `cargo build` on a fresh
# clone never needs them to exist first.
APP := target/debug/bundle/macos/myPal.app
bundle: build app
	cd app && npx tauri build --debug --bundles app
	cp target/debug/mypal-agent $(APP)/Contents/MacOS/
	rm -rf $(APP)/Contents/Resources/dist && cp -R app/dist $(APP)/Contents/Resources/dist
	codesign --force --deep --sign - $(APP)

# Release myPal.app with the agent, the bundled ChironDB (scripts/build-chirondb.sh) and the UI
# inside, ad-hoc signed, in target/release/myPal.dmg. Copied in after `tauri build`, as above.
REL := target/release/bundle/macos/myPal.app
dmg: app
	cargo build --release -p mypal-agent -p mypal-app
	scripts/build-chirondb.sh
	cd app && npx tauri build --bundles app
	cp target/release/mypal-agent target/chirondb/bin/chirondb $(REL)/Contents/MacOS/
	rm -rf $(REL)/Contents/Resources/dist && cp -R app/dist $(REL)/Contents/Resources/dist
	cp -R LICENSE third_party $(REL)/Contents/Resources/
	codesign --force --deep --sign - $(REL)
	# The window then shows myPal next to an Applications shortcut to drag it onto.
	rm -rf target/dmg && mkdir -p target/dmg && ditto $(REL) target/dmg/myPal.app && ln -s /Applications target/dmg/Applications
	hdiutil create -volname myPal -srcfolder target/dmg -ov -format UDZO target/release/myPal.dmg

agent: build app
	target/debug/mypal-agent

test:
	cargo test
	scripts/smoke.sh

# CLI vs local API on the same data and input; export/import round trip.
diff: build
	scripts/diff-test.py

# Every view of the app in headless Chrome against the real agent and stack.
ui-e2e: build app
	node tests/ui-e2e.mjs

browser-e2e: build
	node tests/browser-e2e.mjs

# Agent against TextEdit (needs Accessibility for the terminal).
e2e: build
	scripts/agent-e2e.sh

# Every feature exercised by Claude Code in headless mode; report in tests/results/.
claude-test: build app
	scripts/claude-test.sh
