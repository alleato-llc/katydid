# CLAUDE.md

This is the `web/` part of the katydid repo: the landing page. The tool it
advertises is the Rust workspace at the repo root (see the top-level
[CLAUDE.md](../CLAUDE.md)).

## What this is

A static [Astro](https://astro.build/) 5 site with the `@astrojs/preact`
integration and TypeScript, deliberately mirroring the sibling `foxtrot` and
`dorado` sites (same stack, same theme-toggle pattern, same stylesheet
structure and class names) so the three stay consistent.

- `astro.config.mjs` sets `build: { format: "file" }` so routes emit flat
  `name.html` files for static hosts.
- `src/layouts/Layout.astro` is the shared shell. An inline script resolves the
  theme before first paint: a stored choice (`localStorage["katydid-theme"]`)
  wins, otherwise it follows the system and keeps following it until the user
  picks.
- `src/components/ThemeToggle.tsx` is a Preact island (`client:load`) that
  flips and persists the theme.
- `src/components/Download.tsx` is the other island: the hero's download
  button, matched to the visitor's platform. The links come from the newest
  `rust-v*` release's fixed asset names, looked up when the page is built
  (`src/lib/releases.ts`); with no release, or no network, it offers the
  source build or links the Releases page, and the build never fails.
- `src/styles/global.css` is the design system: two themes via the `data-theme`
  attribute on `:root`, with CSS custom properties. The theme is **dorado's,
  value for value** (warm sand and teal in light, deep sea and aqua in dark, a
  gold accent as `--gold`), so the sites read as one family. If dorado's
  palette changes, change it here too. Only the screenshot, terminal and
  `.fine` rules are particular to this site.
- `src/pages/index.astro` is the page. Its content is data at the top of the
  file (frontends, modes, ciphers) rendered by the markup below.
- `public/favicon.svg` is also the desktop app's icon: the GUI embeds it
  (`crates/katydid-gui/src/icon.rs`) and the header shows it beside the
  wordmark. Keep it a plain SVG that resvg can draw (no CSS, no scripts, no
  external references); `cargo test -p katydid-gui --test icon` checks it.
  `public/apple-touch-icon.png` is its one raster copy, for iOS home
  screens: `../scripts/icon.sh` renders it, and the same test fails while
  it is out of step with the SVG.
- `public/screenshots/` holds the four app captures, written by
  `../scripts/screenshots.sh`. Each screen has a light and a dark file; CSS
  shows the one matching the page theme (`.shot-light` / `.shot-dark`). The
  repo README links two of these same files, so do not rename them without
  updating it.

There is no in-browser demo, unlike the siblings. The engine needs the system
`dav1d` library and `libwebp`, so it is not compiled to WebAssembly. Do not
reimplement any of the engine in TypeScript to fake one.

## Conventions

- No em dashes anywhere.
- The copy is persuasive but truthful. Steganography here is detectable by
  statistical analysis and the page says so; do not claim otherwise, and do not
  describe the tool as secure or undetectable. The foxtrot and dorado ciphers
  are educational and unaudited.
- No invented numbers. The capacities in the modes table are measured on the
  1200 x 900 sample cover (`katydid inspect`); re-measure if the carriers
  change, and keep them in step with the repo README's table. The byte counts
  on the compression cards and in that section's sample output come from one
  real run (530 bytes of repeated prose, AES-256-GCM, the sample cover);
  re-run it if an algorithm's level changes.
- State each mode's limits where the mode is described: `lsb` is WebP, PNG, TIFF and JPEG XL only, PNG and TIFF have no `robust`,
  `robust` survives one encode, `meta` is visible to anyone listing chunks.
- JPEG XL writing depends on libjxl being installed at run time; say so
  wherever the page says JPEG XL can be written.
- Keep the stack minimal: Astro + Preact + TypeScript. Do not add a UI
  framework or dependencies without asking first.
- `REPO` in `src/pages/index.astro` is the single source for the repository
  URL; update it there.

## Deploy

A push to `main` that touches `web/` (or `salpa.yaml`, or the workflow)
deploys the page to `katydid.alleato.dev`: `.github/workflows/deploy-site.yml`
runs `salpa deploy`, which builds `web/`, syncs `web/dist` to the bucket and
invalidates CloudFront, as `../salpa.yaml` says. The bucket, the CDN and the
deploy role are provisioned in the infrastructure repo
(`nycjv321-infrastructure`, `projects/katydid`).

## Verify

```
npm install
npm run build
```

A successful `npm run build` (static output in `dist/`) is the check. Then look
at it in both themes and at a phone width: a rendered page is the one artifact
no build step inspects.
