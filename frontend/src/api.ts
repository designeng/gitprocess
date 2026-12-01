import { useEffect, useRef, useState } from 'react'
import type { GitOverview, RepoConfig, Report, ReviewEvent, ServerMsg, Snapshot, WorkspaceSettings } from './types'

async function call<T>(method: string, url: string, body?: unknown): Promise<T> {
  const res = await fetch(url, {
    method,
    headers: body ? { 'content-type': 'application/json' } : undefined,
    body: body ? JSON.stringify(body) : undefined,
  })
  const data = await res.json().catch(() => ({}))
  if (!res.ok) throw new Error(data.error ?? res.statusText)
  return data as T
}

const ws = (id: string) => `/api/workspaces/${encodeURIComponent(id)}`

export const api = {
  snapshot: (id: string) => call<Snapshot>('GET', ws(id)),
  startReview: (pr: string) => call<{ id: string }>('POST', '/api/workspaces', { pr }),
  remove: (id: string) => call('DELETE', ws(id)),
  removeRepo: (id: string) => call('DELETE', `/api/repos/${encodeURIComponent(id)}`),
  repoConfig: (id: string) => call<RepoConfig>('GET', `/api/repos/${encodeURIComponent(id)}/config`),
  saveRepoConfig: (id: string, cfg: Omit<RepoConfig, 'default_checklist'>) =>
    call('PUT', `/api/repos/${encodeURIComponent(id)}/config`, cfg),
  chat: (id: string, text: string, context?: string) => call('POST', `${ws(id)}/chat`, { text, context }),
  stop: (id: string) => call('POST', `${ws(id)}/stop`),
  settings: (id: string) => call<WorkspaceSettings>('GET', `${ws(id)}/settings`),
  setSettings: (id: string, s: WorkspaceSettings) => call<WorkspaceSettings>('PUT', `${ws(id)}/settings`, s),
  resetChecklist: (id: string) => call('POST', `${ws(id)}/checklist/reset`),
  diff: (id: string, path: string) =>
    call<{ diff: string }>('GET', `${ws(id)}/diff?path=${encodeURIComponent(path)}`),
  file: (id: string, path: string) =>
    call<{ content: string }>('GET', `${ws(id)}/file?path=${encodeURIComponent(path)}`),
  report: (id: string) => call<Report>('GET', `${ws(id)}/report`),
  publishReview: (id: string, body: string, event: ReviewEvent) =>
    call<{ ok: boolean }>('POST', `${ws(id)}/review/publish`, { body, event }),
  git: (id: string) => call<GitOverview>('GET', `${ws(id)}/git`),
  fetch: (id: string) => call('POST', `${ws(id)}/git/fetch`),
  stash: (id: string, op: 'push' | 'apply' | 'pop' | 'drop', sha?: string, message?: string) =>
    call<{ message: string }>('POST', `${ws(id)}/git/stash`, { op, sha, message }),
  openBranch: (id: string, branch: string) => call<{ id: string }>('POST', `${ws(id)}/git/branch`, { branch }),
  removeWorktree: (id: string, path: string, force: boolean) =>
    call('POST', `${ws(id)}/git/worktree/remove`, { path, force }),
  prune: (id: string) => call('POST', `${ws(id)}/git/worktree/prune`),
  pickDirectory: () => call<{ path: string | null }>('POST', '/api/pick-directory'),
  restart: () => call('POST', '/api/restart'),
  info: () => call<{ desktop: boolean; version: string }>('GET', '/api/info'),
  open: (url: string) => call('POST', '/api/open', { url }),
}

/** Websocket that reconnects forever (the backend restarts during self-modification). */
export function useServer(onMsg: (m: ServerMsg) => void, onReconnect: () => void) {
  const [connected, setConnected] = useState(false)
  const handlers = useRef({ onMsg, onReconnect })
  handlers.current = { onMsg, onReconnect }

  useEffect(() => {
    let sock: WebSocket | null = null
    let timer: ReturnType<typeof setTimeout> | undefined
    let closed = false
    let first = true
    const open = () => {
      const proto = location.protocol === 'https:' ? 'wss' : 'ws'
      sock = new WebSocket(`${proto}://${location.host}/ws`)
      sock.onopen = () => {
        setConnected(true)
        if (!first) handlers.current.onReconnect()
        first = false
      }
      sock.onmessage = (e) => handlers.current.onMsg(JSON.parse(e.data))
      sock.onclose = () => {
        setConnected(false)
        if (!closed) timer = setTimeout(open, 1000)
      }
    }
    open()
    return () => {
      closed = true
      clearTimeout(timer)
      sock?.close()
    }
  }, [])
  return connected
}

/**
 * Links to other origins (GitHub, links in agent answers) open in the default
 * browser: in the desktop app via the backend's `open`, in a browser as a new tab.
 * Never navigate the app window itself away.
 */
export function installExternalLinks() {
  let desktop = false
  api.info().then((i) => (desktop = i.desktop)).catch(() => {})
  const onClick = (e: MouseEvent) => {
    const a = (e.target as Element | null)?.closest?.('a[href]') as HTMLAnchorElement | null
    if (!a || !/^https?:/.test(a.href) || new URL(a.href).origin === location.origin) return
    e.preventDefault()
    if (desktop) api.open(a.href).catch(() => {})
    else window.open(a.href, '_blank', 'noopener')
  }
  document.addEventListener('click', onClick)
  return () => document.removeEventListener('click', onClick)
}
