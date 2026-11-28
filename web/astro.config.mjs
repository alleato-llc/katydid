// @ts-check
import { defineConfig } from "astro/config";
import preact from "@astrojs/preact";

// A static site: one page, a Preact island for the theme toggle, and the app
// screenshots served from `public/`. There is no in-browser demo (see
// CLAUDE.md for why), so unlike the sibling sites nothing here loads WASM.
export default defineConfig({
  integrations: [preact()],
  // Emit flat files (about.html, not about/index.html) so extensionless URLs
  // resolve cleanly on static hosts that append `.html`.
  build: { format: "file" },
});
