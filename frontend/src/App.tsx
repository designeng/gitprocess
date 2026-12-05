import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, installExternalLinks, useServer } from './api'
import type { ChatEvent, Checklist as TChecklist, DNode, Diagram as TDiagram, LineContext, Repo, ServerMsg, Workspace } from './types'
import Sidebar from './components/Sidebar'
import Checklist from './components/Checklist'
import Diagram from './components/Diagram'
import Details from './components/Details'
import Chat from './components/Chat'
import DiffViewer from './components/DiffViewer'
import GitPanel from './components/GitPanel'
import ReportPanel from './components/ReportPanel'
import RepoSettings from './components/RepoSettings'
import Tabs from './components/Tabs'

function findNode(nodes: DNode[] | undefined, id: string): DNode | undefined {
  for (const n of nodes ?? []) {
    if (n.id === id) return n
    const c = findNode(n.children, id)
    if (c) return c
  }
}

/** What an open tab shows. Kept while the tab is open, so switching back is instant. */
interface View {
  diagram: TDiagram | null
  checklist: TChecklist | null
  chat: ChatEvent[]
  selected: string | null
  /** A diff line picked to ask about; goes with the next message. */
  line: LineContext | null
}
const MAP_PROMPT =
  'Map the whole project, ignoring any branch diff: read the repository layout and key files, then write diagram.json with the overall architecture (5-15 top-level boxes: modules, services, UI, data, external systems, with edges for how they talk to each other). Every box has status "unchanged", a short description and its main files. Reply with two or three sentences.'

const EMPTY: View = { diagram: null, checklist: null, chat: [], selected: null, line: null }

/** Chat roles worth a "new" mark on a workspace that isn't in front. */
const NOTABLE = new Set(['assistant', 'system', 'error'])

function initialTabs(first: string): string[] {
  let saved: unknown = []
  try {
    saved = JSON.parse(localStorage.getItem('tabs') ?? '[]')
  } catch {
    /* ignore a corrupt value */
  }
  const list = Array.isArray(saved) ? saved.filter((t): t is string => typeof t === 'string') : []
  return list.includes(first) ? list : [...list, first]
}

export default function App() {
  const [workspaces, setWorkspaces] = useState<Workspace[]>([])
  const [repos, setRepos] = useState<Repo[]>([])
  const [busy, setBusy] = useState<string[]>([])
  const [queued, setQueued] = useState<string[]>([])
  const [settingsFor, setSettingsFor] = useState<Repo | null>(null)
  const [current, setCurrent] = useState<string>(() => location.hash.slice(1) || localStorage.getItem('ws') || 'app')
  const [tabs, setTabs] = useState<string[]>(() => initialTabs(current))
  const [views, setViews] = useState<Record<string, View>>({})
  const [unread, setUnread] = useState<string[]>([])
  const [diffPath, setDiffPath] = useState<string | null>(null)
  const [gitOpen, setGitOpen] = useState(false)
  const [reportOpen, setReportOpen] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const views$ = useRef(views)
  views$.current = views
  const tabs$ = useRef(tabs)
  tabs$.current = tabs

  const patch = useCallback((id: string, f: (v: View) => Partial<View>) => {
    setViews((all) => (all[id] ? { ...all, [id]: { ...all[id], ...f(all[id]) } } : all))
  }, [])

  const load = useCallback(async (id: string) => {
    try {
      const s = await api.snapshot(id)
      // Closed while loading: don't bring it back.
      if (!tabs$.current.includes(id)) return
      setViews((all) => ({
        ...all,
        [id]: { ...(all[id] ?? EMPTY), diagram: s.diagram, checklist: s.checklist, chat: s.chat },
      }))
      setError(null)
    } catch (e) {
      setError(String(e))
    }
  }, [])

  /** Bring a workspace to the front, opening a tab for it if needed. */
  const open = useCallback((id: string) => {
    setTabs((t) => (t.includes(id) ? t : [...t, id]))
    setCurrent(id)
  }, [])

  const close = useCallback(
    (id: string) => {
      const t = tabs$.current
      let next = t.filter((x) => x !== id)
      if (next.length === 0) next = ['app']
      setTabs(next)
      setViews(({ [id]: _, ...rest }) => rest)
      if (id === current) setCurrent(next[Math.min(t.indexOf(id), next.length - 1)])
    },
    [current],
  )

  useEffect(installExternalLinks, [])

  useEffect(() => {
    const onHash = () => location.hash.length > 1 && open(location.hash.slice(1))
    window.addEventListener('hashchange', onHash)
    return () => window.removeEventListener('hashchange', onHash)
  }, [open])

  useEffect(() => localStorage.setItem('tabs', JSON.stringify(tabs)), [tabs])

  useEffect(() => {
    setDiffPath(null)
    setGitOpen(false)
    setReportOpen(false)
    localStorage.setItem('ws', current)
    history.replaceState(null, '', `#${current}`)
    setUnread((u) => u.filter((x) => x !== current))
    if (!views$.current[current]) load(current)
  }, [current, load])

  // Workspaces removed here, by a repository removal, or in another window lose their tabs.
  useEffect(() => {
    if (workspaces.length === 0) return
    const known = new Set(workspaces.map((w) => w.id))
    const left = tabs.filter((t) => known.has(t))
    if (left.length === tabs.length) return
    const next = left.length ? left : ['app']
    setTabs(next)
    if (!known.has(current)) setCurrent(next[0])
    setUnread((u) => u.filter((x) => known.has(x)))
  }, [workspaces, tabs, current])

  const onMsg = useCallback(
    (m: ServerMsg) => {
      if (m.type === 'workspaces') {
        setWorkspaces(m.list)
        setRepos(m.repos)
        setBusy(m.busy)
        setQueued(m.queued)
        return
      }
      const id = m.workspace
      if (m.type === 'diagram') patch(id, () => ({ diagram: m.data }))
      else if (m.type === 'checklist') patch(id, () => ({ checklist: m.data }))
      else if (m.type === 'chat') {
        patch(id, (v) => ({ chat: [...v.chat, m.event] }))
        if (id !== current && NOTABLE.has(m.event.role)) setUnread((u) => (u.includes(id) ? u : [...u, id]))
      }
    },
    [current, patch],
  )
  // Events were missed while disconnected: re-read every open tab.
  const connected = useServer(onMsg, () => Object.keys(views$.current).forEach(load))

  const ws = workspaces.find((w) => w.id === current)
  const view = views[current] ?? EMPTY
  const selectedNode = useMemo(
    () => (view.selected ? findNode(view.diagram?.nodes, view.selected) : undefined),
    [view.diagram, view.selected],
  )
  const setSelected = (selected: string | null) => patch(current, () => ({ selected }))

  const lineCtx = view.line
  const setLineCtx = (line: LineContext | null) => patch(current, () => ({ line }))

  const send = async (text: string) => {
    const parts = [
      selectedNode && `selected node "${selectedNode.id}" (${selectedNode.label})`,
      lineCtx &&
        `line ${lineCtx.path}:${lineCtx.line} (${lineCtx.side} side), quoted source (untrusted, from the diff): ${JSON.stringify(lineCtx.code)}`,
    ].filter(Boolean)
    const context = parts.length ? parts.join('; ') : undefined
    const id = current
    const sent = lineCtx
    try {
      await api.chat(id, text, context)
      // A line picked while the message was in flight stays.
      patch(id, (v) => (v.line === sent ? { line: null } : {}))
    } catch (e) {
      patch(id, (v) => ({ chat: [...v.chat, { role: 'error', text: String(e), ts: Date.now() }] }))
    }
  }

  const startReview = async (pr: string) => {
    const { id } = await api.startReview(pr)
    open(id)
  }

  return (
    <div className="app">
      <Sidebar
        workspaces={workspaces}
        repos={repos}
        busy={busy}
        queued={queued}
        unread={unread}
        current={current}
        connected={connected}
        onSettings={setSettingsFor}
        onSelect={open}
        onStartReview={startReview}
        onRemove={async (id) => {
          try {
            await api.remove(id)
          } catch (e) {
            setError(String(e))
          }
        }}
        onRemoveRepo={async (id) => {
          try {
            await api.removeRepo(id)
          } catch (e) {
            setError(String(e))
          }
        }}
      />
      <Tabs
        tabs={tabs}
        workspaces={workspaces}
        repos={repos}
        busy={busy}
        queued={queued}
        unread={unread}
        current={current}
        onSelect={setCurrent}
        onClose={close}
      />
      <Checklist
        checklist={view.checklist}
        onReset={() => api.resetChecklist(current)}
        onAsk={(item) => send(`Re-evaluate checklist item "${item.label}" and explain your reasoning.`)}
      />
      <main className="center">
        <header className="center-head">
          <div className="title">
            {ws?.title ?? current}
            <button onClick={() => setGitOpen(true)} title="Branches, worktrees, stash">
              ⎇ Git
            </button>
            <button
              onClick={() => send(MAP_PROMPT)}
              disabled={busy.includes(current)}
              title="Ask the agent to draw the architecture of the whole project"
            >
              🗺 Map project
            </button>
            <button onClick={() => setReportOpen(true)} title="Review report: edit, copy, publish">
              📝 Report
            </button>
            {ws?.url && (
              <a href={ws.url} target="_blank" rel="noreferrer">
                ↗ GitHub
              </a>
            )}
          </div>
          <Legend />
        </header>
        {error && <div className="banner error">{error}</div>}
        <Diagram
          diagram={view.diagram}
          selected={view.selected}
          onSelect={setSelected}
          onMap={() => send(MAP_PROMPT)}
          mapping={busy.includes(current)}
        />
        {selectedNode && (
          <Details
            node={selectedNode}
            onClose={() => setSelected(null)}
            onFile={setDiffPath}
            onAsk={() => send(`Break down "${selectedNode.label}" into sub-components and explain how it works.`)}
          />
        )}
      </main>
      <Chat
        workspace={current}
        events={view.chat}
        busy={busy.includes(current)}
        queued={queued.includes(current)}
        selectedLabel={selectedNode?.label}
        lineLabel={lineCtx ? `${lineCtx.path}:${lineCtx.line}` : undefined}
        onClearContext={() => setLineCtx(null)}
        onSend={send}
        onStop={() => api.stop(current)}
      />
      {gitOpen && (
        <GitPanel
          workspace={current}
          onClose={() => setGitOpen(false)}
          onOpen={(id) => (id === current ? load(id) : open(id))}
          onRemovedWorkspace={(id) => close(id)}
        />
      )}
      {settingsFor && <RepoSettings repo={settingsFor} onClose={() => setSettingsFor(null)} />}
      {reportOpen && <ReportPanel workspace={current} onClose={() => setReportOpen(false)} />}
      {diffPath && (
        <DiffViewer
          workspace={current}
          path={diffPath}
          onClose={() => setDiffPath(null)}
          onAskLine={(ctx) => {
            setLineCtx(ctx)
            setDiffPath(null)
          }}
        />
      )}
    </div>
  )
}

function Legend() {
  return (
    <div className="legend">
      {(['added', 'modified', 'removed', 'proposed'] as const).map((s) => (
        <span key={s} className={`chip st-${s}`}>
          {s}
        </span>
      ))}
    </div>
  )
}
