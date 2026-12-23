import { readFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

export const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
export const read = file => readFileSync(resolve(root, file), 'utf8').replaceAll('\r\n', '\n')
export const github = 'https://github.com/RustraProject/Rustra'
export const base = process.env.SITE_BASE ?? '/Rustra/'
if (!/^\/(?:[A-Za-z0-9_-]+\/)*$/.test(base)) throw Error('SITE_BASE must be / or a path like /Rustra/')
export const output = resolve(root, 'target/rustra-pages')
export const href = slug => base + (slug ? slug + '/' : '')
export const asset = name => base + 'assets/' + name

// Publishing is opt-in. The docs directory also contains private, untracked reports.
export const groups = [
  ['Getting started', [
    ['', 'Introduction', 'book-open', 'README.md'],
    ['quickstart', 'Quickstart', 'rocket', 'site/content/quickstart.md'],
    ['concepts', 'Core concepts', 'layers', 'site/content/concepts.md'],
    ['examples', 'Examples', 'code-xml', 'site/content/examples.md'],
  ]],
  ['Building services', [
    ['runtime', 'Configuration', 'sliders-horizontal'],
    ['http', 'HTTP & validation', 'route'],
    ['composition', 'Dependency injection', 'boxes'],
    ['contracts', 'OpenAPI & clients', 'braces'],
    ['cli', 'Rustra CLI', 'square-terminal'],
  ]],
  ['Data & integrations', [
    ['postgres', 'PostgreSQL & ORM', 'database'],
    ['storage', 'Storage & cache', 'hard-drive'],
    ['messaging', 'Messaging', 'messages-square'],
    ['realtime', 'Real-time services', 'radio'],
  ]],
  ['Operations', [
    ['security', 'Security', 'shield-check'],
    ['observability', 'Observability', 'activity'],
    ['repository', 'Repository checks', 'git-branch'],
  ]],
]
export const pages = groups.flatMap(([group, entries]) =>
  entries.map(([slug, label, icon, path]) => ({ slug, label, icon, group, file: path ?? 'docs/' + slug + '.md' })))
const manifest = read('Cargo.toml')
export const version = manifest.match(/^version = "([^"]+)"/m)[1]
export const rust = manifest.match(/^rust-version = "([^"]+)"/m)[1]
export const example = read('examples/hello/src/lib.rs').trimEnd()
export const run = 'cargo run --locked -p hello -- 127.0.0.1:8080'
