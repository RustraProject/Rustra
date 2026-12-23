import { asset, base, example, github, groups, href, pages, rust, run, version } from './pages.mjs'
import { codePanel, copy, esc, icon } from './markdown.mjs'
import { stack } from './illustration.mjs'

const link = (slug, text, cls = '') => `<a class="${cls}" href="${href(slug)}">${text}</a>`

function header(page) {
  const logo = `<img class="light-logo" width="116" height="31" alt="Rustra" src="${asset('rustra.svg')}">
    <img class="dark-logo" width="116" height="31" alt="Rustra" src="${asset('rustra-dark.svg')}">`
  return `<a class="skip" href="#main">Skip to content</a>
    <header><div class="top">
      <button class="menu" aria-label="Open navigation" aria-expanded="false" aria-controls="sidebar">${icon('menu', 21)}</button>
      ${link('', logo, 'brand')}
      <button class="search" aria-keyshortcuts="Control+k Meta+k /">
        ${icon('search')}<span>Search docs...</span><kbd aria-hidden="true">Ctrl K</kbd>
      </button>
      <nav class="tabs" aria-label="Main">
        ${link('', 'Documentation', page.slug !== 'examples' ? 'current' : '')}
        ${link('examples', 'Examples', page.slug === 'examples' ? 'current' : '')}
        <a href="${github}">GitHub ${icon('arrow-up-right', 15)}</a>
      </nav>
      <div class="theme-wrap"><button id="theme" aria-label="Switch color theme">${icon('sun', 20)}${icon('moon', 20)}</button></div>
    </div></header>`
}

function sidebar(page) {
  return `<div class="scrim"></div>
  <nav aria-label="Guides" id="sidebar">
    <div class="mobile-title">Documentation <button aria-label="Close navigation" class="close-menu">${icon('x')}</button></div>
    ${groups.map(([group, entries]) => `<div class="group">
      <div class="group-name">${group}</div>
      ${entries.map(([slug, label, name]) =>
        `<a href="${href(slug)}"${slug === page.slug ? ' aria-current="page"' : ''}>${icon(name, 17)}${label}</a>`).join('')}
    </div>`).join('')}
    <a class="repo" href="${github}">${icon('git-branch')} GitHub ${icon('arrow-up-right', 15)}</a>
  </nav>`
}

function demo() {
  const demos = [
    ['lib.rs', 'file-code', 'rust', example],
    ['Run', 'terminal', 'sh', run],
    ['Request', 'arrow-up-right', 'sh', 'curl -i http://127.0.0.1:8080/hello\n# HTTP/1.1 200 OK\n# Hello, Rustra!'],
  ]
  return `<div class="snippet demo">
    <div class="bar"><div role="tablist" aria-label="Hello service">
      ${demos.map(([label, name], i) => `<button type="button" role="tab" id="tab-${i}" aria-selected="${!i}" aria-controls="panel-${i}" tabindex="${i ? -1 : 0}">${icon(name, 16)}${label}</button>`).join('')}
    </div>${copy}</div>
    ${demos.map(([, , lang, text], i) => `<div role="tabpanel" id="panel-${i}" aria-labelledby="tab-${i}"${i ? ' hidden' : ''}>${codePanel(text, lang)}</div>`).join('')}
  </div>`
}

export function home() {
  const guides = [
    ['http', 'Validate request data and handle HTTP errors.'],
    ['composition', 'Wire services and define controller routes.'],
    ['postgres', 'Manage connections and transactions.'],
    ['contracts', 'Describe your API and generate clients.'],
    ['security', 'Protect endpoints with access policies.'],
    ['observability', 'Trace requests and collect metrics.'],
  ]
  return `<div class="home">
    <section class="intro">
      <div class="intro-text">
        <div class="meta"><span class="version">v${version}</span> Rust ${rust}+</div>
        <h1>Rustra Docs</h1>
        <p>A modular Rust framework for backend services. Start with one HTTP route and add features as you need them.</p>
        <div class="actions">
          ${link('quickstart', 'Quickstart ' + icon('arrow-right', 17), 'primary')}
          ${link('examples', icon('code-xml') + ' View examples', 'secondary')}
        </div>
      </div>
      ${stack()}
    </section>
    <section class="first" aria-labelledby="your-first-route">
      <div class="row"><h2 id="your-first-route">Your first route</h2>
      <a class="source" href="${github}/blob/main/examples/hello/src/lib.rs">View source ${icon('arrow-up-right', 15)}</a></div>
      <p>Register a handler for <code>GET /hello</code> and a liveness check in a single app.</p>
      ${demo()}
      <noscript><p>Follow the ${link('quickstart', 'quickstart')} to run and test the service.</p></noscript>
    </section>
    <section class="explore" aria-labelledby="guides">
      <h2 id="guides">Explore the guides</h2>
      <div class="guides">${guides.map(([slug, summary]) => {
        const page = pages.find(p => p.slug === slug)
        return link(slug, `${icon(page.icon, 21)}<h3>${page.label}</h3><p>${summary}</p>`)
      }).join('')}</div>
    </section>
  </div>`
}

function toc(items) {
  return items.map(({ label, id }) => `<a href="#${id}">${esc(label)}</a>`).join('')
}
export function article(page, content) {
  const index = pages.indexOf(page)
  const { title, html, toc: items } = content
  return `<div class="reading${items.length ? '' : ' solo'}">
    <article>
      <div class="crumb">${link('', 'Docs')} ${icon('chevron-right', 14)} ${page.group}</div>
      <h1>${esc(title)}</h1>
      ${items.length ? `<details><summary>On this page</summary>${toc(items)}</details>` : ''}
      <div class="prose">${html}</div>
      <a class="source" href="${github}/blob/main/${page.file}">${icon('file-text', 16)} View page source ${icon('arrow-up-right', 14)}</a>
      <nav class="pager" aria-label="Adjacent guides">
        ${[pages[index-1], pages[index+1]].map((p, i) => p ? link(p.slug, `<span>${i ? 'Next' : 'Previous'}</span><b>${i ? '' : icon('arrow-left', 16)} ${p.label} ${i ? icon('arrow-right', 16) : ''}</b>`, i ? 'next' : 'prev') : '').join('')}
      </nav>
    </article>
    ${items.length ? `<aside aria-label="On this page"><div>${icon('list', 16)} On this page</div>${toc(items)}</aside>` : ''}
  </div>`
}
const dialog = `<dialog aria-label="Search documentation">
  <div class="query">${icon('search', 20)}<input type="search" maxlength="160" autocomplete="off" placeholder="Search guides and code" aria-label="Search guides and code" autofocus><button class="close" aria-label="Close search">Close</button></div>
  <p id="status" role="status"></p><div id="results"></div>
  <div class="hints"><span>↑ ↓ Navigate</span><span>Enter Open</span><span>Esc Close</span></div>
</dialog>`

export function layout(page, title, description, body) {
  return `<!doctype html>
<html lang="en" data-rustra-theme="light" data-base="${base}">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${esc(title)} · Rustra Docs</title>
  <meta name="description" content="${esc(description)}">
  <meta property="og:title" content="${esc(title)} · Rustra Docs">
  <meta property="og:description" content="${esc(description)}">
  <meta property="og:image" content="https://rustraproject.github.io${asset('social-preview.png')}">
  <link rel="icon" href="${asset('favicon.svg')}" type="image/svg+xml">
  <link rel="alternate icon" href="${asset('favicon.ico')}">
  <link rel="apple-touch-icon" href="${asset('apple-touch-icon.png')}">
  <link rel="preload" as="font" href="${asset('inter.woff2')}" type="font/woff2" crossorigin>
  <script>
    let mode
    try { mode = localStorage.getItem('rustra-theme') } catch {}
    document.documentElement.dataset.rustraTheme = ['dark', 'light'].includes(mode)
      ? mode : matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
  </script>
  <link rel="stylesheet" href="${asset('brand.css')}">
  <link rel="stylesheet" href="${asset('site.css')}">
  <script src="${asset('app.js')}" defer></script>
  <noscript><style>.search,.theme-wrap,.menu,.copy,.demo .bar,.mobile-title{display:none!important}#sidebar{position:static!important;display:block!important;width:auto!important;max-height:14rem!important;visibility:visible!important;transform:none!important}.frame{display:block!important}</style></noscript>
</head>
<body>
  ${header(page)}
  <div class="frame">
    ${sidebar(page)}
    <main id="main" tabindex="-1">
      ${body}
      <footer><span>Rustra v${version} · Development preview</span>
      <a href="${github}/blob/main/LICENSE-MIT">MIT</a> or <a href="${github}/blob/main/LICENSE-APACHE">Apache-2.0</a></footer>
    </main>
  </div>
  ${dialog}
</body>
</html>\n`
}
