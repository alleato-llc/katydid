import { useEffect, useState } from "preact/hooks";
import type { DownloadUrls } from "../lib/releases";

// The download button, matched to the visitor's platform. The links are
// resolved when the page is built (src/lib/releases.ts) and passed in; this
// island only works out the OS and architecture and picks which to show.
//
// Before it runs (and with JavaScript off) the platform is "unknown", which
// shows every download, so the page is useful without it. macOS gets one
// universal app; Windows and Linux get a portable binary per architecture,
// both offered, the detected one first.

type OS = "mac" | "windows" | "linux" | "unknown";
type Arch = "x64" | "arm64";

interface NavigatorUAData {
  platform?: string;
  getHighEntropyValues?: (hints: string[]) => Promise<{ architecture?: string }>;
}

function uaData(): NavigatorUAData | undefined {
  return (navigator as unknown as { userAgentData?: NavigatorUAData }).userAgentData;
}

function detectOS(): OS {
  if (typeof navigator === "undefined") return "unknown";
  const ua = navigator.userAgent;
  // No desktop app for phones and tablets: show the whole list.
  if (/android|iphone|ipad|ipod/i.test(ua)) return "unknown";
  const platform = (uaData()?.platform ?? navigator.platform ?? "").toLowerCase();
  if (/mac/.test(platform) || /mac os x/i.test(ua)) return "mac";
  if (/win/.test(platform) || /windows/i.test(ua)) return "windows";
  if (/linux|x11/.test(platform) || /linux/i.test(ua)) return "linux";
  return "unknown";
}

export default function Download(urls: DownloadUrls) {
  const [os, setOS] = useState<OS>("unknown");
  const [arch, setArch] = useState<Arch>("x64");

  useEffect(() => {
    setOS(detectOS());
    // The architecture matters only for the Windows and Linux binaries (the
    // Mac app is universal). Prefer the high-entropy hint, then the UA string.
    const data = uaData();
    if (data?.getHighEntropyValues) {
      data
        .getHighEntropyValues(["architecture"])
        .then((v) => {
          if (v.architecture === "arm") setArch("arm64");
        })
        .catch(() => {});
    } else if (/arm64|aarch64/i.test(navigator.userAgent)) {
      setArch("arm64");
    }
  }, []);

  // No release yet: say so, rather than link an empty Releases page.
  if (!urls.version) {
    return (
      <>
        <a class="btn primary" href="#source">Build it from source</a>
        <p class="fine download-note">
          The first release is on its way; until then, the desktop app builds
          from source.
        </p>
      </>
    );
  }

  const version = <>Version {urls.version}.</>;
  const all = (
    <a href={urls.releasesPage}>All downloads</a>
  );

  if (os === "mac") {
    return (
      <>
        <a class="btn primary" href={urls.macDmg}>Download for macOS</a>
        <p class="fine download-note">
          {version} One app for Apple silicon and Intel Macs, signed and
          notarized. {all}
        </p>
      </>
    );
  }

  if (os === "windows" || os === "linux") {
    const label = os === "windows" ? "Windows" : "Linux";
    const x64 = os === "windows" ? urls.windowsX64 : urls.linuxX64;
    const arm64 = os === "windows" ? urls.windowsArm64 : urls.linuxArm64;
    const [first, second] =
      arch === "arm64"
        ? [{ href: arm64, name: "ARM64" }, { href: x64, name: "x86-64" }]
        : [{ href: x64, name: "x86-64" }, { href: arm64, name: "ARM64" }];
    return (
      <>
        <a class="btn primary" href={first.href}>Download for {label} · {first.name}</a>
        <a class="btn ghost" href={second.href}>{label} · {second.name}</a>
        <p class="fine download-note">
          {version} A single program, nothing to install
          {os === "linux"
            ? " (mark it executable first). "
            : "; it is not signed, so Windows may ask before it first runs. "}
          {all}
        </p>
      </>
    );
  }

  return (
    <>
      <a class="btn primary" href={urls.macDmg}>Download for macOS</a>
      <p class="fine download-note">
        {version} Also for Windows (
        <a href={urls.windowsX64}>x86-64</a> / <a href={urls.windowsArm64}>ARM64</a>) and
        Linux (<a href={urls.linuxX64}>x86-64</a> / <a href={urls.linuxArm64}>ARM64</a>).{" "}
        {all}
      </p>
    </>
  );
}
