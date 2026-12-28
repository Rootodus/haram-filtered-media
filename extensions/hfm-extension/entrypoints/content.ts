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

    function applySettings(settings: Settings): void {
      const shouldFilter =
        settings.features.image && isHostAllowed(settings, window.location.hostname);
      if (shouldFilter) {
        startFiltering();
      } else {
        stopFiltering();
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
