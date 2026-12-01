import type { Repo, Workspace } from '../types'
import { ICON, shortTitle } from '../names'
import Status from './Status'

interface Props {
  tabs: string[]
  workspaces: Workspace[]
  repos: Repo[]
  busy: string[]
  queued: string[]
  unread: string[]
  current: string
  onSelect: (id: string) => void
  onClose: (id: string) => void
}

/** Open workspaces, possibly of different repositories. Middle click closes. */
export default function Tabs({ tabs, workspaces, repos, busy, queued, unread, current, onSelect, onClose }: Props) {
  return (
    <div className="tabs" role="tablist">
      {tabs.map((id) => {
        const w = workspaces.find((x) => x.id === id)
        const repo = w && w.kind !== 'app' ? repos.find((r) => r.id === w.repo_id) : undefined
        return (
          <div
            key={id}
            role="tab"
            aria-selected={id === current}
            className={`tab ${id === current ? 'active' : ''}`}
            title={w?.title ?? id}
            onClick={() => onSelect(id)}
            onMouseDown={(e) => e.button === 1 && e.preventDefault()}
            onAuxClick={(e) => e.button === 1 && onClose(id)}
          >
            <span className="ws-kind">{w ? ICON[w.kind] : '…'}</span>
            {repo && <span className="tab-repo">{repo.title}</span>}
            <span className="tab-title">{w ? shortTitle(w, repo) : id}</span>
            <Status id={id} busy={busy} queued={queued} unread={unread} />
            <button
              className="x"
              title="Close tab"
              onClick={(e) => {
                e.stopPropagation()
                onClose(id)
              }}
            >
              ×
            </button>
          </div>
        )
      })}
    </div>
  )
}
