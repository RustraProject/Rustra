import { read } from './pages.mjs'

// Exploded view. Draw each tier on the same shallow isometric grid.
export function stack() {
  const shape = read('brand/svg/rustra.svg').match(/id="initial"[^>]+d="([^"]+)"/)[1]
  function plate(y, kind, height) {
    const copper = kind === 'copper'
    const ink = kind === 'base'
    return `<g transform="translate(0 ${y})" stroke="#26262a" stroke-width="1.45" stroke-linejoin="round">
      <path d="M92 0v${height}q0 4 7 8l132 66q9 4.5 18 0l132-66q7-4 7-8V0Z" fill="${copper ? '#d74a13' : ink ? '#25262b' : '#dbdad6'}"/>
      <path d="M240 76v${height}q4.5 0 9-2l132-66q7-4 7-8V0Z" fill="${copper ? '#b9380e' : ink ? '#17171b' : '#bfbeba'}" stroke="none"/>
      <path d="M99 -8 231 -74Q240 -78.5 249 -74L381 -8Q395 0 381 8L249 74Q240 78.5 231 74L99 8Q85 0 99 -8Z" fill="${copper ? 'url(#copper)' : ink ? '#393a3e' : 'url(#ceramic)'}"/>
      <path d="M99 8l132 66q9 4.5 18 0l132-66" stroke="${ink ? '#77787d' : '#fff'}" opacity=".58" stroke-width="1" transform="translate(0 1.3)" fill="none"/>
      <g transform="translate(108 ${height/2 + 13}) skewY(26.56)" stroke="none" fill="${ink ? '#ff8049' : '#343439'}">
        <circle r="2"/><circle cx="7" r="2"/><circle cx="14" r="2"/>
      </g>
      <g transform="translate(305 ${height/2+46}) skewY(-26.56)" stroke="${ink ? '#88898c' : '#323234'}" stroke-width="1.6">
        ${Array.from({ length: 12 }, (_, i) => `<path d="M${i*4.5} -4v8"/>`).join('')}
      </g>
    </g>`
  }
  const lines = [
    'M0 235l68-34 44 22 80-40','M0 152l56 28 24-12 77 39','M3 304l97-48 38 19 75-38',
    'M32 333l85-43 23 12 96-48','M147 344l51-26v-31','M0 267l75-38 17 9 44-22',
    'M0 106l68 34v26','M64 0v64l61 31','M117 0v42l48 24'
  ]
  const traces = [false,true].map(flip => `<g transform="${flip ? 'translate(480 0) scale(-1 1)' : ''}">
    ${lines.map(d => `<path d="${d}"/>`).join('')}
    <g fill="var(--page)" stroke="var(--wire)">
      <circle cx="68" cy="201" r="3"/><circle cx="100" cy="256" r="3"/><circle cx="75" cy="229" r="3"/>
      <circle cx="140" cy="302" r="3"/><circle cx="68" cy="166" r="3"/>
      <circle cx="125" cy="95" r="3"/><circle cx="165" cy="66" r="3"/>
    </g>
  </g>`).join('')
  return `<svg class="stack" viewBox="0 0 480 346" aria-hidden="true" fill="none">
    <defs>
      <pattern id="grid" width="48" height="24" patternUnits="userSpaceOnUse">
        <path d="m0 0 48 24M48 0 0 24" stroke="var(--wire)" stroke-width=".58" opacity=".42"/>
      </pattern>
      <linearGradient id="ceramic" x2="0.3" y2="1"><stop stop-color="#fff"/><stop offset="1" stop-color="#f0eee9"/></linearGradient>
      <linearGradient id="copper" x2="0.8" y2="1"><stop stop-color="#ff9960"/><stop offset="1" stop-color="#ff6424"/></linearGradient>
      <radialGradient id="fade"><stop offset=".62" stop-color="#fff"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></radialGradient>
      <mask id="edge"><ellipse cx="240" cy="173" rx="242" ry="182" fill="url(#fade)"/></mask>
    </defs>
    <g mask="url(#edge)">
      <path fill="url(#grid)" d="M0 0h480v346H0z"/>
      <g stroke="var(--wire)" stroke-width="1.2">${traces}</g>
      <path d="M10 230l58-29 44 22 80-40M445 288l-65-32-38 19-75-38" stroke="var(--rustra-color-copper)" stroke-width="1.6"/>
    </g>
    <g fill="var(--rustra-color-copper)"><circle cx="68" cy="201" r="3.5"/><circle cx="380" cy="256" r="3.5"/></g>
    <path d="M90 254l150 76 150-76-150-75Z" fill="#141317" opacity=".09"/>
    ${plate(226, 'base', 18)}
    <path d="M114 216l126 63 126-63-126-63Z" fill="#000" opacity=".24"/>
    <path d="M105 165v68m270-68v68m-135 4v66" stroke="var(--wire)" stroke-dasharray="3 4"/>
    ${plate(161, 'copper', 19)}
    <path d="M112 154l128 64 128-64-128-64Z" fill="#992507" opacity=".22"/>
    <path d="M105 101v68m270-68v68m-135 4v66" stroke="var(--wire)" stroke-dasharray="3 4"/>
    ${plate(96, 'top', 17)}
    <g stroke="#aaa9a5" stroke-width="1.1">
      <ellipse cx="119" cy="96" rx="4" ry="2"/><ellipse cx="361" cy="96" rx="4" ry="2"/>
      <ellipse cx="240" cy="35" rx="4" ry="2"/><ellipse cx="240" cy="157" rx="4" ry="2"/>
    </g>
    <path transform="matrix(.28 .14 -.28 .14 235 58)" fill="var(--rustra-color-copper)" d="${shape}"/>
  </svg>`
}
