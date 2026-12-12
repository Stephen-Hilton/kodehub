# Kodehub v0.1. Everything runs on Kubernetes (Kind on a laptop, spec §3); local state (build
# cache, renders, secrets) lives under ./.kode.
SHELL := /bin/bash
export KODEHUB_HOME ?= $(CURDIR)/.kode
# ArangoDB in the Kind cluster (NodePort 30529 → host 127.0.0.1:18529)
export KODEHUB_ARANGO_URL ?= http://127.0.0.1:18529
export KODEHUB_ARANGO_PASSWORD ?= kodehub
export KODEHUB_DB ?= kodehub
# Optional: a file of env vars (e.g. DEV#_TOKEN for headless agents). Only its *path* is passed to
# the server; scripts/claude-as.sh sources it in its own short-lived process, so the server never
# holds a token. Set KODEHUB_ENV_FILE in a git-ignored local.mk.
-include local.mk
export KODEHUB_ENV_FILE ?=

.PHONY: help db db-down build dev ui-build desktop desktop-build seed check fmt lint terms packaging layers no-llm mcp-drift test test-unit test-integration test-gateway test-forward app-check ui-test live-test live-agent-test clean kind-up kind-down images deploy k8s-smoke seaweed-check k8s-check up fresh-up live-before live-after sweep-test-dbs

help:
	@echo "make up       the core in Kind (API, MCP and the web application through core-gateway on http://127.0.0.1:17878)"
	@echo "make dev      ArangoDB in Kind + kodehub-server on the host (fast dev loop)"
	@echo "make fresh-up  prove 'make up' from nothing in a second, throwaway Kind cluster (the hub in use is not touched)"
	@echo "make kind-down  delete the Kind cluster"
	@echo "make seed     import examples/auth-poc (server must be running)"
	@echo "make desktop  Tauri desktop app (with make dev running)"
	@echo "make live-test  live agent tests on the Claude Code backend (DEV#_TOKEN by name)"
	@echo "make live-agent-test  one real agent wrapped by the CLI (KODEHUB_LIVE_AGENT_COMMAND, default: clauded 2)"
	@echo "make check    fmt, clippy -D warnings, retired-terms, packaging, layer, no-LLM and MCP drift checks, unit + integration"
	@echo "              tests (the server's again through the gateway, and through a forwarding gateway), UI typecheck/unit"
	@echo "              + Playwright e2e, the cluster check"
	@echo "make ui-test  Playwright end-to-end tests of the desktop UI (web build)"

# ArangoDB in the Kind cluster (creates the cluster on first use)
db kind-up:
	@scripts/k8s.sh db

db-down kind-down:
	scripts/k8s.sh down

# Build the core-* and hosted-* images (deploy/README.md lists them) and load them into Kind
images:
	scripts/k8s.sh images

# Deploy the core layer (deploy/k8s/core/, and nothing else) into Kind and wait for it
deploy:
	scripts/k8s.sh deploy

k8s-smoke:
	scripts/k8s.sh smoke

# The storage service against SeaweedFS (the object store in the cluster), speaking S3
seaweed-check:
	scripts/k8s.sh seaweed-check

# The cluster path end to end: images, deploy, smoke test (gateway, layers, a full run), S3
k8s-check: images deploy k8s-smoke seaweed-check

# The core in Kind
up: k8s-check
	@echo "Kodehub: http://127.0.0.1:$${KODEHUB_HUB_PORT:-17878}"

# `make up` from nothing, in a second throwaway Kind cluster on its own ports, so the hub in
# use is never deleted (plan S10 criterion 1, D-130). Slow: every image is loaded again.
fresh-up:
	scripts/fresh-up.sh

# The hub in use is left as it was by the checks: its users, projects and databases are listed
# before and compared after (plan S10 criterion 4)
live-before:
	@scripts/check-live-hub.sh before

live-after:
	@scripts/check-live-hub.sh after

# Drop the test databases (lt_*, kodehub_e2e_*) a failed or interrupted test run left behind.
sweep-test-dbs:
	@scripts/check-live-hub.sh sweep

build:
	cargo build --bins

dev: db build ui-build
	@mkdir -p $(KODEHUB_HOME)
	@echo "Kodehub UI: http://127.0.0.1:7878  (desktop app: make desktop)"
	./target/debug/kodehub-server --static-dir app/dist

ui-build:
	@if [ -d app/node_modules ]; then cd app && npm run --silent build >/dev/null; fi

# Tauri desktop shell (expects `make dev` running in another terminal)
desktop:
	cd app && npx tauri dev

# Build the desktop app bundle (app/src-tauri/target/release/bundle/macos/Kodehub.app)
desktop-build:
	cd app && npx tauri build --bundles app

seed: build
	./target/debug/kodehub seed examples/auth-poc

fmt:
	cargo fmt --all -- --check

lint:
	cargo clippy --workspace --all-targets -- -D warnings

test-unit:
	cargo test --workspace --lib --bins

test-integration: db build
	cargo test --workspace --test '*'

# The server's integration tests once more with every call going through core-gateway to an
# orchestrator that serves only the gateway (build spec O-5: same results as before)
test-gateway: db build
	KODEHUB_TEST_VIA_GATEWAY=1 cargo test -p kodehub-server --test '*'

# The server's API suites a third time, through a second gateway in forward mode in front of
# the hub's own gateway: a customer's cluster in front of a hosted core (build spec O-5:
# "it accepts the same calls and returns the same results either way")
test-forward: db build
	KODEHUB_TEST_VIA_FORWARD=1 cargo test -p kodehub-server --test '*'

test: test-unit test-integration test-gateway test-forward

app-check:
	@if [ -d app/node_modules ]; then cd app && npm run --silent typecheck && npm run --silent test:unit; else echo "app/node_modules missing: run 'cd app && npm install'"; exit 1; fi

# Retired terms must not come back (build spec Part B; docs/decisions.md D-081)
terms:
	scripts/check-terms.sh

# Names, labels and layer directories of images and workloads (build spec A7: P-1, P-3)
packaging:
	scripts/check-packaging.sh

# Core code never depends on hosted code (build spec A7: P-4)
layers:
	scripts/check-layers.sh

# The hub itself never calls a generative model (build spec A2, O-3): no core crate depends
# on a crate that does, and no hub source names a model endpoint
no-llm:
	scripts/check-no-llm.sh

# The CLI's local MCP endpoint and the gateway's MCP service offer the same tools, with the
# same parameters and results, as recorded in docs/mcp-contract.json (build spec C-29)
mcp-drift: build
	scripts/check-mcp-drift.sh

check: live-before fmt lint terms packaging layers no-llm mcp-drift test app-check ui-test k8s-check live-after
	@echo "make check: all green"

# Live tests with real Claude Code agents (subscription token chosen by env var NAME).
live-test: db build
	KODEHUB_LIVE_TOKEN_ENV=$${KODEHUB_LIVE_TOKEN_ENV:-DEV1_TOKEN} KODEHUB_LIVE_DEMO=1 cargo test -p kodehub-server --test m4_claude_mcp --test m5_live_claude_code -- --nocapture

# One real agent started through the CLI with the developer's own shell command (a shell
# function such as `clauded 2` works: the command runs in the interactive shell). Not part
# of `make check`: it needs a signed-in agent harness on this machine.
live-agent-test: db build
	KODEHUB_LIVE_AGENT_COMMAND="$${KODEHUB_LIVE_AGENT_COMMAND:-clauded 2}" cargo test -p kodehub-server --test s6_cli a_real_agent -- --nocapture

ui-test: db build
	@# the browser build must match the installed Playwright (no-op when it is already there)
	cd app && npx playwright install chromium >/dev/null
	cd app && npx playwright test

clean:
	cargo clean
