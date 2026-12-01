import { useState } from 'react'
import { api } from '../api'
import type { Workspace } from '../types'

interface Props {
  workspaces: Workspace[]
  busy: string[]
  current: string
  connected: boolean
  onSelect: (id: string) => void
  onStartReview: (pr: string) => Promise<void>
  onRemove: (id: string) => void
}

export default function Sidebar({ workspaces, busy, current, connected, onSelect, onStartReview, onRemove }: Props) {
  const [pr, setPr] = useState('')
  const [err, setErr] = useState<string | null>(null)
  const [pending, setPending] = useState(false)

  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    if (!pr.trim()) return
    setPending(true)
    try {
      await onStartReview(pr.trim())
      setPr('')
      setErr(null)
    } catch (e) {
      setErr(String(e))
    } finally {
      setPending(false)
    }
  }

  return (
    <nav className="sidebar">
      <div className="brand">
        gitprocess <span className={`dot ${connected ? 'on' : 'off'}`} title={connected ? 'connected' : 'reconnecting…'} />
      </div>
      <form onSubmit={submit} className="new-review">
        <input
          value={pr}
          onChange={(e) => setPr(e.target.value)}
          placeholder="PR, owner/repo#123 or /path"
          title="A pull request, or the path of a local repository"
          disabled={pending}
        />
        <button disabled={pending || !pr.trim()}>Open</button>
        {err && <div className="err">{err}</div>}
      </form>
      <ul className="ws-list">
        {workspaces.map((w) => (
          <li key={w.id} className={w.id === current ? 'active' : ''} onClick={() => onSelect(w.id)}>
            <span className="ws-kind">{{ app: '⚙', pr: '⑂', repo: '▣', branch: '⎇' }[w.kind]}</span>
            <span className="ws-title" title={w.title}>
              {w.title}
            </span>
            {busy.includes(w.id) && <span className="spinner" />}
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
        ))}
      </ul>
      <button className="restart" onClick={() => api.restart()} title="Rebuild and restart the Rust backend">
        ↻ Restart backend
      </button>
    </nav>
  )
}
