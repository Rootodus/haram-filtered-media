export interface FeatureToggles {
  image: boolean;
  video: boolean;
  text: boolean;
}

export interface Settings {
  globalEnabled: boolean;
  allowlist: string[];
  serverUrl: string;
  authToken: string;
  features: FeatureToggles;
}

export const DEFAULT_SETTINGS: Settings = {
  globalEnabled: true,
  allowlist: [],
  serverUrl: "http://127.0.0.1:8377",
  authToken: "",
  features: {
    image: true,
    video: true,
    text: false,
  },
};

export async function getSettings(): Promise<Settings> {
  const data = await browser.storage.local.get("settings");
  const saved = data.settings as Partial<Settings> | undefined;

  return {
    ...DEFAULT_SETTINGS,
    ...saved,
    features: {
      ...DEFAULT_SETTINGS.features,
      ...saved?.features,
    },
  };
}

export async function saveSettings(settings: Settings): Promise<void> {
  await browser.storage.local.set({ settings });
}

export function isHostAllowed(settings: Settings, hostname: string): boolean {
  if (!settings.globalEnabled || !hostname) return false;
  return settings.allowlist.includes(hostname);
}

export function isLoopbackServer(serverUrl: string): boolean {
  try {
    const { hostname } = new URL(serverUrl);
    return (
      hostname === "127.0.0.1" ||
      hostname === "localhost" ||
      hostname === "::1" ||
      hostname === "[::1]"
    );
  } catch {
    return false;
  }
}
