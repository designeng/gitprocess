# gitprocess

A personal tool for visual PR review and a self-modifying app. Inspired by a segment of a video (28:10–34:50).
Backend in Rust (axum), frontend in TypeScript (React + Vite + elkjs). Claude Code CLI acts as the agent. Platform: macOS.

```
┌ Sidebar ──┬ Checklist ─┬──────── Diagram (ELK) ────────┬ Chat ─────────┐
│ PR list   │ ✅ Security │  [UI]──▶[backend]──▶[claude]  │ agent stream  │
│ + Review  │ ❌ Tests    │   click box → files → diff    │ ask / modify  │
└───────────┴────────────┴───────────────────────────────┴───────────────┘
```

## Features

- **PR review.** Paste `https://github.com/owner/repo/pull/123` or `owner/repo#123`. The backend makes a blobless clone
  in `~/.gitprocess/repos/` and creates a `git worktree` at the PR head in `~/.gitprocess/worktrees/<id>`. Then
  it starts the agent with the review process from [prompts/review.md](prompts/review.md).
- **A diagram instead of text.** The agent writes `diagram.json`: components, edges and nesting, with the statuses
  `added/modified/removed/proposed` highlighted in color. Clicking a box shows its description and files; clicking a file
  opens its diff against the merge-base. The "Break down into sub-boxes" button asks the agent to detail the box.
- **Model choice.** The select in the Chat panel header (`Default`, `opus`, `sonnet`, `haiku`) sets the agent model for
  this workspace. The choice is stored in `~/.gitprocess/state/<id>/settings.json` (API: `GET/PUT /api/workspaces/{id}/settings`,
  unknown alias → 400) and applies from the next message. Precedence: workspace > `GITPROCESS_MODEL` > CLI model.
- **Local repositories and branches.** Press **📁 Folder…** and choose the repository in the macOS dialog, or paste
  its path (`/path/to/repo` or `~/repo`) into the same field as a PR.
  The **⎇ Git** button in the header opens:
  - *Branches*: ahead/behind relative to the base branch and upstream, date and subject of the last commit. **Open**
    opens the branch in a separate worktree (`detached HEAD`); your working copy is not touched.
    Opening it again moves the worktree to the branch's latest commit.
  - *Worktrees*: list, remove (with changes only via Force), prune.
  - *Stash*: push (including untracked), apply, pop, drop for the current workspace.
  - **Fetch**: `git fetch --all --prune`.

  The app writes nothing of its own into the repository. The × next to a local repository only removes
  it from the list; the files stay.
- **Multiple repositories.** The sidebar groups workspaces by repository. A repository is identified by `origin`,
  so your `owner/repo` checkout, its branches and PRs of that repository land in one group. Without `origin`
  the repository itself (its shared `.git`) is the group. The × on a group, on the second click, removes all its
  workspaces. Worktrees with uncommitted changes and workspaces with a running agent are kept, and the error lists them.
  Your own checkout is only removed from the list. Git operations on one repository run one at a time.
- **Tabs.** Workspaces open in tabs, including from different repositories. A tab's diagram, checklist, chat
  and selected box stay in memory and update in the background. A blue dot on a tab and in the sidebar means
  the agent replied while you were looking elsewhere. Middle-click closes a tab. The set of tabs persists between launches.
- **Repository settings.** The gear on a sidebar group opens that repository's settings: its own checklist,
  extra instructions for the agent, the model and extra allowed tools (for example `Bash(cargo test:*)`).
  An empty field means the app default. Settings are stored in `~/.gitprocess/config/<repo>/`
  (`checklist.json`, `prompt.md`, `settings.json`), not in the repository itself, so a PR cannot change the rules
  of its own review. They remain after the repository is removed from the list. Keep in mind that PRs and other people's branches contain
  other people's code, and a rule like `cargo test` will run it.
- **Agent queue.** At most `GITPROCESS_MAX_AGENTS` agents (3 by default) run at once across all
  repositories. The rest wait in a queue (⏳ on the tab and in the sidebar). Stop removes a task from the queue.
- **Checklist.** Criteria live in [config/checklist.json](config/checklist.json). The agent sets `yes`/`no` and writes a short rationale
  (green and red background), and the verdict is shown at the top. Clicking an item asks the agent to re-evaluate it.
- **Review report and publishing.** `GET /api/workspaces/<id>/report` builds a markdown report from the checklist (verdict
  and table) and the changed diagram boxes with their files. For a PR it can be posted to GitHub as a review
  (comment, approve or request changes) via `gh pr review --body-file -`. The text is passed through stdin.
- **Chat.** The Claude session continues via `--resume`. If a box is selected on the diagram, it is sent to the agent as context.
- **Self-modification.** The "gitprocess (this app)" workspace runs the agent in this app's source code.
  For example, "propose a dark/light theme toggle" adds `proposed` boxes to the diagram, and "implement" writes the code.
  The frontend updates via Vite HMR. After backend changes, press **Restart backend**: `dev.sh` rebuilds and restarts it.

## Running

You need `cargo`, `node`, [`gh`](https://cli.github.com) (`gh auth login`) and `claude` (Claude Code, logged in).
Once: `npm install && npm --prefix frontend install` (the `make` targets do this themselves).

### Make

```sh
make            # list commands
make dev        # development in the browser
make desktop    # development in a Tauri window
make serve      # production build on :7878
make check      # typecheck, clippy, tests
make install    # gitprocess.app into /Applications
```

Release:

```sh
make release           # bump the patch version, build the .app and .dmg into target/release/bundle/
                       # (BUMP=minor, BUMP=major or V=1.2.3 for another version)
                       # then commit the version files and get them into main
make publish           # build and create a GitHub Release with tag vX.Y.Z and the .dmg
```

Every `make release` changes the version. To rebuild the current one (for example after a failed
build), use `make bundle`.

The `.dmg` is neither signed nor notarized, and the build targets only your machine's architecture.

### Desktop app (Tauri)

```sh
npm run desktop:install  # build gitprocess.app and install it to /Applications
npm run desktop:dev      # dev mode: Tauri window + Vite HMR (for self-modification)
npm run desktop:dmg      # .dmg (the script drives Finder: needs Automation permission)
```

- The backend runs **inside** the app process on a random loopback port; no separate server is needed.
  The window opens the UI served by that backend.
- When launched from Finder or the Dock, the app picks up PATH from your login shell (zsh/bash/fish),
  so `claude`, `gh`, `cargo` and `npm` are found.
- Links (GitHub and links in agent replies) open in the default browser.
- Self-modification fully works in `desktop:dev`. The frontend updates via HMR, and **Restart backend**
  rebuilds the Rust code and restarts the window. The script runs `tauri dev --no-watch` so that the agent's edits
  in `backend/` don't restart the app in the middle of its work.
  In the built `.app` the agent also edits the sources in the checkout the app was built from. Frontend
  changes are picked up after `npm --prefix frontend run build` and a window reload (⌘R), Rust changes after `npm run desktop:install`.

### In the browser (without Tauri)

```sh
./scripts/dev.sh        # backend :7878 + UI http://localhost:5317 (opens automatically)
```

Environment variables:

| Variable | Default | Purpose |
|---|---|---|
| `GITPROCESS_MODEL` | CLI default model | e.g. `sonnet`, `haiku`, `opus`; the UI choice (see above) and the repository settings model take precedence |
| `GITPROCESS_MAX_AGENTS` | `3` | how many agents run at once; the rest wait in a queue |
| `GITPROCESS_HOME` | `~/.gitprocess` | clones, worktrees, chat logs |
| `GITPROCESS_ADDR` | `127.0.0.1:7878` | backend address |
| `GITPROCESS_UI_PORT` | `5317` | Vite port |
| `GITPROCESS_CLAUDE` | `claude` | path to the CLI |

Production build: `cd frontend && npm run build`, after which the backend serves `frontend/dist` on :7878 itself.

## How it works

```
src-tauri/   Tauri shell: runs the backend in-process, opens the window, Restart = rebuild (dev) / app.restart() (release)
backend/src/
  lib.rs     build(Config) → axum Router; REST + /ws, /api/open, /api/restart
  env.rs     PATH from the login shell when launched from Finder
  main.rs    standalone binary
  repo.rs    branches, fetch, worktree, stash
  review.rs  markdown report from the diagram and checklist → gh pr review
  git.rs     gh pr view → clone --filter=blob:none → fetch pull/N/head → worktree add --detach
  agent.rs   claude -p --output-format stream-json [--resume] → chat events
  watch.rs   notify watches ~/.gitprocess/state/*/*.json → instant push to the browser
  state.rs   workspace registry (~/.gitprocess/workspaces.json), chat logs
frontend/src/
  App.tsx, api.ts, components/{Diagram,Checklist,Chat,Details,DiffViewer,GitPanel,Sidebar}.tsx
prompts/     common.md (diagram and checklist format), review.md (review process), app.md (self-modification)
```

The agent talks to the UI through files: it edits `diagram.json` and `checklist.json` in `~/.gitprocess/state/<workspace>/` with the regular
Edit/Write tools, and the backend notices the changes and pushes them over WebSocket. Prompts and config are re-read on every
message, so the review process can be changed right from the chat.

Diagrams and checklists live in the app's data, not in the repositories. The × removes a workspace from the list,
but its state folder remains and is picked up again if you open the same PR, repository or branch.
State from old `.prviz/` folders is copied on first launch.

## Security

PR and branch code is treated as untrusted. In review mode (PR, local repository, branch) the agent runs with `--setting-sources ""` (it doesn't pick up
your settings or `.claude/` from the PR), `--strict-mcp-config` and `--permission-mode dontAsk`. Only reading,
`git diff/log/show/blame`, `gh pr view/diff` and writing to its own state folder are allowed. The agent cannot build or run PR code.
Agent output is rendered as markdown without raw HTML.

In the app's own workspace the agent runs with your regular Claude Code settings and `acceptEdits`: it's your own code.
