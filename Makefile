.PHONY: help build test clean run install

CARGO ?= cargo
PREFIX ?= $(HOME)/.local
BINDIR ?= $(PREFIX)/bin
BINARY := deep-research

help: ## Show available targets
	@grep -E '^[a-zA-Z0-9_.-]+:.*##' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*## "}; {printf "  %-12s %s\n", $$1, $$2}'

build: ## Build release binary
	$(CARGO) build --release

install: build ## Build release and install to ~/.local/bin
	install -Dm755 target/release/$(BINARY) $(BINDIR)/$(BINARY)

test: ## Run unit tests
	$(CARGO) test

clean: ## Remove build artifacts
	$(CARGO) clean

run: ## Run a query (usage: make run QUESTION="your question")
	$(CARGO) run -- query "$(QUESTION)"

search: ## Start standalone SearXNG (Esc or Ctrl+C to stop)
	$(CARGO) run -- search
