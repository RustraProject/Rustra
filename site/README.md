# Rustra documentation site

The static site renders public Markdown during the build. Its default mount is `/Rustra/`, matching the project path for [RustraProject/Rustra](https://github.com/RustraProject/Rustra). The browser loads fonts, icons, syntax colors and search data from the same origin. It needs no third-party service or API key.

## Local preview

Run from the repository root with Node.js 22 or later, npm and Git. The browser test uses an installed Chrome.

```sh
npm ci --prefix site --ignore-scripts --no-audit
npm run build --prefix site
npm test --prefix site
npm run test:browser --prefix site
npm run preview --prefix site
```

Open the loopback URL printed by the last command, including the case-sensitive project path. Stop with Ctrl+C. The server chooses an available port unless you set `PORT`. Rebuild after edits. Use HTTP to test the search index and directory routes. The server only reads `target/rustra-pages/`.

To test a root-mounted site, set `SITE_BASE` to `/` for the build, tests and preview. Restore the default before publishing. The sitemap and social metadata use the Rustra organization host. Update the host and repository constants when maintaining a fork.

## Authoring

- [Navigation](pages.mjs) lists each published page explicitly. New files under `docs/` stay private to the build until selected. Source links to tracked examples and design decisions resolve on GitHub.
- Use one H1 and descriptive H2 sections for the table of contents and search. Write repository-relative Markdown links as you would for GitHub. Raw HTML is escaped. Add code fences with a language such as `rust`, `toml` or `sh`.
- The introduction and [quickstart](content/quickstart.md) embed the [hello routes](../examples/hello/src/lib.rs) during generation. The [workspace manifest](../Cargo.toml) supplies the version and compiler baseline.
- [Brand assets](../brand/DESIGN.md) supply the initial, wordmark, icons and color tokens. The drawing in [illustration.mjs](illustration.mjs) reuses the initial from the SVG master. The generated site includes license files for Inter and Lucide.
- Press Ctrl+K, Command+K or slash to search. Arrow keys move between results, Enter opens a section and Escape dismisses the dialog. With a failed index request, guide titles remain available. Full articles and normal links work without JavaScript.

## GitHub Pages

[The documentation workflow](../.github/workflows/pages.yml) runs checks on relevant pull requests and pushes to `main`. Only a manual run on `main` with the publish option selected can upload and deploy the verified output. Repository write access and a GitHub Pages publishing source are required for an actual deployment.

1. Merge the reviewed site and brand changes into `main`.
2. Under **Settings → Pages → Build and deployment**, select **GitHub Actions** as the source. Check the deployment rules for the `github-pages` environment.
3. In **Actions → Rustra documentation → Run workflow**, select `main` and enable **Publish verified documentation from main to GitHub Pages**. Leave it unchecked for a build-only run.
4. Open the deployment URL recorded by the job. Verify the home page, a deep link such as `/Rustra/quickstart/#make-a-request`, theme switching, search, favicons and a missing page. To restore a previous version, revert the affected changes through review and publish the corrected `main` again.

The build job has read-only repository access. The deployment job receives Pages and OIDC permissions and deploys only the generated artifact. See [GitHub's custom workflow guide](https://docs.github.com/en/pages/getting-started-with-github-pages/using-custom-workflows-with-github-pages).

## Validation

[Static checks](test.mjs) cover the publication allowlist, local links, anchors, version, SVG identity, search destinations and sample code. [Browser checks](browser.mjs) serve a temporary local build, check page widths, exercise keyboard and mobile navigation, inject index and clipboard failures, and run axe. Screenshots and diagnostics go to `target/g05/` outside the publishing directory. Browser timings are local observations. Check accessibility with assistive technology and measure field performance after deployment.
