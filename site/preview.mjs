import { createServer } from 'node:http'
import { readFile } from 'node:fs/promises'
import { extname, join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { base, output } from './pages.mjs'

const types = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript',
  '.json': 'application/json', '.png': 'image/png', '.ico': 'image/x-icon', '.svg': 'image/svg+xml',
  '.woff2': 'font/woff2', '.xml': 'application/xml', '.txt': 'text/plain' }
export function preview(port = 0) {
  const server = createServer(async (req, res) => {
    const path = new URL(req.url, 'http://localhost').pathname
    if (path === base.slice(0, -1) || (path === '/' && base !== '/')) {
      res.writeHead(302, { location: base }).end()
      return
    }
    const file = path.slice(base.length) + (path.endsWith('/') ? 'index.html' : '')
    try {
      if (!path.startsWith(base) || !/^[a-zA-Z0-9._/-]+$/.test(file) || file.includes('..')) throw Error()
      const data = await readFile(join(output, file))
      res.writeHead(200, { 'Content-Type': types[extname(file)] ?? 'application/octet-stream' }).end(data)
    } catch {
      const data = await readFile(join(output, '404.html')).catch(() => 'Run npm run build first.')
      res.writeHead(404, { 'Content-Type': types['.html'] }).end(data)
    }
  })
  return new Promise((ok, fail) => server.once('error', fail).listen(port, '127.0.0.1', () => ok(server)))
}
if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const server = await preview(Number(process.env.PORT || 0))
  console.log(`http://127.0.0.1:${server.address().port}${base}`)
}
