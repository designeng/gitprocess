.DEFAULT_GOAL := help

VERSION := $(shell node -p "require('./src-tauri/tauri.conf.json').version")
TAG     := v$(VERSION)
DMG_DIR := target/release/bundle/dmg

# Version part that `make release` increments: patch, minor or major. V=X.Y.Z overrides it.
BUMP ?= patch
NEXT_VERSION = $(or $(V),$(shell node -p "const v = '$(VERSION)'.split('.').map(Number), i = ['major', 'minor', 'patch'].indexOf('$(BUMP)'); i < 0 ? '' : v.map((n, j) => j < i ? n : j === i ? n + 1 : 0).join('.')"))

.PHONY: help deps dev desktop serve build check install bundle release version check-publish publish clean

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
	@echo "Installed gitprocess $$(defaults read /Applications/gitprocess.app/Contents/Info CFBundleShortVersionString) to /Applications"

# --- release -----------------------------------------------------------------

release: deps ## Bump the version and build: make release [BUMP=minor | V=X.Y.Z]
	$(MAKE) version V=$(NEXT_VERSION)
	@echo "Version: $(VERSION) → $(NEXT_VERSION)"
	$(MAKE) bundle
	@echo "Version: $(VERSION) → $(NEXT_VERSION)"

# CI=true: the dmg is built without scripting Finder, so no Automation permission is needed.
bundle: deps ## Build the .app and .dmg without changing the version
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

publish: check-publish bundle ## Publish a GitHub Release (tag vX.Y.Z + .dmg)
	gh release create $(TAG) $(DMG_DIR)/gitprocess_$(VERSION)_*.dmg --target "$$(git rev-parse HEAD)" --title "gitprocess $(VERSION)" --generate-notes

clean: ## Remove build artifacts
	cargo clean
	rm -rf frontend/dist
