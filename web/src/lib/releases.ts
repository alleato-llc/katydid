// The desktop app's download links, resolved when the page is built.
//
// release.yml publishes each release as rust-vX.Y.Z with assets whose names
// never change: katydid.dmg (a signed, universal macOS app) and the portable
// katydid-gui-<os>-<arch>[.exe] binaries. This asks the Releases API for the
// newest rust-v* release and reads those names off it, rather than linking
// releases/latest/download/..., which follows whichever release GitHub calls
// "latest", whatever its tag.
//
// It runs in Astro's frontmatter (Node, at build time) and makes one request.
// release.yml redeploys the page after each release, so the links stay
// current. On any failure (an offline build, a rate limit, a missing asset)
// each link falls back to the Releases page, so this can never break the build.

const REPO = "alleato-llc/katydid";
const API = `https://api.github.com/repos/${REPO}/releases`;
const RELEASES_PAGE = `https://github.com/${REPO}/releases`;

export interface DownloadUrls {
  /** The universal macOS app. */
  macDmg: string;
  linuxX64: string;
  linuxArm64: string;
  windowsX64: string;
  windowsArm64: string;
  /** The release the links came from, as "0.1.0", or null if there is none. */
  version: string | null;
  /** Every download, and the fallback for each link. */
  releasesPage: string;
}

interface Asset {
  name: string;
  browser_download_url: string;
}
interface Release {
  tag_name: string;
  html_url: string;
  published_at: string;
  draft: boolean;
  prerelease: boolean;
  assets: Asset[];
}

async function fetchReleases(): Promise<Release[]> {
  const headers: Record<string, string> = {
    Accept: "application/vnd.github+json",
    "User-Agent": "katydid-site-build",
  };
  // In CI a token lifts the unauthenticated limit of 60 requests an hour.
  // (Read through globalThis: this runs in Node, but the site has no Node
  // types to name `process` with.)
  const env = (globalThis as { process?: { env: Record<string, string | undefined> } }).process?.env;
  const token = env?.GITHUB_TOKEN;
  if (token) headers.Authorization = `Bearer ${token}`;
  const res = await fetch(API, { headers });
  if (!res.ok) throw new Error(`GitHub Releases API ${res.status}`);
  return (await res.json()) as Release[];
}

/** The newest published rust-v* release. */
function newest(releases: Release[]): Release | undefined {
  return releases
    .filter((r) => !r.draft && !r.prerelease && /^rust-v\d/.test(r.tag_name))
    .sort((a, b) => Date.parse(b.published_at) - Date.parse(a.published_at))[0];
}

/**
 * The first asset matching a candidate (an exact name or a pattern), in order;
 * else the release's own page; else the Releases page. The fixed names come
 * first; the patterns also find the versioned dmg salpa uploads, in case a
 * leg failed before its fixed-name copy.
 */
function pick(rel: Release | undefined, ...candidates: (string | RegExp)[]): string {
  for (const c of candidates) {
    const hit = rel?.assets.find((a) => (typeof c === "string" ? a.name === c : c.test(a.name)));
    if (hit) return hit.browser_download_url;
  }
  return rel?.html_url ?? RELEASES_PAGE;
}

export async function resolveDownloads(): Promise<DownloadUrls> {
  try {
    const rel = newest(await fetchReleases());
    return {
      macDmg: pick(rel, "katydid.dmg", /^katydid-[\d.]+\.dmg$/),
      linuxX64: pick(rel, "katydid-gui-linux-x86_64"),
      linuxArm64: pick(rel, "katydid-gui-linux-arm64"),
      windowsX64: pick(rel, "katydid-gui-windows-x86_64.exe"),
      windowsArm64: pick(rel, "katydid-gui-windows-arm64.exe"),
      version: rel ? rel.tag_name.replace(/^rust-v/, "") : null,
      releasesPage: RELEASES_PAGE,
    };
  } catch (err) {
    console.warn(`[releases] linking the Releases page instead: ${err}`);
    return {
      macDmg: RELEASES_PAGE,
      linuxX64: RELEASES_PAGE,
      linuxArm64: RELEASES_PAGE,
      windowsX64: RELEASES_PAGE,
      windowsArm64: RELEASES_PAGE,
      version: null,
      releasesPage: RELEASES_PAGE,
    };
  }
}
