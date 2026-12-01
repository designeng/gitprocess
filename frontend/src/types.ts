export type Status = 'added' | 'modified' | 'removed' | 'proposed' | 'unchanged'

export interface FileRef {
  path: string
  note?: string
}

export interface DNode {
  id: string
  label: string
  kind?: string
  status?: Status
  description?: string
  files?: FileRef[]
  children?: DNode[]
}

export interface DEdge {
  id?: string
  from: string
  to: string
  label?: string
  status?: Status
}

export interface Diagram {
  title?: string
  nodes: DNode[]
  edges: DEdge[]
}

export type CheckStatus = 'yes' | 'no' | 'unknown'

export interface CheckItem {
  id: string
  label: string
  hint?: string
  status: CheckStatus
  note?: string
}

export interface Checklist {
  items: CheckItem[]
}

export interface ChatEvent {
  role: 'user' | 'assistant' | 'tool' | 'system' | 'error'
  text: string
  tool?: string
  ts: number
}

export interface Workspace {
  id: string
  kind: 'pr' | 'app' | 'repo' | 'branch'
  title: string
  path: string
  repo?: string
  pr?: number
  url?: string
  base_ref?: string
  base_sha?: string
  session_id?: string
}

export type ServerMsg =
  | { type: 'workspaces'; list: Workspace[]; busy: string[] }
  | { type: 'diagram'; workspace: string; data: Diagram }
  | { type: 'checklist'; workspace: string; data: Checklist }
  | { type: 'chat'; workspace: string; event: ChatEvent }

export interface Snapshot {
  workspace: Workspace
  diagram: Diagram | null
  checklist: Checklist | null
  chat: ChatEvent[]
  busy: boolean
}

export interface Branch {
  full: string
  name: string
  remote: boolean
  current: boolean
  sha: string
  date: number
  subject: string
  upstream: string | null
  track: string
  ahead: number | null
  behind: number | null
}

export interface Worktree {
  path: string
  head: string
  branch: string | null
  main: boolean
  prunable: boolean
  workspace: string | null
}

export interface Stash {
  name: string
  sha: string
  date: number
  message: string
}

export interface GitOverview {
  base: string | null
  dirty: number
  branches: Branch[]
  worktrees: Worktree[]
  stashes: Stash[]
}
