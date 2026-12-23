const $ = selector => document.querySelector(selector)
const all = selector => [...document.querySelectorAll(selector)]
const root = document.documentElement
const theme = $('#theme')
function appearance(mode) {
  root.dataset.rustraTheme = mode
  theme.title = 'Use ' + (mode === 'dark' ? 'light' : 'dark') + ' theme'
  theme.setAttribute('aria-label', theme.title)
}
appearance(root.dataset.rustraTheme || 'light')
theme.onclick = () => {
  appearance(root.dataset.rustraTheme === 'dark' ? 'light' : 'dark')
  try { localStorage.setItem('rustra-theme', root.dataset.rustraTheme) } catch { /* Session only */ }
}

// On narrow screens the navigation temporarily owns keyboard focus.
const menu = $('.menu')
const sidebar = $('#sidebar')
const narrow = matchMedia('(max-width: 900px)')
const active = $('#sidebar [aria-current]')
function revealActive() {
  if (!active) return
  const { top, bottom } = active.getBoundingClientRect()
  if (bottom > innerHeight || top < 65) sidebar.scrollTop = active.offsetTop - 140
}
function navigation(open) {
  const wasOpen = root.classList.contains('open')
  root.classList.toggle('open', open)
  menu.setAttribute('aria-expanded', open)
  for (const element of [$('header'), $('main'), $('.skip')]) element.inert = open
  if (open) {
    $('.close-menu').focus()
    revealActive()
  } else if (wasOpen && narrow.matches) menu.focus()
}
if (!narrow.matches) revealActive()
menu.onclick = () => navigation(true)
$('.scrim').onclick = $('.close-menu').onclick = () => navigation(false)
narrow.onchange = () => navigation(false)
sidebar.addEventListener('keydown', e => {
  if (e.key !== 'Tab' || !narrow.matches) return
  const first = $('.close-menu')
  const last = $('#sidebar .repo')
  if ((e.target === first && e.shiftKey) || (e.target === last && !e.shiftKey)) {
    e.preventDefault()
    const focusTarget = e.shiftKey ? last : first
    focusTarget.focus()
  }
})

const dialog = $('dialog')
const input = $('.query input')
const statusText = $('#status')
const results = $('#results')
const titles = all('.group a').map(a => ({ title: a.textContent.trim(), path: a.pathname, detail: '' }))
let sections = titles
let state = 'idle'

function search() {
  const words = input.value.toLowerCase().trim().split(/\s+/).filter(Boolean)
  const ranked = []
  for (const item of words.length ? sections : titles) {
    const title = item.title.toLowerCase()
    const heading = item.detail.toLowerCase()
    const text = (item.text || '').toLowerCase()
    if (!words.every(w => title.includes(w) || heading.includes(w) || text.includes(w))) continue
    const score = words.reduce((n, w) => n + (title.includes(w) ? 4 : 0) + (heading.includes(w) ? 3 : 0), 0)
    ranked.push({ item, score })
  }
  results.replaceChildren()
  ranked.sort((a, b) => b.score - a.score)
  for (const { item } of ranked.slice(0, 24)) {
    const a = document.createElement('a')
    a.href = item.path
    a.textContent = item.title
    if (item.detail && item.detail !== item.title) {
      const description = document.createElement('span')
      description.textContent = item.detail
      a.append(description)
    }
    if (words.length && item.text) {
      const plain = item.text.replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').replace(/[\x60*#]/g, '').replace(/\s+/g, ' ')
      const lower = plain.toLowerCase()
      const term = words.find(word => lower.includes(word))
      if (term) {
        const at = lower.indexOf(term)
        const start = Math.max(0, at - 35)
        const end = at + term.length + 64
        const snippet = document.createElement('span')
        snippet.className = 'excerpt'
        const hit = document.createElement('mark')
        hit.textContent = plain.slice(at, at + term.length)
        snippet.append((start ? '…' : '') + plain.slice(start, at), hit, plain.slice(at + term.length, end) + (end < plain.length ? '…' : ''))
        a.append(snippet)
      }
    }
    a.onclick = () => dialog.close()
    results.append(a)
  }
  const count = ranked.length === 1 ? '1 match' : ranked.length + ' matches'
  const summary = ranked.length > 24 ? 'First 24 of ' + count : count
  const message = words.length ? (ranked.length ? summary : 'No results. Try a shorter term or clear your search.') : 'All guides'
  statusText.textContent = state === 'loading' ? 'Loading full text…' : state === 'failed'
    ? 'Full text unavailable. Searching guide titles only. ' + message : message
  if (state === 'failed') {
    const retry = document.createElement('button')
    retry.textContent = 'Retry'
    retry.onclick = loadIndex
    statusText.append(retry)
  }
  results.scrollTop = 0
}

async function loadIndex() {
  state = 'loading'
  search()
  try {
    const response = await fetch(root.dataset.base + 'assets/search.json', { signal: AbortSignal.timeout(6000) })
    if (!response.ok) throw Error()
    const index = await response.json()
    if (!Array.isArray(index) || !index.length || index.some(item =>
      typeof item.title !== 'string' || typeof item.detail !== 'string' ||
      !titles.some(entry => item.path.split('#')[0] === entry.path))) throw Error()
    sections = index
    state = 'ready'
  } catch {
    state = 'failed'
  }
  search()
}
function openSearch() {
  navigation(false)
  if (!dialog.open) dialog.showModal()
  input.focus()
  input.select()
  if (state === 'idle' || state === 'failed') loadIndex()
  else search()
}
$('.search').onclick = openSearch
if (/Mac|iPhone|iPad/.test(navigator.platform)) $('kbd').textContent = '⌘ K'
input.oninput = search
$('.close').onclick = () => dialog.close()
dialog.onclick = e => {
  if (e.target === dialog) {
    const r = dialog.getBoundingClientRect()
    if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) dialog.close()
  }
}
document.onkeydown = e => {
  if ((e.key === '/' && !dialog.open && !e.ctrlKey && !e.metaKey) ||
      ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k')) {
    e.preventDefault()
    openSearch()
  }
  if (!dialog.open) {
    if (e.key === 'Escape') navigation(false)
    return
  }
  const links = all('#results a')
  if (e.key === 'Enter' && e.target === input && !e.isComposing) links[0]?.click()
  if (['ArrowDown', 'ArrowUp'].includes(e.key)) {
    e.preventDefault()
    const n = links.indexOf(document.activeElement) + (e.key === 'ArrowDown' ? 1 : -1)
    const next = links[n] || input
    next.focus()
  }
}

const tabs = all('[role="tab"]')
for (const [i, tab] of tabs.entries()) {
  tab.onclick = () => {
    for (const t of tabs) {
      t.setAttribute('aria-selected', t === tab)
      t.tabIndex = t === tab ? 0 : -1
      document.getElementById(t.getAttribute('aria-controls')).hidden = t !== tab
    }
    $('.demo .copy span').textContent = ''
  }
  tab.onkeydown = e => {
    const target = { ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: tabs.length - 1 }[e.key]
    if (typeof target !== 'number') return
    e.preventDefault()
    const next = tabs[(target + tabs.length) % tabs.length]
    next.focus()
    next.click()
  }
}
for (const button of all('.copy')) {
  let timer
  button.onclick = async () => {
    const code = button.closest('.snippet').querySelector(':scope > pre code, [role=tabpanel]:not([hidden]) code')
    const label = button.querySelector('span')
    try {
      await navigator.clipboard.writeText(code.textContent)
      label.textContent = 'Copied'
    } catch {
      window.getSelection().selectAllChildren(code)
      label.textContent = 'Copy selection'
    }
    clearTimeout(timer)
    timer = setTimeout(() => { label.textContent = '' }, 2200)
  }
}
const headings = all('.prose h2')
if (headings.length) {
  const links = all('aside a')
  function indicate() {
    const visible = headings.filter(el => el.getBoundingClientRect().top <= 130).at(-1)
    for (const a of links) a.classList.toggle('here', visible?.id === a.hash.slice(1))
  }
  window.addEventListener('scroll', indicate, { passive: true })
  indicate()
}
