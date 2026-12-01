import type { DNode } from '../types'
import { md } from './markdown'

interface Props {
  node: DNode
  onClose: () => void
  onFile: (path: string) => void
  onAsk: () => void
}

export default function Details({ node, onClose, onFile, onAsk }: Props) {
  return (
    <section className="details">
      <div className="details-head">
        <span className={`chip st-${node.status ?? 'unchanged'}`}>{node.status ?? 'unchanged'}</span>
        <strong>{node.label}</strong>
        {node.kind && <span className="muted"> · {node.kind}</span>}
        <button className="x" onClick={onClose}>
          ×
        </button>
      </div>
      {node.description && <div className="md" dangerouslySetInnerHTML={{ __html: md(node.description) }} />}
      {(node.files?.length ?? 0) > 0 && (
        <ul className="files">
          {node.files!.map((f) => (
            <li key={f.path} onClick={() => onFile(f.path)}>
              <code>{f.path}</code>
              {f.note && <span className="muted"> · {f.note}</span>}
            </li>
          ))}
        </ul>
      )}
      <button className="link" onClick={onAsk}>
        Break down into sub-boxes →
      </button>
    </section>
  )
}
