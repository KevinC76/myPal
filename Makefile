# myPal: `docker compose up -d` starts ChironDB + Meridian; `make run` builds and starts the rest.
.PHONY: run build app agent test e2e claude-test

build:
	cargo build -p mypal-core -p mypal-agent -p mypal-app

app:
	npm --prefix app ci
	npm --prefix app run build

# First run creates the Meridian account/key (Keychain) and the ChironDB schema; later runs only check.
run: build app
	target/debug/mypal init
	target/debug/mypal-app

agent: build app
	target/debug/mypal-agent

test:
	cargo test
	scripts/smoke.sh

# Agent against TextEdit (needs Accessibility for the terminal).
e2e: build
	scripts/agent-e2e.sh

# Every feature exercised by Claude Code in headless mode; report in tests/results/.
claude-test: build app
	scripts/claude-test.sh
