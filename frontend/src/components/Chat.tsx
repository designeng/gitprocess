import { useEffect, useRef, useState } from 'react'
import { api } from '../api'
import { MODEL_ALIASES, type ChatEvent } from '../types'
import { md } from './markdown'

interface Props {
  workspace: string
  events: ChatEvent[]
  busy: boolean
  /** Waiting for a free agent slot (too many agents at once). */
  queued?: boolean
  selectedLabel?: string
  /** "path:line" of a diff line the next message is about. */
  lineLabel?: string
  onClearContext?: () => void
  onSend: (text: string) => void
  onStop: () => void
}

export function modelLabel(alias: string): string {
  return alias.charAt(0).toUpperCase() + alias.slice(1)
}

export default function Chat({ workspace, events, busy, queued, selectedLabel, lineLabel, onClearContext, onSend, onStop }: Props) {
  const [text, setText] = useState('')
  const [model, setModel] = useState('')
  const [modelError, setModelError] = useState<string | null>(null)

  useEffect(() => {
    let live = true
    setModel('')
    setModelError(null)
    api
      .settings(workspace)
      .then((s) => live && setModel(s.model ?? ''))
      .catch((e) => live && setModelError(String(e.message ?? e)))
    return () => {
      live = false
    }
  }, [workspace])

  const changeModel = async (value: string) => {
    const prev = model
    setModel(value)
    setModelError(null)
    try {
      const s = await api.setSettings(workspace, { model: value || null })
      setModel(s.model ?? '')
    } catch (e) {
      setModel(prev)
      setModelError(String((e as Error).message ?? e))
    }
  }
  const [showTools, setShowTools] = useState(false)
  const end = useRef<HTMLDivElement>(null)
  const input = useRef<HTMLTextAreaElement>(null)

  useEffect(() => {
    end.current?.scrollIntoView({ block: 'end' })
  }, [events.length, busy])

  useEffect(() => {
    if (lineLabel) input.current?.focus()
  }, [lineLabel])

  const submit = () => {
    const t = text.trim()
    if (!t || busy) return
    onSend(t)
    setText('')
  }

  const visible = events.filter((e) => showTools || e.role !== 'tool')
  const hiddenTools = events.length - visible.length

  return (
    <aside className="chat">
      <div className="pane-head">
        Chat
        <span className="model-prefix">Model:</span>
        <select
          className="model-select"
          value={model}
          disabled={busy}
          onChange={(e) => changeModel(e.target.value)}
          title={modelError ?? 'Model for the next message'}
          aria-label="Model"
        >
          <option value="">Default model</option>
          {MODEL_ALIASES.map((m) => (
            <option key={m} value={m}>
              {modelLabel(m)}
            </option>
          ))}
        </select>
        <label className="toggle">
          <input type="checkbox" checked={showTools} onChange={(e) => setShowTools(e.target.checked)} /> tool calls
          {hiddenTools > 0 && !showTools && <span className="muted"> ({hiddenTools})</span>}
        </label>
      </div>
      <div className="messages">
        {visible.map((e, i) =>
          e.role === 'tool' ? (
            <div key={i} className="msg tool">
              <span className="tool-name">{e.tool}</span> {e.text}
            </div>
          ) : e.role === 'assistant' ? (
            <div key={i} className="msg assistant md" dangerouslySetInnerHTML={{ __html: md(e.text) }} />
          ) : (
            <div key={i} className={`msg ${e.role}`}>
              {e.text}
            </div>
          ),
        )}
        {busy && (
          <div className="msg system">
            <span className="spinner" /> {queued ? 'queued: waiting for another agent to finish…' : 'working…'}
          </div>
        )}
        <div ref={end} />
      </div>
      <div className="composer">
        {(selectedLabel || lineLabel) && (
          <div className="ctx">
            about: {[selectedLabel, lineLabel].filter(Boolean).join(' · ')}
            {onClearContext && lineLabel && (
              <button className="x" onClick={onClearContext} title="Forget the line">
                ×
              </button>
            )}
          </div>
        )}
        <textarea
          ref={input}
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder={busy ? 'Agent is working…' : 'Ask about the change, or tell the app to change itself…'}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault()
              submit()
            }
          }}
          rows={3}
        />
        <div className="composer-actions">
          {busy ? (
            <button className="stop" onClick={onStop}>
              Stop
            </button>
          ) : (
            <button onClick={submit} disabled={!text.trim()}>
              Send ⏎
            </button>
          )}
        </div>
      </div>
    </aside>
  )
}
