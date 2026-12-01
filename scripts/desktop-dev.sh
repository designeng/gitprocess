#!/usr/bin/env bash
# Desktop dev mode: Tauri window + Vite HMR. The backend runs inside the app.
# "Restart backend" in the UI exits with 75 → this loop rebuilds and relaunches.
# --no-watch: the agent edits backend code mid-run; rebuild only when you ask for it.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

command -v claude >/dev/null || { echo "claude CLI not found: npm i -g @anthropic-ai/claude-code"; exit 1; }
command -v gh >/dev/null || { echo "gh not found: brew install gh && gh auth login"; exit 1; }
[ -d node_modules ] || npm install
[ -d frontend/node_modules ] || npm --prefix frontend install
# tauri-build checks that bundled resources exist even in dev.
[ -d frontend/dist ] || npm --prefix frontend run build

while true; do
  npx tauri dev --no-watch "$@"
  code=$?
  if [ "$code" -eq 75 ]; then
    echo "↻ rebuilding gitprocess…"
  elif [ "$code" -ne 0 ]; then
    echo "tauri dev exited with $code — fix the build, then press Enter to retry (Ctrl-C to quit)"
    read -r
  else
    break
  fi
done
