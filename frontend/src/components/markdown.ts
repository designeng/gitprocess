import { Marked } from 'marked'

const esc = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`)

// Agent output can quote untrusted PR content: never let raw HTML through.
const marked = new Marked({
  gfm: true,
  breaks: true,
  renderer: {
    html: ({ text }) => esc(text),
  },
})

export const md = (s: string) => marked.parse(s, { async: false }) as string
