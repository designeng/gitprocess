import { useEffect, useState } from 'react'
import { api } from '../api'
import type { LineContext } from '../types'

interface Props {
  workspace: string
  path: string
  onClose: () => void
  onAskLine?: (ctx: LineContext) => void
}

export interface NumberedLine {
  text: string
  kind: 'add' | 'del' | 'hunk' | 'header' | 'ctx'
  /** New-file line number, or the old-file one for removed lines; absent for headers. */
  line?: number
  side?: 'new' | 'old'
}

const HUNK = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/

/**
 * Line numbers for a unified diff, taken from its hunk headers. Removed lines
 * carry their old-file number; everything outside a hunk body is a header.
 */
export function numberDiffLines(text: string): NumberedLine[] {
  let oldN = 0
  let newN = 0
  // Lines still expected on each side of the current hunk.
  let oldLeft = 0
  let newLeft = 0
  return text.split('\n').map((l): NumberedLine => {
    const h = HUNK.exec(l)
    if (h) {
      oldN = Number(h[1])
      newN = Number(h[3])
      oldLeft = h[2] === undefined ? 1 : Number(h[2])
      newLeft = h[4] === undefined ? 1 : Number(h[4])
      return { text: l, kind: 'hunk' }
    }
    if (oldLeft <= 0 && newLeft <= 0) return { text: l, kind: 'header' }
    if (l.startsWith('+')) {
      newLeft--
      return { text: l, kind: 'add', line: newN++, side: 'new' }
    }
    if (l.startsWith('-')) {
      oldLeft--
      return { text: l, kind: 'del', line: oldN++, side: 'old' }
    }
    if (l.startsWith(' ') || l === '') {
      oldLeft--
      newLeft--
      oldN++
      return { text: l, kind: 'ctx', line: newN++, side: 'new' }
    }
    // "\ No newline at end of file" and anything unexpected
    return { text: l, kind: 'header' }
  })
}

export default function DiffViewer({ workspace, path, onClose, onAskLine }: Props) {
  const [text, setText] = useState<string | null>(null)
  const [mode, setMode] = useState<'diff' | 'file'>('diff')
  const [numbered, setNumbered] = useState(false)

  useEffect(() => {
    setText(null)
    setNumbered(false)
    const p = mode === 'diff' ? api.diff(workspace, path).then((r) => r.diff) : api.file(workspace, path).then((r) => r.content)
    p.then((t) => {
      setText(t || (mode === 'diff' ? '(no changes in this file)' : '(empty)'))
      setNumbered(!!t)
    }).catch((e) => setText(String(e)))
  }, [workspace, path, mode])

  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', k)
    return () => window.removeEventListener('keydown', k)
  }, [onClose])

  const lines: NumberedLine[] =
    text === null
      ? []
      : !numbered
        ? [{ text, kind: 'header' }]
        : mode === 'diff'
          ? numberDiffLines(text)
          : text
              .replace(/\n$/, '')
              .split('\n')
              .map((l, i) => ({ text: l, kind: 'ctx', line: i + 1, side: 'new' }))

  const ask = (l: NumberedLine) =>
    onAskLine?.({
      path,
      line: l.line!,
      side: l.side!,
      // Array.from: don't cut a surrogate pair in half
      code: Array.from((mode === 'diff' ? l.text.slice(1) : l.text).trim()).slice(0, 300).join(''),
    })

  return (
    <div className="modal" onClick={onClose}>
      <div className="modal-body" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <code>{path}</code>
          <div className="tabs">
            <button className={mode === 'diff' ? 'on' : ''} onClick={() => setMode('diff')}>
              Diff
            </button>
            <button className={mode === 'file' ? 'on' : ''} onClick={() => setMode('file')}>
              File
            </button>
          </div>
          <button className="x" onClick={onClose}>
            ×
          </button>
        </div>
        <pre className="code">
          {text === null
            ? 'Loading…'
            : lines.map((l, i) => (
                <div key={i} className={`${mode === 'diff' && l.kind !== 'ctx' && l.kind !== 'header' ? l.kind : ''} cl`}>
                  <span className="ln">{l.line ?? ''}</span>
                  {l.text || ' '}
                  {l.line !== undefined && onAskLine && (
                    <button className="ask" onClick={() => ask(l)} title="Ask the agent about this line">
                      Ask
                    </button>
                  )}
                </div>
              ))}
        </pre>
      </div>
    </div>
  )
}
