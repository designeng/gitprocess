import { useEffect, useRef, useState } from 'react'
import type { ChatEvent } from '../types'
import { md } from './markdown'

interface Props {
  events: ChatEvent[]
  busy: boolean
  selectedLabel?: string
  /** "path:line" of a diff line the next message is about. */
  lineLabel?: string
  onClearContext?: () => void
  onSend: (text: string) => void
  onStop: () => void
}

export default function Chat({ events, busy, selectedLabel, lineLabel, onClearContext, onSend, onStop }: Props) {
  const [text, setText] = useState('')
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
            <span className="spinner" /> working…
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
