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
- **Диаграмма вместо текста.** Агент пишет `diagram.json`: компоненты, связи и вложенность, а статусы
  `added/modified/removed/proposed` подсвечиваются цветом. Клик по блоку показывает описание и файлы, клик по файлу
  открывает diff относительно merge-base. Кнопка «Break down into sub-boxes» просит агента детализировать блок.
- **Выбор модели.** Select в заголовке панели Chat (`Default`, `opus`, `sonnet`, `haiku`) задаёт модель агента для
  этого workspace; выбор хранится в `~/.gitprocess/state/<id>/settings.json` (API: `GET/PUT /api/workspaces/{id}/settings`,
  неизвестный алиас → 400) и применяется со следующего сообщения. Приоритет: workspace > `GITPROCESS_MODEL` > модель CLI.
- **Локальные репозитории и ветки.** Вставьте путь (`/path/to/repo` или `~/repo`) в то же поле, что и PR.
  Кнопка **⎇ Git** в заголовке открывает:
  - *Branches*: ahead/behind относительно базовой ветки и upstream, дата и тема последнего коммита. **Open**
    открывает ветку в отдельном worktree (`detached HEAD`), ваша рабочая копия не меняется.
    Повторный Open переводит worktree на свежий коммит ветки.
  - *Worktrees*: список, удаление (с изменениями только через Force), prune.
  - *Stash*: push (вместе с untracked), apply, pop, drop для текущего workspace.
  - **Fetch**: `git fetch --all --prune`.

  В репозиторий приложение ничего своего не пишет. Крестик у локального репозитория только убирает
  его из списка, файлы остаются.
- **Несколько репозиториев.** Сайдбар группирует workspace по репозиторию. Репозиторий определяется по `origin`,
  поэтому ваш checkout `owner/repo`, его ветки и PR этого репозитория попадают в одну группу. Без `origin`
  группой считается сам репозиторий (его общий `.git`). Крестик у группы со второго нажатия удаляет все её
  workspace. Worktree с незакоммиченными правками и workspace с работающим агентом остаются, ошибка их перечисляет.
  Ваш checkout только убирается из списка. Git-операции одного репозитория выполняются по очереди.
- **Вкладки.** Workspace открываются во вкладках, в том числе из разных репозиториев. Диаграмма, чеклист, чат
  и выбранный блок вкладки остаются в памяти и обновляются в фоне. Синяя точка на вкладке и в сайдбаре значит,
  что агент ответил, пока вы смотрели другое. Средний клик закрывает вкладку. Набор вкладок сохраняется между запусками.
- **Настройки репозитория.** Шестерёнка у группы в сайдбаре открывает настройки этого репозитория: свой чеклист,
  дополнительные инструкции агенту, модель и дополнительные разрешённые инструменты (например `Bash(cargo test:*)`).
  Пустое поле означает настройку приложения по умолчанию. Настройки хранятся в `~/.gitprocess/config/<repo>/`
  (`checklist.json`, `prompt.md`, `settings.json`), а не в самом репозитории, поэтому PR не может поменять правила
  своего ревью. Они остаются и после удаления репозитория из списка. Учтите, что PR и чужие ветки содержат чужой код,
  и правило вроде `cargo test` его запустит.
- **Очередь агентов.** Одновременно работает не больше `GITPROCESS_MAX_AGENTS` агентов (по умолчанию 3) во всех
  репозиториях. Остальные ждут в очереди (⏳ на вкладке и в сайдбаре). Stop снимает задачу с очереди.
- **Чеклист.** Критерии лежат в [config/checklist.json](config/checklist.json). Агент ставит `yes`/`no` и пишет короткое обоснование
  (зелёный и красный фон), а вверху показан вердикт. Клик по пункту просит агента переоценить его.
- **Отчёт и публикация ревью.** `GET /api/workspaces/<id>/report` собирает markdown-отчёт из чеклиста (вердикт
  и таблица) и изменённых блоков диаграммы с их файлами. Для PR его можно отправить на GitHub как ревью
  (comment, approve или request changes) через `gh pr review --body-file -`. Текст передаётся через stdin.
- **Чат.** Сессия Claude продолжается через `--resume`. Если на диаграмме выбран блок, он уходит агенту как контекст.
- **Самомодификация.** Workspace «gitprocess (this app)» запускает агента в исходниках этого приложения.
  Например: «propose a dark/light theme toggle» добавит на диаграмму `proposed`-блоки, а «implement» напишет код.
  Фронтенд обновится через Vite HMR. После правок бэкенда нажмите **Restart backend**: `dev.sh` пересоберёт его и запустит заново.

## Запуск

Нужны `cargo`, `node`, [`gh`](https://cli.github.com) (`gh auth login`) и `claude` (Claude Code, залогинен).
Один раз: `npm install && npm --prefix frontend install` (команды `make` делают это сами).

### Make

```sh
make            # список команд
make dev        # разработка в браузере
make desktop    # разработка в окне Tauri
make serve      # продакшен-сборка на :7878
make check      # typecheck, clippy, тесты
make install    # gitprocess.app в /Applications
```

Релиз:

```sh
make version V=0.2.0   # сменить версию, затем commit и push в main
make release           # локально собрать .app и .dmg в target/release/bundle/
make publish           # собрать и создать GitHub Release с тегом v0.2.0 и .dmg
```

`.dmg` не подписан и не нотаризован, а сборка получается только под архитектуру вашей машины.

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
| `GITPROCESS_MODEL` | модель CLI по умолчанию | например `sonnet`, `haiku`, `opus`; выбор в UI (см. выше) и модель в настройках репозитория приоритетнее |
| `GITPROCESS_MAX_AGENTS` | `3` | сколько агентов работает одновременно, остальные ждут в очереди |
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
  repo.rs    ветки, fetch, worktree, stash
  review.rs  markdown-отчёт из диаграммы и чеклиста → gh pr review
  git.rs     gh pr view → clone --filter=blob:none → fetch pull/N/head → worktree add --detach
  agent.rs   claude -p --output-format stream-json [--resume] → события чата
  watch.rs   notify следит за ~/.gitprocess/state/*/*.json → мгновенный push в браузер
  state.rs   реестр workspace (~/.gitprocess/workspaces.json), логи чатов
frontend/src/
  App.tsx, api.ts, components/{Diagram,Checklist,Chat,Details,DiffViewer,GitPanel,Sidebar}.tsx
prompts/     common.md (формат диаграммы и чеклиста), review.md (процесс ревью), app.md (самомодификация)
```

Агент общается с UI через файлы: он редактирует `diagram.json` и `checklist.json` в `~/.gitprocess/state/<workspace>/` обычными
инструментами Edit/Write, а бэкенд замечает изменения и пушит их по WebSocket. Промпты и конфиг перечитываются на каждое
сообщение, поэтому процесс ревью можно менять прямо через чат.

Диаграммы и чеклисты лежат в данных приложения, а не в репозиториях. Крестик убирает workspace из списка,
но его папка состояния остаётся и подхватится, если открыть тот же PR, репозиторий или ветку снова.
Состояние из старых `.prviz/` копируется при первом запуске.

## Безопасность

Код PR и веток считается недоверенным. В режиме ревью (PR, локальный репозиторий, ветка) агент запускается с `--setting-sources ""` (не подхватывает
ваши настройки и `.claude/` из PR), `--strict-mcp-config` и `--permission-mode dontAsk`. Разрешены только чтение,
`git diff/log/show/blame`, `gh pr view/diff` и запись в свою папку состояния. Собирать или запускать код PR агент не может.
Вывод агента рендерится как markdown без сырого HTML.

В workspace приложения агент работает с вашими обычными настройками Claude Code и `acceptEdits`: это ваш собственный код.
