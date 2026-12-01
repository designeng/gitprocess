interface Props {
  id: string
  busy: string[]
  queued: string[]
  unread: string[]
}

/** A workspace's agent state: working, waiting for a slot, or answered unseen. */
export default function Status({ id, busy, queued, unread }: Props) {
  if (queued.includes(id)) return <span className="queued" title="Queued: waiting for a free agent slot">⏳</span>
  if (busy.includes(id)) return <span className="spinner" title="Agent is working" />
  if (unread.includes(id)) return <span className="unread" title="New agent output" />
  return null
}
