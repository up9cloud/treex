# `make dev` is the npm-run-dev equivalent: the TUI on this repo. `make dev2`
# adds the web view. Everything else is a parameter.
#
#   make dev                              TUI only
#   make dev2                             TUI + web on 0.0.0.0:11711, reachable from other devices
#   make dev WEB=1                        TUI + web on 127.0.0.1:11711
#   make dev DIR=~/src                    somewhere else
#   make dev2 TUI=0                       headless
#   make dev WATCH=0 PORT=9000

DIR      ?= .
HOST     ?= 127.0.0.1
PORT     ?= 11711
TUI      ?= 1
WEB      ?= 0
WATCH    ?= 1
# Empty means the default features, which is what a stock install gets.
FEATURES ?=
CARGO    ?= cargo

ARGS := $(DIR)
ifeq ($(WEB),1)
  ARGS += --web $(HOST):$(PORT)
endif
ifeq ($(TUI),0)
  ARGS += --no-tui
endif
ifeq ($(WATCH),0)
  ARGS += --no-watch
endif

.PHONY: help dev dev2 print watch tools hooks gate spec limits deps browser-test iphone-test test page-test names windows fmt check-all doc release install clean

help:
	@grep -E '^[a-z][a-z0-9-]*:.*## ' $(MAKEFILE_LIST) | sed 's/:.*## /\t/' | expand -t14
	@echo
	@echo "make dev parameters (current values):"
	@echo "  DIR=$(DIR)  HOST=$(HOST)  PORT=$(PORT)"
	@echo "  TUI=$(TUI)  WEB=$(WEB)  WATCH=$(WATCH)"
	@echo "  FEATURES=$(FEATURES)   (empty means the default features)"
	@echo
	@echo "HOST=127.0.0.1 means the web view is unreachable from other machines."
	@echo "To read the tree from a phone or over a VPN:"
	@echo "  make dev2"

dev: ## Run treex: TUI only by default, see parameters below
	$(CARGO) run $(FEATURES) -- $(ARGS)

dev2: ## dev plus the web view, bound to 0.0.0.0 so a phone or a VPN client can reach it
	@$(MAKE) dev WEB=1 HOST=0.0.0.0

print: ## Print the tree and exit
	$(CARGO) run $(FEATURES) -- --print -L 3 $(DIR)

watch: ## Rebuild and relaunch on change (cargo install bacon)
	bacon run -- $(FEATURES) -- $(ARGS)

tools: ## Install the checkers `make gate` needs into .tools/
	tool/install-tools.sh

hooks: tools ## Run the gate on every commit of this checkout
	git config core.hooksPath tool/hooks

gate: ## Every quick check, all at once: what the commit hook and CI run
	node tool/gate.mjs

spec: ## Every requirement of docs/spec, and how it is checked
	node tool/spec.mjs

limits: ## Speed, memory and size against the best so far (Linux)
	node tool/limits.mjs

deps: ## Known vulnerabilities and licenses of the dependencies
	.tools/cargo-deny check

test: ## Run every test
	$(CARGO) test --all-features

page-test: ## Drive the real web page against a real server (needs node)
	$(CARGO) build --all-features --quiet
	node tool/page-test.mjs

browser-test: ## The page in Chromium and on a phone's screen, with an accessibility check (Linux, macOS)
	npm install --no-save --no-audit --no-fund playwright@1.61.0 @axe-core/playwright@4.14.1
	npx playwright install chromium webkit
	$(CARGO) build --all-features --quiet
	node tool/browser-test.mjs

iphone-test: ## A video in Safari in the iPhone simulator (a Mac with Xcode)
	$(CARGO) build --all-features --quiet
	node tool/iphone-test.mjs

names: ## Check every path can be checked out on Windows
	node tool/check-filenames.mjs

windows: ## Type-check for Windows without leaving this machine
	rustup target add x86_64-pc-windows-msvc
	$(CARGO) check --all-features --all-targets --target x86_64-pc-windows-msvc

# Every feature is advertised as optional, so each has to build alone.
check-all: ## Build each feature combination, as CI does
	@for f in "" tui web watch tui,web tui,watch web,watch tui,web,watch; do \
		printf '%-16s ' "[$$f]"; \
		if RUSTFLAGS="-D warnings" $(CARGO) check --no-default-features --features "$$f" --quiet 2>/dev/null; \
			then echo OK; else echo FAIL; fi; \
	done

doc: ## Build and open the library documentation
	$(CARGO) doc --all-features --no-deps --open

release: ## Optimized build
	$(CARGO) build --release --all-features

install: ## Install from this checkout
	$(CARGO) install --path . --all-features

clean:
	$(CARGO) clean
