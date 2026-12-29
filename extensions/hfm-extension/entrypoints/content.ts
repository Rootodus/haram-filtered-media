import type { ClassifyImageReply, ExtensionRequest } from "@/utils/protocol";
import { getSettings, isHostAllowed, type Settings } from "@/utils/storage";

const STYLE_ELEMENT_ID = "hfm-preblur-style";
const SAFE_ATTR = "data-hfm-safe";
const CHECKED_URL_ATTR = "data-hfm-checked-url";

const BLUR_CSS = `
img:not([${SAFE_ATTR}="1"]),
[style*="background-image"]:not([${SAFE_ATTR}="1"]) {
  filter: blur(24px) !important;
  clip-path: inset(0) !important;
  transition: filter 0.15s ease-out !important;
}
`;

function injectBlurStyle(): void {
  if (document.getElementById(STYLE_ELEMENT_ID)) return;
  const style = document.createElement("style");
  style.id = STYLE_ELEMENT_ID;
  style.textContent = BLUR_CSS;
  (document.head ?? document.documentElement).appendChild(style);
}

function removeBlurStyle(): void {
  document.getElementById(STYLE_ELEMENT_ID)?.remove();
}

function extractImageUrl(el: HTMLElement): string | null {
  if (el instanceof HTMLImageElement) {
    const raw = el.currentSrc || el.getAttribute("src");
    if (!raw || raw.startsWith("data:image/svg+xml")) return null;
    try {
      return new URL(raw, document.baseURI).href;
    } catch {
      return null;
    }
  }

  const bg = el.style.backgroundImage;
  if (bg && bg !== "none") {
    const match = bg.match(/url\(["']?(.*?)["']?\)/);
    const raw = match?.[1];
    if (!raw || raw.startsWith("data:image/svg+xml")) return null;
    try {
      return new URL(raw, document.baseURI).href;
    } catch {
      return null;
    }
  }

  return null;
}

const BADGE_CLASS = "hfm-video-filter-badge";

function openFilteredPlayer(targetUrl: string): void {
  const msg: ExtensionRequest = { type: "open_player", url: targetUrl };
  void browser.runtime.sendMessage(msg);
}

function isYoutubeWatchOrShorts(loc: Location): boolean {
  const host = loc.hostname.replace(/^www\./, "");
  if (host !== "youtube.com" && host !== "https://youtube.com") return false;
  return loc.pathname === "/watch" || loc.pathname.startsWith("/shorts/");
}

function pauseAllVideos(): void {
  for (const video of document.querySelectorAll("video")) {
    if (!video.paused) {
      video.pause();
    }
  }
}

function attachVideoBadge(video: HTMLVideoElement): void {
  if (video.dataset.hfmVideoHooked === "1") return;
  if (video.closest("ytd-video-preview")) return; // Ignore YouTube hover previews
  video.dataset.hfmVideoHooked = "1";

  const badge = document.createElement("button");
  badge.type = "button";
  badge.className = BADGE_CLASS;
  badge.textContent = "Filter Video (HFM)";
  Object.assign(badge.style, {
    position: "absolute",
    top: "10px",
    right: "10px",
    zIndex: "2147483646",
    padding: "6px 10px",
    borderRadius: "6px",
    border: "1px solid #646cff",
    background: "rgba(22, 24, 33, 0.92)",
    color: "#fff",
    fontSize: "12px",
    fontWeight: "600",
    cursor: "pointer",
  });

  badge.addEventListener("click", (e) => {
    e.preventDefault();
    e.stopPropagation();
    video.pause();
    openFilteredPlayer(window.location.href);
  });

  const parent = video.parentElement;
  if (parent) {
    if (getComputedStyle(parent).position === "static") {
      parent.style.position = "relative";
    }
    parent.appendChild(badge);
  }
}

function removeAllVideoBadges(): void {
  for (const badge of document.querySelectorAll(`.${BADGE_CLASS}`)) {
    badge.remove();
  }
  for (const video of document.querySelectorAll<HTMLVideoElement>("video[data-hfm-video-hooked]")) {
    delete video.dataset.hfmVideoHooked;
  }
}

export default defineContentScript({
  matches: ["<all_urls>"],
  runAt: "document_start",

  async main() {
    // 1. Inject pre-blur CSS synchronously before first paint to prevent flash
    injectBlurStyle();

    let active = false;
    let intersectionObserver: IntersectionObserver | null = null;
    let mutationObserver: MutationObserver | null = null;
    const inflightElements = new WeakSet<HTMLElement>();

    async function classifyElement(el: HTMLElement): Promise<void> {
      if (!active) return;

      const url = extractImageUrl(el);
      if (!url) return;

      if (el.getAttribute(CHECKED_URL_ATTR) === url && el.getAttribute(SAFE_ATTR) === "1") {
        return;
      }

      if (inflightElements.has(el) && el.getAttribute(CHECKED_URL_ATTR) === url) {
        return;
      }

      el.setAttribute(CHECKED_URL_ATTR, url);
      el.removeAttribute(SAFE_ATTR);
      inflightElements.add(el);

      try {
        const msg: ExtensionRequest = { type: "classify_image", url };
        const reply = (await browser.runtime.sendMessage(msg)) as ClassifyImageReply | undefined;

        // Only unblur if the element still displays the exact URL we classified
        if (reply?.safe && el.getAttribute(CHECKED_URL_ATTR) === url) {
          el.setAttribute(SAFE_ATTR, "1");
        }
      } catch {
        // Leave blurred if background worker is unreachable
      } finally {
        inflightElements.delete(el);
      }
    }

    function observeCandidate(el: HTMLElement): void {
      if (!active) return;

      if (el instanceof HTMLImageElement) {
        // Re-check whenever lazy-loaders swap src/srcset and finish loading
        if (!el.dataset.hfmLoadHooked) {
          el.dataset.hfmLoadHooked = "1";
          el.addEventListener("load", () => {
            if (active) {
              void classifyElement(el);
            }
          });
        }
      }

      intersectionObserver?.observe(el);
    }

    function scanTree(root: ParentNode): void {
      const candidates = root.querySelectorAll<HTMLElement>('img, [style*="background-image"]');
      for (const el of candidates) {
        observeCandidate(el);
      }
    }

    function startFiltering(): void {
      if (active) return;
      active = true;
      injectBlurStyle();

      intersectionObserver = new IntersectionObserver(
        (entries) => {
          for (const entry of entries) {
            if (entry.isIntersecting && entry.target instanceof HTMLElement) {
              void classifyElement(entry.target);
            }
          }
        },
        { rootMargin: "200px" },
      );

      mutationObserver = new MutationObserver((mutations) => {
        for (const m of mutations) {
          if (m.type === "childList") {
            for (const node of m.addedNodes) {
              if (!(node instanceof HTMLElement)) continue;
              if (node instanceof HTMLImageElement || node.style.backgroundImage !== "") {
                observeCandidate(node);
              }
              scanTree(node);
            }
          } else if (m.type === "attributes" && m.target instanceof HTMLElement) {
            const target = m.target;
            const currentUrl = extractImageUrl(target);
            if (currentUrl !== target.getAttribute(CHECKED_URL_ATTR)) {
              target.removeAttribute(SAFE_ATTR);
              observeCandidate(target);
            }
          }
        }
      });

      const attachObservers = () => {
        const target = document.body ?? document.documentElement;
        scanTree(target);
        mutationObserver?.observe(target, {
          childList: true,
          subtree: true,
          attributes: true,
          attributeFilter: ["src", "srcset", "style"],
        });
      };

      if (document.readyState === "loading") {
        document.addEventListener("DOMContentLoaded", attachObservers, { once: true });
      } else {
        attachObservers();
      }
    }

    function stopFiltering(): void {
      active = false;
      removeBlurStyle();
      intersectionObserver?.disconnect();
      intersectionObserver = null;
      mutationObserver?.disconnect();
      mutationObserver = null;
    }

    let videoActive = false;
    let videoObserver: MutationObserver | null = null;
    let lastInterceptedHref = "";

    function handleYoutubeRoute(): void {
      if (!videoActive || !isYoutubeWatchOrShorts(window.location)) return;
      if (lastInterceptedHref === window.location.href) return;
      lastInterceptedHref = window.location.href;
      pauseAllVideos();
      openFilteredPlayer(window.location.href);
    }

    function onVideoPlayCapture(event: Event): void {
      if (!videoActive) return;
      const target = event.target;
      if (!(target instanceof HTMLVideoElement)) return;
      if (target.closest("ytd-video-preview")) return;

      if (isYoutubeWatchOrShorts(window.location)) {
        target.pause();
        if (lastInterceptedHref !== window.location.href) {
          lastInterceptedHref = window.location.href;
          openFilteredPlayer(window.location.href);
        }
      } else {
        attachVideoBadge(target);
      }
    }

    function startVideoFiltering(): void {
      if (videoActive) return;
      videoActive = true;

      document.addEventListener("yt-navigate-finish", handleYoutubeRoute);
      document.addEventListener("play", onVideoPlayCapture, true);

      for (const v of document.querySelectorAll("video")) {
        attachVideoBadge(v);
      }

      videoObserver = new MutationObserver((mutations) => {
        for (const m of mutations) {
          for (const node of m.addedNodes) {
            if (!(node instanceof HTMLElement)) continue;
            if (node instanceof HTMLVideoElement) {
              attachVideoBadge(node);
            }
            for (const v of node.querySelectorAll("video")) {
              attachVideoBadge(v);
            }
          }
        }
      });

      const target = document.body ?? document.documentElement;
      if (target) {
        videoObserver.observe(target, { childList: true, subtree: true });
      }

      handleYoutubeRoute();
    }

    function stopVideoFiltering(): void {
      videoActive = false;
      lastInterceptedHref = "";
      document.removeEventListener("yt-navigate-finish", handleYoutubeRoute);
      document.removeEventListener("play", onVideoPlayCapture, true);
      videoObserver?.disconnect();
      videoObserver = null;
      removeAllVideoBadges();
    }

    function applySettings(settings: Settings): void {
      const allowed = isHostAllowed(settings, window.location.hostname);
      if (allowed && settings.features.image) {
        startFiltering();
      } else {
        stopFiltering();
      }

      if (allowed && settings.features.video) {
        startVideoFiltering();
      } else {
        stopVideoFiltering();
      }
    }

    // 2. Evaluate stored settings and either keep filtering or remove pre-blur immediately
    const initialSettings = await getSettings();
    applySettings(initialSettings);

    // 3. React live when user toggles settings in the popup
    browser.storage.onChanged.addListener((changes, areaName) => {
      if (areaName !== "local" || !changes.settings) return;
      void getSettings().then(applySettings);
    });
  },
});
