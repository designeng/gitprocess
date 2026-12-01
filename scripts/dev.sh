#!/usr/bin/env bash
# Dev mode: Rust backend (auto-relaunched after "Restart backend") + Vite with HMR.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export GITPROCESS_ROOT="$ROOT"
cd "$ROOT"

command -v claude >/dev/null || { echo "claude CLI not found: npm i -g @anthropic-ai/claude-code"; exit 1; }
command -v gh >/dev/null || { echo "gh not found: brew install gh && gh auth login"; exit 1; }
[ -d frontend/node_modules ] || (cd frontend && npm install)

backend_loop() {
  while true; do
    set +e
    cargo run --quiet -p gitprocess --bin gitprocess
    code=$?
    set -e
    if [ "$code" -eq 75 ]; then
      echo "↻ rebuilding backend…"
    elif [ "$code" -ne 0 ]; then
      # Build failed or crash: wait a bit and retry, so a bad self-edit can be fixed.
      echo "backend exited with $code — retrying in 3s (fix the code and it will pick it up)"
      sleep 3
    else
      break
    fi
  done
}

backend_loop &
BACK=$!
trap 'kill $BACK 2>/dev/null; pkill -P $BACK 2>/dev/null; exit' INT TERM EXIT

(sleep 3 && open "http://localhost:${GITPROCESS_UI_PORT:-5317}") &
cd frontend && npx vite
