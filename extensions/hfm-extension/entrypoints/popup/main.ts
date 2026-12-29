import "./style.css";
import type { ExtensionRequest, ModelKind } from "@/utils/protocol";
import { getSettings, isLoopbackServer, saveSettings } from "@/utils/storage";

function requireElement<T extends HTMLElement>(id: string): T {
  const el = document.getElementById(id);
  if (!el) {
    throw new Error(`Missing required popup element #${id}`);
  }
  return el as T;
}

document.addEventListener("DOMContentLoaded", async () => {
  const globalToggle = requireElement<HTMLInputElement>("global-toggle");
  const siteToggle = requireElement<HTMLInputElement>("site-toggle");
  const featImageToggle = requireElement<HTMLInputElement>("feat-image");
  const featVideoToggle = requireElement<HTMLInputElement>("feat-video");
  const featTextToggle = requireElement<HTMLInputElement>("feat-text");

  const domainLabel = requireElement<HTMLElement>("current-domain");
  const statusBadge = requireElement<HTMLElement>("server-status");
  const statusText = requireElement<HTMLElement>("status-text");

  const permissionBanner = requireElement<HTMLElement>("permission-banner");
  const grantPermissionBtn = requireElement<HTMLButtonElement>("grant-permission-btn");

  const serverUrlInput = requireElement<HTMLInputElement>("server-url");
  const authTokenInput = requireElement<HTMLInputElement>("auth-token");
  const saveConnectionBtn = requireElement<HTMLButtonElement>("save-connection-btn");
  const openPlayerBtn = requireElement<HTMLButtonElement>("open-player-btn");

  // 1. Check Firefox/Chrome <all_urls> host permission status
  async function refreshPermissionBanner(): Promise<void> {
    try {
      const granted = await browser.permissions.contains({ origins: ["<all_urls>"] });
      permissionBanner.classList.toggle("hidden", granted);
    } catch {
      permissionBanner.classList.add("hidden");
    }
  }

  grantPermissionBtn.addEventListener("click", async () => {
    try {
      const granted = await browser.permissions.request({ origins: ["<all_urls>"] });
      permissionBanner.classList.toggle("hidden", granted);
    } catch {
      // User dismissed prompt
    }
  });

  // 2. Check Server Status (/health + authenticated /models/status)
  async function checkServerStatus(serverUrl: string, authToken: string): Promise<void> {
    try {
      const healthUrl = new URL("/health", serverUrl).toString();
      const healthRes = await fetch(healthUrl, { signal: AbortSignal.timeout(1500) });
      if (!healthRes.ok) {
        throw new Error("Health check failed");
      }

      if (!authToken && !isLoopbackServer(serverUrl)) {
        statusBadge.classList.remove("online");
        statusBadge.classList.add("offline");
        statusText.textContent = "Token needed";
        return;
      }

      const statusUrl = new URL("/models/status", serverUrl).toString();
      const headers: Record<string, string> = {};
      if (authToken) {
        headers["Authorization"] = `Bearer ${authToken}`;
      }
      const authRes = await fetch(statusUrl, {
        headers,
        signal: AbortSignal.timeout(1500),
      });

      if (authRes.status === 401) {
        statusBadge.classList.remove("online");
        statusBadge.classList.add("offline");
        statusText.textContent = "Invalid token";
        return;
      }

      if (authRes.ok) {
        statusBadge.classList.remove("offline");
        statusBadge.classList.add("online");
        statusText.textContent = "Connected";
        return;
      }
    } catch {
      // Server unreachable
    }

    statusBadge.classList.remove("online");
    statusBadge.classList.add("offline");
    statusText.textContent = "Server offline";
  }

  // 3. Load current tab URL and stored settings
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  let currentDomain = "";

  if (tab?.url && tab.url.startsWith("http")) {
    try {
      currentDomain = new URL(tab.url).hostname;
      domainLabel.textContent = currentDomain;
    } catch {
      domainLabel.textContent = "Invalid URL";
    }
  } else {
    domainLabel.textContent = "Not a web page";
    siteToggle.disabled = true;
  }

  const settings = await getSettings();

  globalToggle.checked = settings.globalEnabled;
  featImageToggle.checked = settings.features.image;
  featVideoToggle.checked = settings.features.video;
  featTextToggle.checked = settings.features.text;
  serverUrlInput.value = settings.serverUrl;
  authTokenInput.value = settings.authToken;

  if (currentDomain) {
    siteToggle.checked = settings.allowlist.includes(currentDomain);
  }
  if (!settings.globalEnabled) {
    siteToggle.disabled = true;
  }

  function notifySettingsChanged(): void {
    const msg: ExtensionRequest = { type: "settings_changed" };
    void browser.runtime.sendMessage(msg);
  }

  function notifyToggleModel(model: ModelKind, enabled: boolean): void {
    const msg: ExtensionRequest = { type: "toggle_model", model, enabled };
    void browser.runtime.sendMessage(msg);
  }

  // 4. Event Listeners
  globalToggle.addEventListener("change", async () => {
    settings.globalEnabled = globalToggle.checked;
    await saveSettings(settings);
    siteToggle.disabled = !globalToggle.checked || !currentDomain;
    notifySettingsChanged();
  });

  siteToggle.addEventListener("change", async () => {
    if (!currentDomain) return;

    if (siteToggle.checked) {
      if (!settings.allowlist.includes(currentDomain)) {
        settings.allowlist.push(currentDomain);
      }
    } else {
      settings.allowlist = settings.allowlist.filter((d) => d !== currentDomain);
    }

    await saveSettings(settings);
    notifySettingsChanged();
  });

  featImageToggle.addEventListener("change", async () => {
    settings.features.image = featImageToggle.checked;
    await saveSettings(settings);
    notifySettingsChanged();
    notifyToggleModel("vision", featImageToggle.checked);
  });

  featVideoToggle.addEventListener("change", async () => {
    settings.features.video = featVideoToggle.checked;
    await saveSettings(settings);
    notifySettingsChanged();
    notifyToggleModel("audio", featVideoToggle.checked);
  });

  featTextToggle.addEventListener("change", async () => {
    settings.features.text = featTextToggle.checked;
    await saveSettings(settings);
    notifySettingsChanged();
    notifyToggleModel("text", featTextToggle.checked);
  });

  saveConnectionBtn.addEventListener("click", async () => {
    const rawUrl = serverUrlInput.value.trim() || "http://127.0.0.1:8377";
    settings.serverUrl = rawUrl;
    settings.authToken = authTokenInput.value.trim();
    await saveSettings(settings);
    notifySettingsChanged();
    await checkServerStatus(settings.serverUrl, settings.authToken);
  });

  openPlayerBtn.addEventListener("click", async () => {
    const playerUrl = new URL(browser.runtime.getURL("/player.html"));
    if (tab?.url && (tab.url.startsWith("http://") || tab.url.startsWith("https://"))) {
      playerUrl.searchParams.set("url", tab.url);
    }
    await browser.tabs.create({ url: playerUrl.toString() });
    window.close();
  });

  await refreshPermissionBanner();
  await checkServerStatus(settings.serverUrl, settings.authToken);
});
