import MarkdownIt from 'markdown-it'
import hljs from 'highlight.js'
import { posix } from 'node:path'
import { existsSync, statSync } from 'node:fs'
import { github, pages, root, href, read, example } from './pages.mjs'

const nodes = JSON.parse(read('site/node_modules/lucide-static/icon-nodes.json'))
const md = new MarkdownIt({ html: false })
export const esc = md.utils.escapeHtml
export function icon(name, size = 18) {
  if (!nodes[name]) throw Error('Missing icon ' + name)
  const inner = nodes[name].map(([tag, attrs]) =>
    `<${tag} ${Object.entries(attrs).map(([k, v]) => `${k}="${esc(v)}"`).join(' ')}/>`).join('')
  return `<svg class="icon" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${inner}</svg>`
}

export function codePanel(text, lang) {
  const clean = text.trimEnd()
  const syntax = { toml: 'ini', sh: 'bash' }[lang] || lang
  const html = syntax && hljs.getLanguage(syntax)
    ? hljs.highlight(clean, { language: syntax, ignoreIllegals: true }).value : esc(clean)
  const nums = clean.split('\n').map((_, i) => i + 1).join('\n')
  return `<pre tabindex="0" aria-label="${esc(lang || 'Plain text')} code"><span class="numbers" aria-hidden="true">${nums}</span><code>${html}</code></pre>`
}
export const copy = `<button type="button" class="copy" aria-label="Copy code" title="Copy code">${icon('copy', 16)}<span aria-live="polite"></span></button>`
md.renderer.rules.fence = (tokens, i) => {
  const { info, content } = tokens[i]
  const lang = info.trim().split(/\s+/)[0]
  return `<div class="snippet"><div class="bar"><span>${esc(lang || 'text')}</span>${copy}</div>${codePanel(content, lang)}</div>`
}
md.renderer.rules.table_open = () => '<div class="scroll" tabindex="0" role="region" aria-label="Scrollable table"><table>'
md.renderer.rules.table_close = () => '</table></div>'
md.renderer.rules.image = () => { throw Error('Review and bundle image assets before publication') }

function rewrite(link, file) {
  if (/^(?:https?:|mailto:|#)/.test(link)) return link
  const [target, fragment] = link.split('#')
  const repoPath = posix.join(posix.dirname(file), decodeURIComponent(target))
  const hash = fragment ? '#' + fragment : ''
  const page = pages.find(p => p.file === repoPath)
  if (page) return href(page.slug) + hash
  const path = root + '/' + repoPath
  if (repoPath.startsWith('..') || !existsSync(path)) throw Error(`Broken link in ${file}: ${link}`)
  return `${github}/${statSync(path).isDirectory() ? 'tree' : 'blob'}/main/${repoPath}${hash}`
}

export function renderPage(page) {
  const source = read(page.file).replace('<!-- hello-source -->', '\x60\x60\x60rust\n' + example + '\n\x60\x60\x60')
  const tokens = md.parse(source, {})
  if (tokens[0].tag !== 'h1') throw Error('Missing title in ' + page.file)
  const title = tokens[1].content
  const toc = []
  const sections = [{ title: page.label, path: href(page.slug), detail: title }]
  const used = new Set()
  for (const [i, token] of tokens.entries()) {
    if (token.type === 'heading_open' && token.tag !== 'h1') {
      const label = tokens[i + 1].content.replaceAll('\x60', '')
      let id = label.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')
      while (used.has(id)) id += '-2'
      used.add(id)
      token.attrSet('id', id)
      if (token.tag === 'h2') {
        toc.push({ id, label })
        sections.push({ title: page.label, detail: label, path: href(page.slug) + '#' + id })
      }
    }
    for (const child of token.children ?? []) {
      if (child.type === 'link_open') child.attrSet('href', rewrite(child.attrGet('href'), page.file))
    }
    if (token.type === 'inline' || token.type === 'fence') {
      const current = sections.at(-1)
      current.text = ((current.text ?? '') + ' ' + token.content).trim()
    }
  }
  const description = tokens[tokens.findIndex(t => t.type === 'paragraph_open') + 1]?.content || title
  return { title, toc, sections, description: description.replace(/[\x60*]/g, '').slice(0, 155),
    html: md.renderer.render(tokens.slice(3), md.options, {}) }
}
