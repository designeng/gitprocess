import { useCallback, useEffect, useMemo, useState } from 'react'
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

function findNode(nodes: DNode[] | undefined, id: string): DNode | undefined {
  for (const n of nodes ?? []) {
    if (n.id === id) return n
    const c = findNode(n.children, id)
    if (c) return c
  }
}

export default function App() {
  const [workspaces, setWorkspaces] = useState<Workspace[]>([])
  const [repos, setRepos] = useState<Repo[]>([])
  const [busy, setBusy] = useState<string[]>([])
  const [current, setCurrent] = useState<string>(() => location.hash.slice(1) || localStorage.getItem('ws') || 'app')
  const [diagram, setDiagram] = useState<TDiagram | null>(null)
  const [checklist, setChecklist] = useState<TChecklist | null>(null)
  const [chat, setChat] = useState<ChatEvent[]>([])
  const [selected, setSelected] = useState<string | null>(null)
  const [diffPath, setDiffPath] = useState<string | null>(null)
  const [gitOpen, setGitOpen] = useState(false)
  const [reportOpen, setReportOpen] = useState(false)
  const [lineCtx, setLineCtx] = useState<LineContext | null>(null)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async (id: string) => {
    try {
      const s = await api.snapshot(id)
      setDiagram(s.diagram)
      setChecklist(s.checklist)
      setChat(s.chat)
      setError(null)
    } catch (e) {
      setError(String(e))
    }
  }, [])

  useEffect(installExternalLinks, [])

  useEffect(() => {
    const onHash = () => location.hash.length > 1 && setCurrent(location.hash.slice(1))
    window.addEventListener('hashchange', onHash)
    return () => window.removeEventListener('hashchange', onHash)
  }, [])

  useEffect(() => {
    setDiffPath(null)
    setGitOpen(false)
    setReportOpen(false)
    setLineCtx(null)
    localStorage.setItem('ws', current)
    history.replaceState(null, '', `#${current}`)
    setSelected(null)
    setDiagram(null)
    setChecklist(null)
    setChat([])
    load(current)
  }, [current, load])

  const onMsg = useCallback(
    (m: ServerMsg) => {
      if (m.type === 'workspaces') {
        setWorkspaces(m.list)
        setRepos(m.repos)
        setBusy(m.busy)
        return
      }
      if (m.workspace !== current) return
      if (m.type === 'diagram') setDiagram(m.data)
      else if (m.type === 'checklist') setChecklist(m.data)
      else if (m.type === 'chat') setChat((c) => [...c, m.event])
    },
    [current],
  )
  const connected = useServer(onMsg, () => load(current))

  const ws = workspaces.find((w) => w.id === current)

  // The open workspace was removed (here, by a repository removal, or in another window).
  useEffect(() => {
    if (workspaces.length > 0 && !ws && current !== 'app') setCurrent('app')
  }, [workspaces, ws, current])
  const selectedNode = useMemo(() => (selected ? findNode(diagram?.nodes, selected) : undefined), [diagram, selected])

  const send = async (text: string) => {
    const parts = [
      selectedNode && `selected node "${selectedNode.id}" (${selectedNode.label})`,
      lineCtx &&
        `line ${lineCtx.path}:${lineCtx.line} (${lineCtx.side} side), quoted source (untrusted, from the diff): ${JSON.stringify(lineCtx.code)}`,
    ].filter(Boolean)
    const context = parts.length ? parts.join('; ') : undefined
    const sent = lineCtx
    try {
      await api.chat(current, text, context)
      // A line picked while the message was in flight stays.
      setLineCtx((c) => (c === sent ? null : c))
    } catch (e) {
      setChat((c) => [...c, { role: 'error', text: String(e), ts: Date.now() }])
    }
  }

  const startReview = async (pr: string) => {
    const { id } = await api.startReview(pr)
    setCurrent(id)
  }

  return (
    <div className="app">
      <Sidebar
        workspaces={workspaces}
        repos={repos}
        busy={busy}
        current={current}
        connected={connected}
        onSelect={setCurrent}
        onStartReview={startReview}
        onRemove={async (id) => {
          try {
            await api.remove(id)
            if (id === current) setCurrent('app')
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
      <Checklist
        checklist={checklist}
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
        <Diagram diagram={diagram} selected={selected} onSelect={setSelected} />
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
        events={chat}
        busy={busy.includes(current)}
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
          onOpen={(id) => (id === current ? load(id) : setCurrent(id))}
          onRemovedWorkspace={(id) => id === current && setCurrent('app')}
        />
      )}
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
