import type { CheckItem, Checklist as TChecklist } from '../types'

interface Props {
  checklist: TChecklist | null
  onReset: () => void
  onAsk: (item: CheckItem) => void
}

export default function Checklist({ checklist, onReset, onAsk }: Props) {
  const items = checklist?.items ?? []
  const yes = items.filter((i) => i.status === 'yes').length
  const no = items.filter((i) => i.status === 'no').length
  const verdict =
    items.length === 0 ? '' : no > 0 ? 'Not ready' : yes === items.length ? 'Ready to approve' : 'In progress'

  return (
    <aside className="checklist">
      <div className="pane-head">
        Review checklist
        <button className="link" onClick={onReset} title="Reset all items to unknown">
          reset
        </button>
      </div>
      {items.length > 0 && (
        <div className={`verdict ${no > 0 ? 'bad' : yes === items.length ? 'good' : ''}`}>
          {verdict} · {yes}/{items.length}
        </div>
      )}
      <ul>
        {items.map((it) => (
          <li key={it.id} className={`check st-${it.status}`} title={it.hint} onClick={() => onAsk(it)}>
            <div className="check-row">
              <span className="check-label">{it.label}</span>
              <span className={`pill ${it.status}`}>{it.status === 'unknown' ? '?' : it.status}</span>
            </div>
            {it.note && <div className="check-note">{it.note}</div>}
          </li>
        ))}
      </ul>
    </aside>
  )
}
