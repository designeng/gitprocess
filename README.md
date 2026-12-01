# gitprocess

Персональный инструмент для визуального ревью PR и самомодифицирующееся приложение. Сделан по мотивам фрагмента видео 28:10–34:50.
Бэкенд на Rust (axum), фронтенд на TypeScript (React + Vite + elkjs). В роли агента работает Claude Code CLI. Платформа: macOS.

```
┌ Sidebar ──┬ Checklist ─┬──────── Diagram (ELK) ────────┬ Chat ─────────┐
│ PR list   │ ✅ Security │  [UI]──▶[backend]──▶[claude]  │ agent stream  │
│ + Review  │ ❌ Tests    │   click box → files → diff    │ ask / modify  │
└───────────┴────────────┴───────────────────────────────┴───────────────┘
```

## Что умеет

- **Ревью PR.** Вставьте `https://github.com/owner/repo/pull/123` или `owner/repo#123`. Бэкенд делает blobless-клон
  в `~/.gitprocess/repos/` и создаёт `git worktree` на голове PR в `~/.gitprocess/worktrees/<id>`. Затем
  он запускает агента с процессом ревью из [prompts/review.md](prompts/review.md).
- **Диаграмма вместо текста.** Агент пишет `.prviz/diagram.json`: компоненты, связи и вложенность, а статусы
  `added/modified/removed/proposed` подсвечиваются цветом. Клик по блоку показывает описание и файлы, клик по файлу
  открывает diff относительно merge-base. Кнопка «Break down into sub-boxes» просит агента детализировать блок.
- **Чеклист.** Критерии лежат в [config/checklist.json](config/checklist.json). Агент ставит `yes`/`no` и пишет короткое обоснование
  (зелёный и красный фон), а вверху показан вердикт. Клик по пункту просит агента переоценить его.
- **Чат.** Сессия Claude продолжается через `--resume`. Если на диаграмме выбран блок, он уходит агенту как контекст.
- **Самомодификация.** Workspace «gitprocess (this app)» запускает агента в исходниках этого приложения.
  Например: «propose a dark/light theme toggle» добавит на диаграмму `proposed`-блоки, а «implement» напишет код.
  Фронтенд обновится через Vite HMR. После правок бэкенда нажмите **Restart backend**: `dev.sh` пересоберёт его и запустит заново.

## Запуск

Нужны `cargo`, `node`, [`gh`](https://cli.github.com) (`gh auth login`) и `claude` (Claude Code, залогинен).
Один раз: `npm install && npm --prefix frontend install`.

### Desktop-приложение (Tauri)

```sh
npm run desktop:install  # собрать gitprocess.app и положить в /Applications
npm run desktop:dev      # режим разработки: окно Tauri + Vite HMR (для самомодификации)
npm run desktop:dmg      # .dmg (скрипт управляет Finder: нужно разрешение Automation)
```

- Бэкенд работает **внутри** процесса приложения на случайном loopback-порту, отдельный сервер не нужен.
  Окно открывает UI, который отдаёт этот бэкенд.
- Приложение, запущенное из Finder или Dock, само берёт PATH из вашего login shell (zsh/bash/fish),
  поэтому `claude`, `gh`, `cargo` и `npm` находятся.
- Ссылки (GitHub и ссылки в ответах агента) открываются в браузере по умолчанию.
- Самомодификация полностью работает в `desktop:dev`. Фронтенд обновляется через HMR, а **Restart backend**
  пересобирает Rust и перезапускает окно. Скрипт запускает `tauri dev --no-watch`, чтобы правки агента
  в `backend/` не перезапускали приложение посреди его работы.
  В собранном `.app` агент тоже правит исходники в checkout, из которого собрано приложение. Правки
  фронтенда подхватятся после `npm --prefix frontend run build` и перезагрузки окна (⌘R), правки Rust — после `npm run desktop:install`.

### В браузере (без Tauri)

```sh
./scripts/dev.sh        # backend :7878 + UI http://localhost:5317 (откроется сам)
```

Переменные окружения:

| Переменная | По умолчанию | Назначение |
|---|---|---|
| `GITPROCESS_MODEL` | модель CLI по умолчанию | например `sonnet`, `haiku`, `opus` |
| `GITPROCESS_HOME` | `~/.gitprocess` | клоны, worktree, логи чатов |
| `GITPROCESS_ADDR` | `127.0.0.1:7878` | адрес бэкенда |
| `GITPROCESS_UI_PORT` | `5317` | порт Vite |
| `GITPROCESS_CLAUDE` | `claude` | путь к CLI |

Продакшен-сборка: `cd frontend && npm run build`, затем бэкенд сам раздаёт `frontend/dist` на :7878.

## Как это устроено

```
src-tauri/   Tauri-оболочка: поднимает бэкенд в процессе, открывает окно, Restart = пересборка (dev) / app.restart() (release)
backend/src/
  lib.rs     build(Config) → axum Router; REST + /ws, /api/open, /api/restart
  env.rs     PATH из login shell для запуска из Finder
  main.rs    standalone-бинарник
  git.rs     gh pr view → clone --filter=blob:none → fetch pull/N/head → worktree add --detach
  agent.rs   claude -p --output-format stream-json [--resume] → события чата
  watch.rs   notify следит за .prviz/*.json → мгновенный push в браузер
  state.rs   реестр workspace (~/.gitprocess/workspaces.json), логи чатов
frontend/src/
  App.tsx, api.ts, components/{Diagram,Checklist,Chat,Details,DiffViewer,Sidebar}.tsx
prompts/     common.md (формат диаграммы и чеклиста), review.md (процесс ревью), app.md (самомодификация)
```

Агент общается с UI через файлы: он редактирует `.prviz/diagram.json` и `.prviz/checklist.json` обычными
инструментами Edit/Write, а бэкенд замечает изменения и пушит их по WebSocket. Промпты и конфиг перечитываются на каждое
сообщение, поэтому процесс ревью можно менять прямо через чат.

## Безопасность

Код PR считается недоверенным. В режиме ревью агент запускается с `--setting-sources ""` (не подхватывает
ваши настройки и `.claude/` из PR), `--strict-mcp-config` и `--permission-mode dontAsk`. Разрешены только чтение,
`git diff/log/show/blame`, `gh pr view/diff` и запись в `.prviz/`. Собирать или запускать код PR агент не может.
Вывод агента рендерится как markdown без сырого HTML.

В workspace приложения агент работает с вашими обычными настройками Claude Code и `acceptEdits`: это ваш собственный код.
