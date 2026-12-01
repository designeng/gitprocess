import { useCallback, useEffect, useRef, useState } from 'react'
import { api } from '../api'
import type { Report, ReviewEvent } from '../types'
import { md } from './markdown'

interface Props {
  workspace: string
  onClose: () => void
}

const EVENTS: { value: ReviewEvent; label: string }[] = [
  { value: 'comment', label: 'Comment' },
  { value: 'approve', label: 'Approve' },
  { value: 'request_changes', label: 'Request changes' },
]

export default function ReportPanel({ workspace, onClose }: Props) {
  const [report, setReport] = useState<Report | null>(null)
  const [text, setText] = useState('')
  const [tab, setTab] = useState<'edit' | 'preview'>('edit')
  const [event, setEvent] = useState<ReviewEvent>('comment')
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [copied, setCopied] = useState(false)
  // Two-step confirmations: the first click arms, the second acts.
  const [confirmRegen, setConfirmRegen] = useState(false)
  const [confirmPublish, setConfirmPublish] = useState(false)
  const [publishing, setPublishing] = useState(false)
  // Set after a successful publish; cleared by any edit, so the same review is not posted twice.
  const [published, setPublished] = useState(false)
  // Closing with unsaved edits needs a second Escape / × / backdrop click.
  const [confirmClose, setConfirmClose] = useState(false)
  const copyTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)

  const load = useCallback(() => {
    setLoading(true)
    setError(null)
    setNotice(null)
    setConfirmRegen(false)
    setConfirmPublish(false)
    setConfirmClose(false)
    setPublished(false)
    api.report(workspace).then(
      (r) => {
        setReport(r)
        setText(r.markdown)
        // Never preselect approve/request changes from the verdict: it is derived from PR content.
        setEvent('comment')
        setLoading(false)
      },
      (e) => {
        setError(String(e))
        setLoading(false)
      },
    )
  }, [workspace])

  useEffect(load, [load])
  useEffect(() => () => clearTimeout(copyTimer.current), [])

  const dirty = report !== null && text !== report.markdown
  const close = () => {
    if (dirty && !confirmClose) return setConfirmClose(true)
    onClose()
  }
  const closeRef = useRef(close)
  closeRef.current = close

  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === 'Escape' && closeRef.current()
    window.addEventListener('keydown', k)
    return () => window.removeEventListener('keydown', k)
  }, [])

  const edit = (t: string) => {
    setText(t)
    setConfirmPublish(false)
    setConfirmClose(false)
    setPublished(false)
    setNotice(null)
  }

  const copy = async () => {
    setError(null)
    try {
      await navigator.clipboard.writeText(text)
      setCopied(true)
      clearTimeout(copyTimer.current)
      copyTimer.current = setTimeout(() => setCopied(false), 1500)
    } catch (e) {
      setError(`Copy failed: ${e}`)
    }
  }

  const download = () => {
    const url = URL.createObjectURL(new Blob([text], { type: 'text/markdown' }))
    const a = document.createElement('a')
    a.href = url
    a.download = `review-${workspace}.md`
    document.body.appendChild(a)
    a.click()
    a.remove()
    setTimeout(() => URL.revokeObjectURL(url), 1000)
  }

  const regenerate = () => {
    if (!confirmRegen) return setConfirmRegen(true)
    load()
  }

  const publish = async () => {
    if (!confirmPublish) return setConfirmPublish(true)
    setPublishing(true)
    setError(null)
    setNotice(null)
    try {
      await api.publishReview(workspace, text, event)
      setNotice('Published ✓')
      setPublished(true)
    } catch (e) {
      setError(String(e))
    }
    setConfirmPublish(false)
    setPublishing(false)
  }

  const eventLabel = EVENTS.find((e) => e.value === event)?.label.toLowerCase()
  const blank = !text.trim()

  return (
    <div className="modal" onClick={close}>
      <div className="modal-body" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <strong>Review report</strong>
          <div className="tabs">
            <button className={tab === 'edit' ? 'on' : ''} onClick={() => setTab('edit')}>
              Edit
            </button>
            <button className={tab === 'preview' ? 'on' : ''} onClick={() => setTab('preview')}>
              Preview
            </button>
          </div>
          {report && <span className={`pill verdict-${report.verdict}`}>{report.verdict.replace('_', ' ')}</span>}
          <button className="x" onClick={close} title={dirty ? 'Close (discards edits)' : 'Close'}>
            ×
          </button>
        </div>
        {confirmClose && (
          <div className="banner error">Unsaved edits — press Esc again or click × again to discard them.</div>
        )}
        {error && <div className="banner error git-msg">{error}</div>}
        {notice && <div className="banner ok">{notice}</div>}
        {loading ? (
          <div className="report-body muted">
            <span className="spinner" /> Loading report…
          </div>
        ) : !report ? (
          <div className="report-body muted">No report available.</div>
        ) : tab === 'edit' ? (
          <textarea
            className="report-edit"
            value={text}
            onChange={(e) => edit(e.target.value)}
            placeholder="The report is empty. Write the review here."
            spellCheck={false}
          />
        ) : (
          <div className="report-body">
            {blank ? (
              <span className="muted">(empty)</span>
            ) : (
              <div className="md" dangerouslySetInnerHTML={{ __html: md(text) }} />
            )}
          </div>
        )}
        <div className="report-actions">
          <button onClick={copy} disabled={loading || blank}>
            {copied ? 'Copied' : 'Copy'}
          </button>
          <button onClick={download} disabled={loading || blank}>
            Download .md
          </button>
          <button
            className={confirmRegen ? 'danger' : ''}
            onClick={regenerate}
            onBlur={() => setConfirmRegen(false)}
            disabled={loading || publishing}
            title="Rebuild the report from the current review state, discarding edits"
          >
            {confirmRegen ? 'Confirm: discard edits' : 'Regenerate'}
          </button>
          {report?.can_publish && (
            <span className="publish">
              <select
                value={event}
                disabled={publishing}
                onChange={(e) => {
                  setEvent(e.target.value as ReviewEvent)
                  setConfirmPublish(false)
                  setPublished(false)
                }}
              >
                {EVENTS.map((e) => (
                  <option key={e.value} value={e.value}>
                    {e.label}
                  </option>
                ))}
              </select>
              <button
                className={confirmPublish ? 'danger' : ''}
                onClick={publish}
                disabled={loading || publishing || published || blank}
              >
                {publishing ? 'Publishing…' : published ? 'Published ✓' : confirmPublish ? `Confirm: publish as ${eventLabel}` : 'Publish to GitHub…'}
              </button>
            </span>
          )}
        </div>
      </div>
    </div>
  )
}
