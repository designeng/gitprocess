import { useEffect, useState } from 'react'
import { api } from '../api'
import type { Repo, Workspace } from '../types'
import { ICON, shortTitle } from '../names'
import Status from './Status'

interface Props {
  workspaces: Workspace[]
  repos: Repo[]
  busy: string[]
  queued: string[]
  /** Workspaces with agent output not seen yet. */
  unread: string[]
  current: string
  connected: boolean
  onSelect: (id: string) => void
  onStartReview: (pr: string) => Promise<void>
  onRemove: (id: string) => void
  onRemoveRepo: (id: string) => Promise<void>
  onSettings: (repo: Repo) => void
}

/** Checkout first, then branches, then pull requests. */
const ORDER = { app: 0, repo: 1, branch: 2, pr: 3 } as const

export default function Sidebar(p: Props) {
  const { workspaces, repos, busy, queued, unread, current, connected, onSelect, onStartReview, onRemove, onRemoveRepo, onSettings } = p
  const [version, setVersion] = useState<string | null>(null)
  // Asked again after a reconnect: the restarted backend may be a newer build.
  useEffect(() => {
    if (connected) api.info().then((i) => setVersion(i.version)).catch(() => {})
  }, [connected])
  const [pr, setPr] = useState('')
  const [err, setErr] = useState<string | null>(null)
  const [pending, setPending] = useState(false)
  /** Repository whose × was pressed once: the second press removes it. */
  const [confirming, setConfirming] = useState<string | null>(null)
  const [collapsed, setCollapsed] = useState<string[]>(() => JSON.parse(localStorage.getItem('collapsed') ?? '[]'))

  const toggle = (id: string) => {
    const next = collapsed.includes(id) ? collapsed.filter((c) => c !== id) : [...collapsed, id]
    setCollapsed(next)
    localStorage.setItem('collapsed', JSON.stringify(next))
  }

  /** Run an opening action with the form locked and its error shown below. */
  const attempt = async (action: () => Promise<void>) => {
    setPending(true)
    setErr(null)
    try {
      await action()
    } catch (e) {
      setErr(String(e))
    } finally {
      setPending(false)
    }
  }

  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    if (!pr.trim()) return
    await attempt(async () => {
      await onStartReview(pr.trim())
      setPr('')
    })
  }

  const pickDirectory = () =>
    attempt(async () => {
      const { path } = await api.pickDirectory()
      if (path) await onStartReview(path)
    })

  const app = workspaces.filter((w) => w.kind === 'app')
  const groups = repos
    .filter((r) => r.id !== 'app')
    .sort((a, b) => a.title.localeCompare(b.title))
    .map((repo) => ({
      repo,
      items: workspaces
        .filter((w) => w.repo_id === repo.id)
        .sort((a, b) => ORDER[a.kind] - ORDER[b.kind] || (a.pr ?? 0) - (b.pr ?? 0) || a.title.localeCompare(b.title)),
    }))
    .filter((g) => g.items.length > 0)

  const item = (w: Workspace, repo?: Repo) => (
    <li key={w.id} className={w.id === current ? 'active' : ''} onClick={() => onSelect(w.id)}>
      <span className="ws-kind">{ICON[w.kind]}</span>
      <span className="ws-title" title={w.kind === 'repo' ? w.path : w.title}>
        {shortTitle(w, repo)}
      </span>
      <Status id={w.id} busy={busy} queued={queued} unread={unread} />
      {w.kind !== 'app' && (
        <button
          className="x"
          title={w.kind === 'repo' ? 'Forget (files stay)' : 'Remove worktree'}
          onClick={(e) => {
            e.stopPropagation()
            onRemove(w.id)
          }}
        >
          ×
        </button>
      )}
    </li>
  )

  return (
    <nav className="sidebar">
      <div className="brand">
        gitprocess
        {version && <span className="version">v{version}</span>}
        <span className={`dot ${connected ? 'on' : 'off'}`} title={connected ? 'connected' : 'reconnecting…'} />
      </div>
      <form onSubmit={submit} className="new-review">
        <input
          value={pr}
          onChange={(e) => setPr(e.target.value)}
          placeholder="PR, owner/repo#123 or /path"
          title="A pull request, or the path of a local repository"
          disabled={pending}
        />
        <div className="actions-row">
          <button disabled={pending || !pr.trim()}>Open</button>
          <button type="button" disabled={pending} onClick={pickDirectory} title="Choose a local repository folder">
            📁 Folder…
          </button>
        </div>
        {err && <div className="err">{err}</div>}
      </form>
      <ul className="ws-list">
        {app.map((w) => item(w))}
        {groups.map(({ repo, items }) => {
          const open = !collapsed.includes(repo.id)
          const active = items.some((w) => w.id === current)
          const working = items.some((w) => busy.includes(w.id))
          return (
            <li key={repo.id} className="repo-group" onMouseLeave={() => confirming === repo.id && setConfirming(null)}>
              <div className={`repo-head ${active && !open ? 'active' : ''}`} onClick={() => toggle(repo.id)}>
                <span className="caret">{open ? '▾' : '▸'}</span>
                <span className="ws-title" title={repo.remote ?? repo.title}>
                  {repo.title}
                </span>
                {!open && <span className="count">{items.length}</span>}
                {!open && (working ? <span className="spinner" /> : items.some((w) => unread.includes(w.id)) && <span className="unread" />)}
                <button
                  className="x gear"
                  title="Settings of this repository: checklist, instructions, model, tools"
                  onClick={(e) => {
                    e.stopPropagation()
                    onSettings(repo)
                  }}
                >
                  ⚙
                </button>
                <button
                  className={`x ${confirming === repo.id ? 'confirm' : ''}`}
                  title="Remove all workspaces of this repository (your own checkout stays on disk)"
                  onClick={async (e) => {
                    e.stopPropagation()
                    if (confirming !== repo.id) return setConfirming(repo.id)
                    setConfirming(null)
                    await onRemoveRepo(repo.id)
                  }}
                >
                  {confirming === repo.id ? 'remove all?' : '×'}
                </button>
              </div>
              {open && <ul className="ws-list nested">{items.map((w) => item(w, repo))}</ul>}
            </li>
          )
        })}
      </ul>
      <button className="restart" onClick={() => api.restart()} title="Rebuild and restart the Rust backend">
        ↻ Restart backend
      </button>
    </nav>
  )
}
