import { copyFileSync, existsSync, lstatSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { asset, base, example, href, output, pages, root, run } from './pages.mjs'
import { article, home, layout } from './templates.mjs'
import { renderPage } from './markdown.mjs'

// A clean, dedicated destination prevents an old or private file entering the Pages artifact.
if (existsSync(output)) {
  if (lstatSync(output).isSymbolicLink() || !existsSync(join(output, '.nojekyll'))) {
    throw Error('Refusing to overwrite an unknown output directory')
  }
  rmSync(output, { recursive: true })
}
mkdirSync(join(output, 'assets'), { recursive: true })
function write(name, data) {
  writeFileSync(join(output, name), data)
}
write('.nojekyll', '')
const assets = {
  'rustra.svg': 'brand/svg/rustra.svg',
  'rustra-dark.svg': 'brand/svg/rustra-dark.svg',
  'social-preview.png': 'brand/png/social-preview.png',
  'favicon.ico': 'brand/favicon.ico',
  'favicon.svg': 'brand/svg/favicon.svg',
  'apple-touch-icon.png': 'brand/png/apple-touch-icon.png',
  'brand.css': 'brand/brand.css',
  'inter.woff2': 'site/node_modules/@fontsource-variable/inter/files/inter-latin-wght-normal.woff2',
  'inter-license.txt': 'site/node_modules/@fontsource-variable/inter/LICENSE',
  'lucide-license.txt': 'site/node_modules/lucide-static/LICENSE',
  'site.css': 'site/site.css',
  'app.js': 'site/app.js',
}
for (const [file, input] of Object.entries(assets)) copyFileSync(join(root, input), join(output, 'assets', file))

const description = 'Build a backend service with Rustra. Run a local Rust HTTP application, explore the modules and test an example.'
const index = [{ title: 'Introduction', detail: 'Your first route', text: description + ' ' + example + ' ' + run, path: base }]
write('index.html', layout(pages[0], 'Introduction', description, home()))
for (const page of pages.slice(1)) {
  const content = renderPage(page)
  index.push(...content.sections)
  mkdirSync(join(output, page.slug))
  write(page.slug + '/index.html', layout(page, content.title, content.description, article(page, content)))
}
write('assets/search.json', JSON.stringify(index))
const error = `<article class="missing"><div class="meta">404</div><h1>Page not found</h1>
   <p>This guide may have moved. Search the documentation or <a href="${base}">return to the introduction</a>.</p></article>`
write('404.html', layout({}, 'Page not found', 'Find a Rustra guide.', error))
const urls = pages.map(p => `<url><loc>https://rustraproject.github.io${href(p.slug)}</loc></url>`)
write('sitemap.xml', `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">${urls.join('\n')}</urlset>\n`)
console.log(`Built ${pages.length} pages + 404 with ${index.length} sections in ${asset('search.json')}`)
