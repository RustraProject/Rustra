// Run against the built site in a temporary loopback server and an isolated browser.
import { chromium } from 'playwright-core'
import { mkdirSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import assert from 'node:assert/strict'
import { pages, href, base, run, root } from './pages.mjs'
import { preview } from './preview.mjs'

const evidence = resolve(root, 'target/g05')
mkdirSync(evidence, { recursive: true })
const browser = await chromium.launch({ channel: 'chrome', headless: true })
const server = await preview()
const origin = 'http://127.0.0.1:' + server.address().port
const issues = []
const metrics = []
const checks = []
try {
  const page = await browser.newPage({ baseURL: origin, colorScheme: 'light', reducedMotion: 'reduce' })
  page.setDefaultTimeout(7500)
  page.on('pageerror', err => issues.push(err.message))
  page.on('console', msg => {
    if (msg.type() === 'error' && !/search\.json|deliberately-missing/.test(msg.location().url)) issues.push(msg.text())
  })
  page.on('response', r => {
    if (r.status() >= 400 && !r.url().includes('deliberately-missing')) issues.push([r.url(), r.status()])
  })
  page.on('request', r => {
    if (!r.url().startsWith(origin)) issues.push('Unexpected request ' + r.url())
  })
  await page.addInitScript(() => {
    window.sample = { lcp: 0, shifts: 0, longestInteraction: 0 }
    for (const type of ['largest-contentful-paint', 'layout-shift', 'event']) {
      new PerformanceObserver(list => {
        for (const item of list.getEntries()) {
          if (type === 'largest-contentful-paint') window.sample.lcp = item.startTime
          if (type === 'layout-shift' && !item.hadRecentInput) window.sample.shifts += item.value
          if (type === 'event' && item.interactionId) window.sample.longestInteraction = Math.max(window.sample.longestInteraction, item.duration)
        }
      }).observe({ type, buffered: true, durationThreshold: 16 })
    }
    Object.defineProperty(navigator, 'clipboard', { value: { writeText: async text => {
      if (window.deny) throw Error('Clipboard disabled')
      window.copied = text
    } } })
  })
  const capture = name => page.screenshot({ path: resolve(evidence, name + '.png') })
  async function audit(label) {
    await page.addScriptTag({ path: resolve(root, 'site/node_modules/axe-core/axe.min.js') })
    const found = await page.evaluate(async () => {
      const result = await window.axe.run({ runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'] } })
      return result.violations.map(v => [v.id, v.nodes.slice(0, 3).map(n => [n.target, n.failureSummary])])
    })
    checks.push(label)
    if (found.length) issues.push({ label, found })
  }
  async function load(path) {
    await page.goto(path)
    await page.evaluate(() => document.fonts.ready)
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false, path)
  }
  for (const [width, height] of [[1440, 900], [768, 1024], [375, 812], [320, 740]]) {
    await page.setViewportSize({ width, height })
    for (const entry of pages) {
      await load(href(entry.slug))
      if (width === 1440 || !entry.slug) await audit(width + ' ' + entry.label)
      if (!entry.slug) {
        await capture(width + 'x' + height)
        metrics.push([width, await page.evaluate(() => window.sample)])
      }
    }
  }
  await page.setViewportSize({ width: 1440, height: 900 })
  await load(base)
  await page.keyboard.press('Tab')
  assert.ok(await page.evaluate(() => document.activeElement.matches('.skip:focus-visible')))
  assert.ok(await page.evaluate(() => matchMedia('(prefers-reduced-motion: reduce)').matches))
  for (const p of pages.slice(1)) {
    await page.click('#sidebar a[href="' + href(p.slug) + '"]')
    await page.waitForURL(origin + href(p.slug))
  }
  await page.setViewportSize({ width: 375, height: 812 })
  await load(base)
  await page.click('.menu')
  await capture('mobile-menu')
  await page.keyboard.press('Shift+Tab')
  assert.equal(await page.evaluate(() => document.activeElement.matches('.repo')), true)
  await page.keyboard.press('Escape')
  assert.equal(await page.evaluate(() => document.activeElement.matches('.menu')), true)
  await page.click('.menu')
  await page.click('#sidebar a[href="' + href('quickstart') + '"]')
  await page.waitForURL(origin + href('quickstart'))
  await page.click('summary')
  await page.click('details a[href="#make-a-request"]')
  assert.ok(page.url().endsWith('#make-a-request'))
  await page.click('#theme')
  await load(href('storage'))
  assert.equal(await page.locator('html').getAttribute('data-rustra-theme'), 'dark')
  await capture('mobile-dark-storage')
  await audit('mobile dark storage')
  await page.setViewportSize({ width: 1440, height: 900 })
  await load(base)
  await capture('desktop-dark')
  await audit('desktop dark')
  await page.click('#theme')
  await page.focus('#tab-0')
  await page.keyboard.press('ArrowRight')
  await page.click('.copy')
  assert.equal(await page.evaluate(() => window.copied), run)
  await page.click('#tab-2')
  await page.evaluate(() => { window.deny = true })
  await page.click('.copy')
  assert.ok((await page.evaluate(() => getSelection().toString())).includes('/hello'))
  await page.keyboard.press('Control+k')
  await page.fill('dialog input', 'nothing-matches-this-query')
  await page.getByText('No results.', { exact: false }).waitFor()
  await capture('search-empty')
  await page.fill('dialog input', 'wire contract')
  await page.locator('#results a').first().waitFor()
  await capture('search')
  await audit('search')
  metrics.push(['tabs, copy and search', await page.evaluate(() => window.sample)])
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('Enter')
  await page.waitForURL(origin + href('messaging') + '#wire-contract')
  await capture('guide')
  metrics.push(['search and open', await page.evaluate(() => window.sample)])
  const index = '**/assets/search.json'
  let release
  const pause = new Promise(resolve => { release = resolve })
  await page.route(index, async route => {
    await pause
    await route.abort()
  })
  await load(base)
  await page.keyboard.press('/')
  await page.getByText('Loading full text…').waitFor()
  await page.waitForFunction(() => !!document.querySelector('#results a'))
  await capture('loading')
  release()
  await page.getByText('Full text unavailable.', { exact: false }).waitFor()
  await page.fill('dialog input', 'postgres')
  assert.equal(await page.locator('#results a').count(), 1)
  await capture('partial')
  await page.unroute(index)
  await page.click('#status button')
  await page.waitForFunction(() => document.querySelector('#status').textContent.includes('match'))
  await page.keyboard.press('Escape')
  await load(base + 'deliberately-missing/path/')
  assert.equal(await page.locator('h1').innerText(), 'Page not found')
  await capture('missing')
  await page.click('.missing a')
  await page.waitForURL(origin + base)
  const plain = await browser.newPage({ javaScriptEnabled: false, viewport: { width: 375, height: 812 } })
  await plain.goto(origin + base)
  await plain.click('.primary')
  await plain.waitForURL(origin + href('quickstart'))
  assert.ok(await plain.locator('main').isVisible())
  console.log(`Checked ${pages.length} pages at 4 widths, ${checks.length} axe scans and interactions`)
  writeFileSync(resolve(evidence, 'browser.json'), JSON.stringify({ checks, issues, metrics }, null, 2))
  if (issues.length) throw Error(JSON.stringify(issues.slice(0, 3)))
} finally {
  await browser.close()
  server.close()
}
