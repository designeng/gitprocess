.DEFAULT_GOAL := help

VERSION := $(shell node -p "require('./src-tauri/tauri.conf.json').version")
TAG     := v$(VERSION)
DMG_DIR := target/release/bundle/dmg

.PHONY: help deps dev desktop serve build check install release version check-publish publish clean

help: ## List commands
	@awk -F':.*## ' '/^[a-z-]+:.*## / {printf "  make %-10s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

# --- dependencies ------------------------------------------------------------

node_modules: package.json package-lock.json
	npm install
	@touch $@

frontend/node_modules: frontend/package.json frontend/package-lock.json
	npm --prefix frontend install
	@touch $@

deps: node_modules frontend/node_modules ## Install npm dependencies

# --- run ---------------------------------------------------------------------

dev: deps ## Dev mode in the browser (backend :7878 + Vite :5317)
	./scripts/dev.sh

desktop: deps ## Dev mode in a Tauri window
	./scripts/desktop-dev.sh

serve: build ## Production build in the browser (everything on :7878)
	GITPROCESS_ROOT="$(CURDIR)" cargo run --release -p gitprocess --bin gitprocess

# --- build and checks --------------------------------------------------------

build: frontend/node_modules ## Build the frontend and the backend binary
	npm --prefix frontend run build
	cargo build --release -p gitprocess

check: build ## Typecheck, clippy and tests
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace

install: deps ## Build gitprocess.app and install it to /Applications
	npm run desktop:install

# --- release -----------------------------------------------------------------

# CI=true: the dmg is built without scripting Finder, so no Automation permission is needed.
release: deps ## Build the .app and .dmg for the current version
	CI=true npx tauri build --bundles app,dmg
	@ls -lh $(DMG_DIR)/gitprocess_$(VERSION)_*.dmg

version: ## Bump the version: make version V=0.2.0
	@echo "$(V)" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$$' || { echo "usage: make version V=X.Y.Z"; exit 1; }
	sed -i '' -E 's/^( *"version": )"[^"]*"/\1"$(V)"/' src-tauri/tauri.conf.json
	sed -i '' -E 's/^version = "[^"]*"/version = "$(V)"/' backend/Cargo.toml src-tauri/Cargo.toml
	npm --prefix frontend version $(V) --no-git-tag-version --allow-same-version
	cargo update --workspace

check-publish:
	@command -v gh >/dev/null || { echo "gh not found: brew install gh && gh auth login"; exit 1; }
	@test -z "$$(git status --porcelain)" || { echo "there are uncommitted changes"; exit 1; }
	@git fetch --quiet origin main
	@test "$$(git rev-parse HEAD)" = "$$(git rev-parse origin/main)" || { echo "HEAD does not match origin/main: push or pull first"; exit 1; }
	@! git ls-remote --exit-code --tags origin "refs/tags/$(TAG)" >/dev/null || { echo "tag $(TAG) already exists: bump the version (make version V=X.Y.Z)"; exit 1; }

publish: check-publish release ## Publish a GitHub Release (tag vX.Y.Z + .dmg)
	gh release create $(TAG) $(DMG_DIR)/gitprocess_$(VERSION)_*.dmg --target "$$(git rev-parse HEAD)" --title "gitprocess $(VERSION)" --generate-notes

clean: ## Remove build artifacts
	cargo clean
	rm -rf frontend/dist
