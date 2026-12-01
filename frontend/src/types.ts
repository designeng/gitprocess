/** Per-workspace settings; `model` is an alias the backend whitelists, null = CLI default. */
export interface WorkspaceSettings {
  model: string | null
}

export const MODEL_ALIASES = ['opus', 'sonnet', 'haiku'] as const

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

/** A tenant: one repository and every workspace opened on it. */
export interface Repo {
  id: string
  title: string
  /** owner/repo on GitHub, host/path elsewhere. */
  remote?: string | null
}

/** Per-repository settings; empty values mean "use the app default". */
export interface RepoConfig {
  checklist: string | null
  prompt: string
  settings: { model?: string | null; allowed_tools?: string[] }
  default_checklist: string
}

export interface Workspace {
  id: string
  kind: 'pr' | 'app' | 'repo' | 'branch'
  title: string
  repo_id: string
  path: string
  repo?: string
  pr?: number
  url?: string
  base_ref?: string
  base_sha?: string
  session_id?: string
}

export type ServerMsg =
  | { type: 'workspaces'; list: Workspace[]; repos: Repo[]; busy: string[]; queued: string[] }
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

export type Verdict = 'empty' | 'not_ready' | 'ready' | 'in_progress'

export interface Report {
  markdown: string
  verdict: Verdict
  can_publish: boolean
}

export type ReviewEvent = 'comment' | 'approve' | 'request_changes'

/** A diff line the user asked the agent about. */
export interface LineContext {
  path: string
  line: number
  side: 'new' | 'old'
  code: string
}
