import { useEffect, useState } from 'react'
import { api } from '../api'

interface Props {
  workspace: string
  path: string
  onClose: () => void
}

export default function DiffViewer({ workspace, path, onClose }: Props) {
  const [text, setText] = useState<string | null>(null)
  const [mode, setMode] = useState<'diff' | 'file'>('diff')

  useEffect(() => {
    setText(null)
    const p = mode === 'diff' ? api.diff(workspace, path).then((r) => r.diff) : api.file(workspace, path).then((r) => r.content)
    p.then((t) => setText(t || (mode === 'diff' ? '(no changes in this file)' : '(empty)'))).catch((e) => setText(String(e)))
  }, [workspace, path, mode])

  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', k)
    return () => window.removeEventListener('keydown', k)
  }, [onClose])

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
            : text.split('\n').map((l, i) => (
                <div
                  key={i}
                  className={
                    mode !== 'diff'
                      ? ''
                      : l.startsWith('+') && !l.startsWith('+++')
                        ? 'add'
                        : l.startsWith('-') && !l.startsWith('---')
                          ? 'del'
                          : l.startsWith('@@')
                            ? 'hunk'
                            : ''
                  }
                >
                  {l || ' '}
                </div>
              ))}
        </pre>
      </div>
    </div>
  )
}
