# katydid web

The landing page that advertises katydid. A static [Astro](https://astro.build/)
site with a Preact theme toggle, on the same setup as the sibling `foxtrot` and
`dorado` sites.

## Develop

```
npm install
npm run dev      # local dev server
npm run build    # static output to dist/
npm run preview  # serve the built dist/
```

## The screenshots

`public/screenshots/` holds four captures of the desktop window: the Hide and
Reveal screens, each in the light and the dark appearance. The page shows the
one matching its theme, and the repository README uses two of the same files.
They are generated, not taken by hand:

```
../scripts/screenshots.sh [photo]   # macOS; rebuilds all four, from the photo or a generated image
```

Run it whenever the window changes. The terminal UI on the page is text, copied
from a real render; update it by hand when the TUI's layout changes.

## No in-browser demo

The sibling sites run their Rust core in the browser as WebAssembly. This one
does not: katydid's engine decodes AVIF with the system `dav1d` library and
encodes lossy WebP with `libwebp`, neither of which is in a WASM build here.
The page shows the real tools instead.

## Layout

- `src/pages/` : one `.astro` file per route (`index.astro` is the home page).
- `src/layouts/Layout.astro` : the shared shell (head, header, footer, theme
  bootstrap).
- `src/components/` : the theme toggle.
- `src/styles/global.css` : the design system (two themes, CSS custom
  properties).
- `public/` : served as-is (the favicon and the screenshots).
