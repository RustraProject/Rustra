# Rustra visual identity

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="svg/rustra-dark.svg">
  <img src="svg/rustra.svg" alt="Rustra" width="360">
</picture>

The orange R starts the word **Rustra**. Its diagonal cut separates the stem from the bowl and follows the angle of the lowercase t. The space inside the R stays open in every version. Both the initial and the five lowercase letters are outlines. No font files are required.

Open [the interactive specimen](design-preview.html) locally to switch themes, download individual SVGs, copy palette values and compare sizes. The file works offline.

## Choose a file

Use SVG for scalable artwork. The transparent PNGs are ready for tools that require a bitmap. The suffix `-dark` describes the intended background.

| Placement | Vector | PNG |
| --- | --- | --- |
| Light header and README | [Primary](svg/rustra.svg) | [1988 × 532](png/rustra.png) |
| Dark header and README | [Reversed](svg/rustra-dark.svg) | [1988 × 532](png/rustra-dark.png) |
| Single ink | [Black](svg/rustra-black.svg) · [White](svg/rustra-white.svg) | [Black](png/rustra-black.png) · [White](png/rustra-white.png) |
| Compact navigation | [Copper](svg/mark.svg) · [Ember](svg/mark-dark.svg) | [Copper](png/mark.png) · [Ember](png/mark-dark.png) |
| Single-color R | [Black](svg/mark-black.svg) · [White](svg/mark-white.svg) | [Black](png/mark-black.png) · [White](png/mark-white.png) |
| Organization avatar with room for a circular crop | [Square](svg/avatar.svg) | [1024 × 1024](png/avatar.png) |
| Round badge with transparent corners | [Circle](svg/badge.svg) | [512 × 512](png/badge.png) |
| Repository social preview | [Full canvas](svg/social-preview.svg) | [1280 × 640](png/social-preview.png) |
| Browser tab | [Scalable icon](svg/favicon.svg) · [ICO](favicon.ico) | [16](png/favicon-16.png) · [32](png/favicon-32.png) · [48](png/favicon-48.png) |
| Home screen | [Square](svg/avatar.svg) | [180 × 180](png/apple-touch-icon.png) |

## Composition

- Use the complete wordmark from 120 CSS pixels wide. Use the standalone R below that size, down to 16 pixels. Browser tabs use the dedicated tile with a tighter inset.
- Leave at least one stem width on each side. That is 69 units in the 994 × 266 master, or roughly a quarter of its height. The badge, avatar and tab icon already have their own padding.
- Keep the existing spacing between the R and u. The diagonal leg reaches under the curve of the u. Never add a second initial, insert a symbol in the opening, rotate, stretch or add effects.
- Use `alt="Rustra"` when the logo supplies the name. Use empty alt text for a decorative duplicate next to visible text. Use an image element for external SVGs to keep their internal IDs isolated.

```html
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/svg/rustra-dark.svg">
  <img src="brand/svg/rustra.svg" width="264" alt="Rustra">
</picture>
```

## Color and type

The [JSON tokens](design-tokens.json) define the palette. [CSS variables](brand.css) expose the same values without setting global element styles. The browser preference sets the default theme. Set `data-rustra-theme="light"` or `data-rustra-theme="dark"` on a container to override it.

| Color | sRGB | Use | Contrast |
| --- | --- | --- | --- |
| Copper | `#EB5C1F` | Initial on Paper | 3.09∶1 |
| Charcoal | `#16171B` | Lettering and body text on Paper | 16.02∶1 |
| Paper | `#F3F2F1` | Lettering and body text on Charcoal | 16.02∶1 |
| Ember | `#FA7636` | Initial, links and focus on Charcoal | 6.58∶1 |
| Tangerine | `#F66824` | Avatar ground under Charcoal | 5.91∶1 |
| Oxide | `#A83D11` | Links and focus on Paper | 5.62∶1 |
| Slate | `#626266` | Secondary text on Paper | 5.43∶1 |
| Silver | `#ACAFB5` | Secondary text on Charcoal | 8.15∶1 |

Reserve Copper for large shapes. Use `--rustra-link` for text links and underline them. Keep keyboard focus visible with a solid 3 px outline. Check contrast again on unfamiliar surfaces.

Use system sans for explanations and system monospace for code and measurements. Both stacks work offline. Body text starts at 1 rem with 1.6 line height. Use 1.25 rem for introductions, 2 rem for headings and 3 rem for display text. A 4 px spacing scale, subtle separators and flat surfaces keep examples easy to scan. Use the breakpoint values in JSON when writing media queries.

## Rebuild or verify

The editable master is [svg/rustra.svg](svg/rustra.svg). Keep the `initial` path and `letters` group IDs. The [export script](export.cjs) reuses the initial for each application. Edit the HTML outside its marked token and definition blocks. To change the two master colors, update the matching token and SVG fill together.

The checked-in assets work without Node.js. For regeneration, run the following from the directory containing `brand/` with Node.js and npm installed.

```sh
npm install --prefix brand --no-save --no-package-lock --ignore-scripts @resvg/resvg-js@2.6.2
node brand/export.cjs
node brand/export.cjs --check
```

Use the last command alone after setup to compare generated files in memory with the files on disk. A missing or stale output fails the check. Open the specimen in a browser to review the geometry at 16, 120 and 224 pixels before committing changes.
