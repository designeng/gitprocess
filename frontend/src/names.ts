import type { Repo, Workspace } from './types'

export const ICON = { app: '⚙', pr: '⑂', repo: '▣', branch: '⎇' } as const

/** The title without the repository name, which is shown next to it. */
export function shortTitle(w: Workspace, repo?: Repo): string {
  if (w.kind === 'repo') return 'checkout'
  if (w.kind === 'branch') return w.title.split(' · ').slice(1).join(' · ') || w.title
  if (w.kind === 'pr' && repo && w.title.startsWith(repo.title + '#')) return w.title.slice(repo.title.length)
  return w.title
}
