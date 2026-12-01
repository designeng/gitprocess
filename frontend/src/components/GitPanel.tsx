import { useCallback, useEffect, useState } from 'react'
import { api } from '../api'
import type { Branch, GitOverview, Worktree } from '../types'

interface Props {
  workspace: string
  onClose: () => void
  onOpen: (id: string) => void
  onRemovedWorkspace: (id: string) => void
}

type Tab = 'branches' | 'worktrees' | 'stash'

export default function GitPanel({ workspace, onClose, onOpen, onRemovedWorkspace }: Props) {
  const [data, setData] = useState<GitOverview | null>(null)
  const [tab, setTab] = useState<Tab>('branches')
  const [working, setWorking] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [filter, setFilter] = useState('')
  const [message, setMessage] = useState('')

  const reload = useCallback(
    () => api.git(workspace).then(setData, (e) => setError(String(e))),
    [workspace],
  )
  useEffect(() => {
    reload()
  }, [reload])

  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', k)
    return () => window.removeEventListener('keydown', k)
  }, [onClose])

  /** One operation at a time; the lists are re-read afterwards, even on failure. */
  const act = async (label: string, op: () => Promise<unknown>) => {
    setWorking(label)
    setError(null)
    setNotice(null)
    try {
      await op()
    } catch (e) {
      setError(String(e))
    }
    await reload()
    setWorking(null)
  }

  const openBranch = (b: Branch) =>
    act(`Opening ${b.name}…`, async () => {
      const { id } = await api.openBranch(workspace, b.full)
      onOpen(id)
      onClose()
    })

  const removeWorktree = (w: Worktree, force: boolean) =>
    act('Removing worktree…', async () => {
      await api.removeWorktree(workspace, w.path, force)
      if (w.workspace) onRemovedWorkspace(w.workspace)
    })

  const stash = (op: 'push' | 'apply' | 'pop' | 'drop', sha?: string) =>
    act(`stash ${op}…`, async () => {
      const r = await api.stash(workspace, op, sha, message)
      setNotice(r.message)
      if (op === 'push') setMessage('')
    })

  const q = filter.trim().toLowerCase()

  return (
    <div className="modal" onClick={onClose}>
      <div className="modal-body" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <strong>Git</strong>
          <div className="tabs">
            {(['branches', 'worktrees', 'stash'] as const).map((t) => (
              <button key={t} className={tab === t ? 'on' : ''} onClick={() => setTab(t)}>
                {t === 'branches' ? 'Branches' : t === 'worktrees' ? 'Worktrees' : 'Stash'}
                {data && <span className="muted"> {data[t === 'stash' ? 'stashes' : t].length}</span>}
              </button>
            ))}
          </div>
          <button disabled={!!working} onClick={() => act('Fetching…', () => api.fetch(workspace))}>
            ⇣ Fetch
          </button>
          {working && (
            <span className="muted">
              <span className="spinner" /> {working}
            </span>
          )}
          <button className="x" onClick={onClose}>
            ×
          </button>
        </div>
        {error && <div className="banner error git-msg">{error}</div>}
        {notice && <div className="banner muted git-msg">{notice}</div>}
        <div className="git-body">
          {!data && !error && <p className="muted">Loading…</p>}

          {data && tab === 'branches' && (
            <>
              <input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Filter branches" />
              <table>
                <thead>
                  <tr>
                    <th>Branch</th>
                    <th>vs {data.base ?? 'base'}</th>
                    <th>vs upstream</th>
                    <th>Last commit</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {data.branches
                    .filter((b) => b.name.toLowerCase().includes(q))
                    .map((b) => (
                      <tr key={b.full}>
                        <td>
                          <code className={b.remote ? 'muted' : ''}>{b.name}</code>
                          {b.current && <span className="pill">current</span>}
                        </td>
                        <td className="nowrap">
                          {b.ahead == null ? '—' : <AheadBehind ahead={b.ahead} behind={b.behind ?? 0} />}
                        </td>
                        <td className="nowrap">{b.upstream ? b.track || '✓' : <span className="muted">—</span>}</td>
                        <td>
                          <span className="nowrap" title={new Date(b.date * 1000).toLocaleString()}>
                            {when(b.date)}
                          </span>
                          <div className="muted subject" title={b.subject}>
                            {b.sha} {b.subject}
                          </div>
                        </td>
                        <td className="actions">
                          <button disabled={!!working} onClick={() => openBranch(b)}>
                            Open
                          </button>
                        </td>
                      </tr>
                    ))}
                </tbody>
              </table>
            </>
          )}

          {data && tab === 'worktrees' && (
            <>
              <table>
                <thead>
                  <tr>
                    <th>Path</th>
                    <th>Checked out</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {data.worktrees.map((w) => (
                    <tr key={w.path}>
                      <td>
                        <code>{w.path}</code>
                        {w.main && <span className="pill">main</span>}
                        {w.prunable && <span className="pill no">missing</span>}
                      </td>
                      <td className="nowrap">
                        {w.branch ?? <span className="muted">detached</span>} <span className="muted">{w.head}</span>
                      </td>
                      <td className="actions">
                        {w.workspace && (
                          <button
                            onClick={() => {
                              onOpen(w.workspace!)
                              onClose()
                            }}
                          >
                            Open
                          </button>
                        )}
                        {!w.main && (
                          <>
                            <Confirm label="Remove" disabled={!!working} onConfirm={() => removeWorktree(w, false)} />
                            <Confirm label="Force" disabled={!!working} onConfirm={() => removeWorktree(w, true)} />
                          </>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
              <p className="muted">
                Remove refuses a worktree with uncommitted changes. Force deletes it together with those changes.
              </p>
              <button disabled={!!working} onClick={() => act('Pruning…', () => api.prune(workspace))}>
                Prune missing
              </button>
            </>
          )}

          {data && tab === 'stash' && (
            <>
              <p>
                This workspace has <b>{data.dirty}</b> uncommitted file{data.dirty === 1 ? '' : 's'}.
              </p>
              <form
                className="stash-form"
                onSubmit={(e) => {
                  e.preventDefault()
                  stash('push')
                }}
              >
                <input value={message} onChange={(e) => setMessage(e.target.value)} placeholder="Message (optional)" />
                <button disabled={!!working || data.dirty === 0}>Stash changes</button>
              </form>
              <p className="muted">Untracked files are included. The stash is shared by all worktrees of the repository.</p>
              <table>
                <tbody>
                  {data.stashes.map((s) => (
                    <tr key={s.sha}>
                      <td>
                        <code>{s.name}</code>
                      </td>
                      <td>{s.message}</td>
                      <td className="nowrap muted">{when(s.date)}</td>
                      <td className="actions">
                        <button disabled={!!working} onClick={() => stash('apply', s.sha)}>
                          Apply
                        </button>
                        <button disabled={!!working} onClick={() => stash('pop', s.sha)}>
                          Pop
                        </button>
                        <Confirm label="Drop" disabled={!!working} onConfirm={() => stash('drop', s.sha)} />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
              {data.stashes.length === 0 && <p className="muted">No stashes.</p>}
            </>
          )}
        </div>
      </div>
    </div>
  )
}

/** Two clicks instead of window.confirm(), which the desktop webview doesn't show. */
function Confirm({ label, disabled, onConfirm }: { label: string; disabled: boolean; onConfirm: () => void }) {
  const [armed, setArmed] = useState(false)
  useEffect(() => {
    if (!armed) return
    const t = setTimeout(() => setArmed(false), 3000)
    return () => clearTimeout(t)
  }, [armed])
  return (
    <button
      className={armed ? 'stop' : ''}
      disabled={disabled}
      onClick={() => {
        setArmed(!armed)
        if (armed) onConfirm()
      }}
    >
      {armed ? `${label}?` : label}
    </button>
  )
}

function AheadBehind({ ahead, behind }: { ahead: number; behind: number }) {
  return (
    <>
      <span className={ahead ? 'ahead' : 'muted'} title="commits ahead">
        ↑{ahead}
      </span>{' '}
      <span className={behind ? 'behind' : 'muted'} title="commits behind">
        ↓{behind}
      </span>
    </>
  )
}

function when(unix: number) {
  const s = Math.max(0, Date.now() / 1000 - unix)
  if (s < 3600) return `${Math.floor(s / 60)} min ago`
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`
  if (s < 30 * 86400) return `${Math.floor(s / 86400)} d ago`
  return new Date(unix * 1000).toLocaleDateString()
}
