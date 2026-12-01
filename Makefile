.DEFAULT_GOAL := help

VERSION := $(shell node -p "require('./src-tauri/tauri.conf.json').version")
TAG     := v$(VERSION)
DMG_DIR := target/release/bundle/dmg

.PHONY: help deps dev desktop serve build check install release version check-publish publish clean

help: ## Список команд
	@awk -F':.*## ' '/^[a-z-]+:.*## / {printf "  make %-10s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

# --- зависимости --------------------------------------------------------------

node_modules: package.json package-lock.json
	npm install
	@touch $@

frontend/node_modules: frontend/package.json frontend/package-lock.json
	npm --prefix frontend install
	@touch $@

deps: node_modules frontend/node_modules ## Установить npm-зависимости

# --- запуск -------------------------------------------------------------------

dev: deps ## Режим разработки в браузере (backend :7878 + Vite :5317)
	./scripts/dev.sh

desktop: deps ## Режим разработки в окне Tauri
	./scripts/desktop-dev.sh

serve: build ## Продакшен-сборка в браузере (всё на :7878)
	GITPROCESS_ROOT="$(CURDIR)" cargo run --release -p gitprocess --bin gitprocess

# --- сборка и проверки --------------------------------------------------------

build: frontend/node_modules ## Собрать фронтенд и backend-бинарник
	npm --prefix frontend run build
	cargo build --release -p gitprocess

check: build ## Typecheck, clippy и тесты
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace

install: deps ## Собрать gitprocess.app и положить в /Applications
	npm run desktop:install

# --- релиз --------------------------------------------------------------------

# CI=true: dmg собирается без управления Finder, разрешение Automation не нужно.
release: deps ## Собрать .app и .dmg текущей версии
	CI=true npx tauri build --bundles app,dmg
	@ls -lh $(DMG_DIR)/gitprocess_$(VERSION)_*.dmg

version: ## Сменить версию: make version V=0.2.0
	@echo "$(V)" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$$' || { echo "usage: make version V=X.Y.Z"; exit 1; }
	sed -i '' -E 's/^( *"version": )"[^"]*"/\1"$(V)"/' src-tauri/tauri.conf.json
	sed -i '' -E 's/^version = "[^"]*"/version = "$(V)"/' backend/Cargo.toml src-tauri/Cargo.toml
	npm --prefix frontend version $(V) --no-git-tag-version --allow-same-version
	cargo update --workspace

check-publish:
	@command -v gh >/dev/null || { echo "gh not found: brew install gh && gh auth login"; exit 1; }
	@test -z "$$(git status --porcelain)" || { echo "есть незакоммиченные изменения"; exit 1; }
	@git fetch --quiet origin main
	@test "$$(git rev-parse HEAD)" = "$$(git rev-parse origin/main)" || { echo "HEAD не совпадает с origin/main: сделайте push или pull"; exit 1; }
	@! git ls-remote --exit-code --tags origin "refs/tags/$(TAG)" >/dev/null || { echo "тег $(TAG) уже есть: поднимите версию (make version V=X.Y.Z)"; exit 1; }

publish: check-publish release ## Опубликовать GitHub Release (тег vX.Y.Z + .dmg)
	gh release create $(TAG) $(DMG_DIR)/gitprocess_$(VERSION)_*.dmg --target "$$(git rev-parse HEAD)" --title "gitprocess $(VERSION)" --generate-notes

clean: ## Удалить результаты сборки
	cargo clean
	rm -rf frontend/dist
