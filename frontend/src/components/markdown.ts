import { Marked } from 'marked'

const esc = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`)

/** Only web, mail and in-page links; `javascript:`, `data:`, relative paths etc. are refused. */
export const safeUrl = (href: string | null | undefined) => {
  // eslint-disable-next-line no-control-regex
  const h = (href ?? '').replace(/[\u0000- \u007f]/g, '')
  return /^(https?:|mailto:|#)/i.test(h)
}

// Agent output can quote untrusted PR content: never let raw HTML through,
// never render script-capable links, and never load remote images (tracking beacons).
const marked = new Marked({
  gfm: true,
  breaks: true,
  renderer: {
    html: ({ text }) => esc(text),
    link({ href, tokens }) {
      if (safeUrl(href)) return false // default rendering
      return this.parser.parseInline(tokens)
    },
    image({ href, text }) {
      const label = esc(text || 'image')
      return safeUrl(href) && !href.startsWith('#') ? `<a href="${esc(href)}">🖼 ${label}</a>` : label
    },
  },
})

export const md = (s: string) => marked.parse(s, { async: false }) as string
