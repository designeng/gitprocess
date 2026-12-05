import { useEffect, useMemo, useRef, useState } from 'react'
import ELK from 'elkjs/lib/elk.bundled.js'
import type { ElkExtendedEdge, ElkNode, ElkPoint } from 'elkjs/lib/elk-api'
import type { DEdge, DNode, Diagram as TDiagram } from '../types'

const elk = new ELK()

const LEAF_H = 54
const HEADER = 30
const CHAR_W = 7.4

interface Box {
  id: string
  x: number
  y: number
  w: number
  h: number
  depth: number
  node: DNode
  parent: boolean
}
interface Line {
  id: string
  points: ElkPoint[]
  label?: { x: number; y: number; text: string }
  edge: DEdge
}
interface Layout {
  boxes: Box[]
  lines: Line[]
  width: number
  height: number
  key: string
}

function leafWidth(n: DNode) {
  const longest = Math.max(n.label.length, (n.kind ?? '').length * 0.85)
  return Math.max(130, Math.min(260, longest * CHAR_W + 34))
}

function toElk(n: DNode): ElkNode {
  const kids = n.children ?? []
  if (kids.length === 0) return { id: n.id, width: leafWidth(n), height: LEAF_H }
  return {
    id: n.id,
    children: kids.map(toElk),
    layoutOptions: {
      'elk.padding': `[top=${HEADER + 8},left=14,bottom=14,right=14]`,
      'elk.nodeSize.constraints': 'MINIMUM_SIZE',
      'elk.nodeSize.minimum': `(${Math.max(160, n.label.length * CHAR_W + 40)}, 80)`,
    },
  }
}

function collectIds(nodes: DNode[], out: Map<string, DNode>) {
  for (const n of nodes) {
    out.set(n.id, n)
    collectIds(n.children ?? [], out)
  }
}

async function layout(d: TDiagram): Promise<Layout> {
  const byId = new Map<string, DNode>()
  collectIds(d.nodes, byId)
  const edges = d.edges.filter((e) => byId.has(e.from) && byId.has(e.to) && e.from !== e.to)
  const graph: ElkNode = {
    id: 'root',
    layoutOptions: {
      'elk.algorithm': 'layered',
      'elk.direction': 'DOWN',
      'elk.hierarchyHandling': 'INCLUDE_CHILDREN',
      'elk.edgeRouting': 'ORTHOGONAL',
      'elk.spacing.nodeNode': '34',
      'elk.layered.spacing.nodeNodeBetweenLayers': '56',
      'elk.spacing.edgeLabel': '4',
      'elk.layered.nodePlacement.strategy': 'BRANDES_KOEPF',
    },
    children: d.nodes.map(toElk),
    edges: edges.map(
      (e, i): ElkExtendedEdge => ({
        id: e.id ?? `e${i}`,
        sources: [e.from],
        targets: [e.to],
        labels: e.label ? [{ text: e.label, width: e.label.length * 6.4 + 8, height: 16 }] : [],
      }),
    ),
  }
  const res = await elk.layout(graph)

  const boxes: Box[] = []
  const abs = new Map<string, { x: number; y: number }>([['root', { x: 0, y: 0 }]])
  const walk = (n: ElkNode, ox: number, oy: number, depth: number) => {
    for (const c of n.children ?? []) {
      const x = ox + (c.x ?? 0)
      const y = oy + (c.y ?? 0)
      abs.set(c.id, { x, y })
      const node = byId.get(c.id)!
      boxes.push({ id: c.id, x, y, w: c.width ?? 0, h: c.height ?? 0, depth, node, parent: !!c.children?.length })
      walk(c, x, y, depth + 1)
    }
  }
  walk(res, 0, 0, 0)

  const lines: Line[] = []
  ;(res.edges ?? []).forEach((e, i) => {
    const off = abs.get((e as { container?: string }).container ?? 'root') ?? { x: 0, y: 0 }
    const s = e.sections?.[0]
    if (!s) return
    const pts = [s.startPoint, ...(s.bendPoints ?? []), s.endPoint].map((p) => ({ x: p.x + off.x, y: p.y + off.y }))
    const l = e.labels?.[0]
    lines.push({
      id: e.id,
      points: pts,
      edge: edges[i],
      label: l?.text ? { x: (l.x ?? 0) + off.x, y: (l.y ?? 0) + off.y, text: l.text } : undefined,
    })
  })
  const key = [...byId.keys()].sort().join('|')
  return { boxes, lines, width: res.width ?? 0, height: res.height ?? 0, key }
}

interface Props {
  diagram: TDiagram | null
  selected: string | null
  onSelect: (id: string | null) => void
  onMap?: () => void
  mapping?: boolean
}

export default function Diagram({ diagram, selected, onSelect, onMap, mapping }: Props) {
  const [lay, setLay] = useState<Layout | null>(null)
  const [err, setErr] = useState<string | null>(null)
  const [view, setView] = useState({ x: 20, y: 20, k: 1 })
  const wrap = useRef<HTMLDivElement>(null)
  const lastKey = useRef('')
  const drag = useRef<{ x: number; y: number; vx: number; vy: number } | null>(null)

  useEffect(() => {
    if (!diagram?.nodes?.length) {
      setLay(null)
      return
    }
    let cancelled = false
    layout({ nodes: diagram.nodes, edges: diagram.edges ?? [] })
      .then((l) => {
        if (cancelled) return
        setLay(l)
        setErr(null)
        if (l.key !== lastKey.current) {
          lastKey.current = l.key
          fit(l)
        }
      })
      .catch((e) => !cancelled && setErr(String(e)))
    return () => {
      cancelled = true
    }
  }, [diagram])

  const fit = (l: Layout | null = lay) => {
    const el = wrap.current
    if (!l || !el) return
    const pad = 30
    const k = Math.min(1.4, (el.clientWidth - pad * 2) / l.width, (el.clientHeight - pad * 2) / l.height)
    setView({ k, x: (el.clientWidth - l.width * k) / 2, y: Math.max(pad, (el.clientHeight - l.height * k) / 2) })
  }

  // Native listener: React's onWheel is passive and can't preventDefault.
  useEffect(() => {
    const el = wrap.current
    if (!el) return
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      const r = el.getBoundingClientRect()
      const mx = e.clientX - r.left
      const my = e.clientY - r.top
      setView((v) => {
        // Mac conventions: pinch (ctrlKey) or ⌘+wheel zooms, two-finger scroll pans.
        if (!e.ctrlKey && !e.metaKey) return { ...v, x: v.x - e.deltaX, y: v.y - e.deltaY }
        const k = Math.min(3, Math.max(0.15, v.k * Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0025))))
        return { k, x: mx - ((mx - v.x) * k) / v.k, y: my - ((my - v.y) * k) / v.k }
      })
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [])

  const related = useMemo(() => {
    if (!selected || !lay) return null
    const s = new Set<string>([selected])
    for (const l of lay.lines) {
      if (l.edge.from === selected) s.add(l.edge.to)
      if (l.edge.to === selected) s.add(l.edge.from)
    }
    return s
  }, [selected, lay])

  if (!diagram?.nodes?.length) {
    return (
      <div className="diagram empty">
        <p>No diagram yet.</p>
        <p className="muted">The agent draws it into <code>diagram.json</code> as it works.</p>
        {onMap && (
          <button onClick={onMap} disabled={mapping}>
            {mapping ? 'Agent is working…' : '🗺 Map project'}
          </button>
        )}
      </div>
    )
  }

  return (
    <div
      className="diagram"
      ref={wrap}
      onPointerDown={(e) => {
        if ((e.target as Element).closest('.node')) return
        drag.current = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y }
        ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
      }}
      onPointerMove={(e) => {
        const d = drag.current
        if (d) setView((v) => ({ ...v, x: d.vx + e.clientX - d.x, y: d.vy + e.clientY - d.y }))
      }}
      onPointerUp={(e) => {
        const d = drag.current
        drag.current = null
        if (d && Math.abs(e.clientX - d.x) + Math.abs(e.clientY - d.y) < 4) onSelect(null)
      }}
    >
      {err && <div className="banner error">{err}</div>}
      <div className="diagram-tools">
        <button onClick={() => fit()}>Fit</button>
        <button onClick={() => setView((v) => ({ ...v, k: v.k * 1.2 }))}>+</button>
        <button onClick={() => setView((v) => ({ ...v, k: v.k / 1.2 }))}>−</button>
      </div>
      {diagram.title && <div className="diagram-title">{diagram.title}</div>}
      <svg width="100%" height="100%">
        <defs>
          <marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
            <path d="M0,0 L10,5 L0,10 z" className="arrowhead" />
          </marker>
        </defs>
        {lay && (
          <g transform={`translate(${view.x},${view.y}) scale(${view.k})`}>
            {lay.boxes
              .filter((b) => b.parent)
              .map((b) => (
                <g
                  key={b.id}
                  className={`node group st-${b.node.status ?? 'unchanged'} ${selected === b.id ? 'sel' : ''} ${related && !related.has(b.id) ? 'dim' : ''}`}
                  onClick={() => onSelect(b.id)}
                >
                  <rect x={b.x} y={b.y} width={b.w} height={b.h} rx={10} />
                  <text x={b.x + 12} y={b.y + 20} className="group-label">
                    {b.node.label}
                    {b.node.kind && <tspan className="kind"> · {b.node.kind}</tspan>}
                  </text>
                </g>
              ))}
            {lay.lines.map((l) => (
              <g key={l.id} className={`edge st-${l.edge.status ?? 'unchanged'} ${related && !(related.has(l.edge.from) && related.has(l.edge.to) && (l.edge.from === selected || l.edge.to === selected)) ? 'dim' : ''}`}>
                <polyline points={l.points.map((p) => `${p.x},${p.y}`).join(' ')} markerEnd="url(#arrow)" />
                {l.label && (
                  <text x={l.label.x + 4} y={l.label.y + 12} className="edge-label">
                    {l.label.text}
                  </text>
                )}
              </g>
            ))}
            {lay.boxes
              .filter((b) => !b.parent)
              .map((b) => (
                <g
                  key={b.id}
                  className={`node leaf st-${b.node.status ?? 'unchanged'} ${selected === b.id ? 'sel' : ''} ${related && !related.has(b.id) ? 'dim' : ''}`}
                  onClick={() => onSelect(b.id)}
                >
                  <rect x={b.x} y={b.y} width={b.w} height={b.h} rx={8} />
                  <text x={b.x + b.w / 2} y={b.y + (b.node.kind ? 23 : 31)} textAnchor="middle" className="leaf-label">
                    {b.node.label}
                  </text>
                  {b.node.kind && (
                    <text x={b.x + b.w / 2} y={b.y + 41} textAnchor="middle" className="kind">
                      {b.node.kind}
                    </text>
                  )}
                  {(b.node.files?.length ?? 0) > 0 && (
                    <text x={b.x + b.w - 6} y={b.y + b.h - 5} textAnchor="end" className="badge">
                      {b.node.files!.length} file{b.node.files!.length > 1 ? 's' : ''}
                    </text>
                  )}
                </g>
              ))}
          </g>
        )}
      </svg>
    </div>
  )
}
