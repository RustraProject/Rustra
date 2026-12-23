import assert from 'node:assert/strict'
import { test } from 'node:test'
import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { base, example, href, output, pages, read, run, version } from './pages.mjs'

const file = name => readFileSync(join(output, name), 'utf8')
const all = readdirSync(output, { recursive: true, withFileTypes: true })
const html = new Map(pages.map(page => [href(page.slug), file(page.slug + '/index.html')]))
html.set(base + '404.html', file('404.html'))
const search = JSON.parse(file('assets/search.json'))

function verifyLink(value) {
  if (/^(https?:|mailto:)/.test(value)) return
  const [path, fragment] = value.split('#')
  assert.ok(path.startsWith(base), 'Outside Pages base: ' + value)
  if (html.has(path)) {
    if (fragment) assert.ok(html.get(path).includes('id="' + fragment + '"'), value)
  } else {
    assert.ok(path.startsWith(base + 'assets/'), value)
    assert.ok(file(path.slice(base.length)).length, value)
  }
}

test('published files are limited to public pages and site assets', () => {
  const expected = new Set(['.nojekyll', '404.html', 'sitemap.xml',
    ...pages.map(p => (p.slug ? p.slug + '/' : '') + 'index.html'),
    ...['app.js', 'brand.css', 'site.css', 'inter.woff2', 'inter-license.txt', 'lucide-license.txt',
      'favicon.svg', 'favicon.ico', 'apple-touch-icon.png', 'rustra.svg', 'rustra-dark.svg',
      'social-preview.png', 'search.json'].map(f => 'assets/' + f)])
  for (const f of all) {
    assert.ok(!f.isSymbolicLink())
    if (f.isFile()) {
      const rel = join(f.parentPath, f.name).slice(output.length + 1).replaceAll('\\', '/')
      assert.ok(expected.delete(rel), 'Unexpected output: ' + rel)
    }
  }
  assert.equal(expected.size, 0)
  assert.doesNotMatch([...html.values(), JSON.stringify(search)].join(''), /REPORT-G0|Rustra-Codex|docs\/STATUS\.md|file:\/\/|[A-Z]:\\Users\\/i)
})

test('all pages have a single heading and unique IDs with working links, media and anchors', () => {
  assert.equal(html.size, pages.length + 1)
  for (const [path, body] of html) {
    assert.equal(body.match(/<h1>/g)?.length, 1, path)
    assert.match(body, /<html lang="en"/)
    const ids = [...body.matchAll(/ id="([^"]+)"/g)].map(m => m[1])
    assert.equal(ids.length, new Set(ids).size, path)
    for (const m of body.matchAll(/ (?:href|src)="([^"]+)"/g)) {
      verifyLink(m[1].startsWith('#') ? path + m[1] : m[1])
    }
    for (const m of body.matchAll(/ aria-(?:controls|labelledby)="([^"]+)"/g)) assert.ok(ids.includes(m[1]), m[1])
    if (!path.endsWith('.html')) {
      assert.ok(body.includes('href="' + path + '" aria-current="page"'))
      assert.ok(file('sitemap.xml').includes(path + '</loc>'))
    }
  }
})
test('section search covers every guide and destination', () => {
  for (const p of pages) assert.ok(search.some(s => s.path === href(p.slug)), p.label)
  for (const item of search) verifyLink(item.path)
  assert.ok(search.some(s => s.detail === 'Run the service' && s.text.includes(run)))
  assert.ok(search.some(s => s.text.includes('WebSocket')))
})
test('version, demo and quickstart track the working Rust example', () => {
  assert.ok(html.get(base).includes('v' + version))
  for (const path of [base, href('quickstart')]) {
    const code = html.get(path).replaceAll(/<[^>]+>/g, '').replaceAll('&quot;', '"').replaceAll('&gt;', '>')
    assert.ok(code.includes(example))
    assert.ok(code.includes(run))
  }
  assert.equal(file('assets/rustra.svg'), read('brand/svg/rustra.svg'))
  assert.equal(file('assets/rustra-dark.svg'), read('brand/svg/rustra-dark.svg'))
})
