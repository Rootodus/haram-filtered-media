import {
  buildImageFrame,
  IMAGE_FORMAT_ENCODED,
  IMAGE_FORMAT_RGBA,
  TARGET_IMAGE_SIZE,
  type ClassifyImageReply,
  type ExtensionRequest,
  type ImageFilterResponse,
  type ModelKind,
} from "@/utils/protocol";
import { getSettings, isLoopbackServer, type Settings } from "@/utils/storage";

const MAX_CONCURRENT_JOBS = 4;
const MAX_CACHE_ENTRIES = 2000;
const MIN_FILTER_DIMENSION = 24;

interface PendingRequest {
  resolve: (reply: ClassifyImageReply) => void;
  timer: ReturnType<typeof setTimeout>;
}

let currentSettings: Settings | null = null;
let socket: WebSocket | null = null;
let socketReadyPromise: Promise<WebSocket> | null = null;
let nextReqId = 1;

const pendingWsRequests = new Map<number, PendingRequest>();
const urlResultCache = new Map<string, ClassifyImageReply>();
const inflightUrlLookups = new Map<string, Promise<ClassifyImageReply>>();

let activeJobs = 0;
const jobQueue: Array<() => void> = [];

function acquireSlot(): Promise<void> {
  if (activeJobs < MAX_CONCURRENT_JOBS) {
    activeJobs++;
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    jobQueue.push(() => {
      activeJobs++;
      resolve();
    });
  });
}

function releaseSlot(): void {
  activeJobs = Math.max(0, activeJobs - 1);
  const next = jobQueue.shift();
  if (next) next();
}

function cacheResult(url: string, reply: ClassifyImageReply): void {
  if (urlResultCache.size >= MAX_CACHE_ENTRIES) {
    const oldestKey = urlResultCache.keys().next().value;
    if (oldestKey !== undefined) {
      urlResultCache.delete(oldestKey);
    }
  }
  urlResultCache.set(url, reply);
}

async function ensureSettings(): Promise<Settings> {
  if (!currentSettings) {
    currentSettings = await getSettings();
  }
  return currentSettings;
}

function closeSocket(): void {
  if (socket) {
    socket.onclose = null;
    socket.onerror = null;
    socket.onmessage = null;
    socket.close();
    socket = null;
  }
  socketReadyPromise = null;
  for (const [id, pending] of pendingWsRequests) {
    clearTimeout(pending.timer);
    pending.resolve({ safe: false, error: "WebSocket disconnected" });
    pendingWsRequests.delete(id);
  }
}

function toWebSocketUrl(httpUrl: string, path: string, token: string): string {
  const url = new URL(path, httpUrl);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  if (token) {
    url.searchParams.set("token", token);
  }
  return url.toString();
}

async function getImageSocket(settings: Settings): Promise<WebSocket> {
  if (socket && socket.readyState === WebSocket.OPEN) {
    return socket;
  }
  if (socketReadyPromise) {
    return socketReadyPromise;
  }

  socketReadyPromise = new Promise<WebSocket>((resolve, reject) => {
    let wsUrl: string;
    try {
      wsUrl = toWebSocketUrl(settings.serverUrl, "/ws/image", settings.authToken);
    } catch (e) {
      socketReadyPromise = null;
      reject(new Error(`Invalid server URL: ${String(e)}`));
      return;
    }

    const ws = new WebSocket(wsUrl);
    ws.binaryType = "arraybuffer";

    const connectTimer = setTimeout(() => {
      ws.close();
      socketReadyPromise = null;
      reject(new Error("WebSocket connection timed out"));
    }, 5000);

    ws.onopen = () => {
      clearTimeout(connectTimer);
      socket = ws;
      socketReadyPromise = null;
      resolve(ws);
    };

    ws.onmessage = (event) => {
      if (typeof event.data !== "string") return;
      try {
        const resp = JSON.parse(event.data) as ImageFilterResponse;
        const pending = pendingWsRequests.get(resp.id);
        if (!pending) return;

        clearTimeout(pending.timer);
        pendingWsRequests.delete(resp.id);

        if (resp.error !== undefined) {
          pending.resolve({ safe: false, error: resp.error });
        } else {
          pending.resolve({
            safe: resp.safe === true,
            ...(resp.coverage !== undefined ? { coverage: resp.coverage } : {}),
          });
        }
      } catch {
        // Ignore malformed server message
      }
    };

    ws.onerror = () => {
      clearTimeout(connectTimer);
      socketReadyPromise = null;
      reject(new Error("WebSocket connection failed"));
    };

    ws.onclose = () => {
      clearTimeout(connectTimer);
      if (socket === ws) {
        closeSocket();
      }
    };
  });

  return socketReadyPromise;
}

type PreparedImage =
  | { skip: true }
  | {
      skip: false;
      format: typeof IMAGE_FORMAT_RGBA | typeof IMAGE_FORMAT_ENCODED;
      bytes: Uint8Array;
    };

async function prepareImagePayload(url: string, useRawRgba: boolean): Promise<PreparedImage> {
  if (url.startsWith("data:image/svg+xml")) {
    return { skip: true };
  }

  const res = await fetch(url, { credentials: "include" });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} fetching image`);
  }

  const blob = await res.blob();
  const bitmap = await createImageBitmap(blob);

  try {
    if (bitmap.width < MIN_FILTER_DIMENSION || bitmap.height < MIN_FILTER_DIMENSION) {
      return { skip: true };
    }

    const canvas = new OffscreenCanvas(TARGET_IMAGE_SIZE, TARGET_IMAGE_SIZE);
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      throw new Error("2D OffscreenCanvas context unavailable");
    }

    ctx.drawImage(bitmap, 0, 0, TARGET_IMAGE_SIZE, TARGET_IMAGE_SIZE);

    if (useRawRgba) {
      const imgData = ctx.getImageData(0, 0, TARGET_IMAGE_SIZE, TARGET_IMAGE_SIZE);
      return {
        skip: false,
        format: IMAGE_FORMAT_RGBA,
        bytes: new Uint8Array(imgData.data.buffer),
      };
    }

    const encodedBlob = await canvas.convertToBlob({ type: "image/webp", quality: 0.8 });
    const buf = await encodedBlob.arrayBuffer();
    return {
      skip: false,
      format: IMAGE_FORMAT_ENCODED,
      bytes: new Uint8Array(buf),
    };
  } finally {
    bitmap.close();
  }
}

async function classifyImageUrl(url: string): Promise<ClassifyImageReply> {
  const cached = urlResultCache.get(url);
  if (cached) return cached;

  const existing = inflightUrlLookups.get(url);
  if (existing) return existing;

  const task = (async (): Promise<ClassifyImageReply> => {
    await acquireSlot();
    try {
      const settings = await ensureSettings();
      if (!settings.globalEnabled || !settings.features.image) {
        return { safe: true };
      }

      const useRawRgba = isLoopbackServer(settings.serverUrl);
      const prepared = await prepareImagePayload(url, useRawRgba);
      if (prepared.skip) {
        const reply: ClassifyImageReply = { safe: true };
        cacheResult(url, reply);
        return reply;
      }

      const ws = await getImageSocket(settings);
      const reqId = nextReqId++;
      const frame = buildImageFrame(
        reqId,
        prepared.format,
        TARGET_IMAGE_SIZE,
        TARGET_IMAGE_SIZE,
        prepared.bytes,
      );

      const reply = await new Promise<ClassifyImageReply>((resolve) => {
        const timer = setTimeout(() => {
          pendingWsRequests.delete(reqId);
          resolve({ safe: false, error: "Inference timed out" });
        }, 10_000);

        pendingWsRequests.set(reqId, { resolve, timer });
        ws.send(frame);
      });

      if (!reply.error) {
        cacheResult(url, reply);
      }
      return reply;
    } catch (e) {
      return { safe: false, error: e instanceof Error ? e.message : String(e) };
    } finally {
      releaseSlot();
      inflightUrlLookups.delete(url);
    }
  })();

  inflightUrlLookups.set(url, task);
  return task;
}

async function toggleServerModel(model: ModelKind, enabled: boolean): Promise<void> {
  const settings = await ensureSettings();
  const endpoint = new URL("/models/toggle", settings.serverUrl);
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
  };
  if (settings.authToken) {
    headers["Authorization"] = `Bearer ${settings.authToken}`;
  }

  await fetch(endpoint.toString(), {
    method: "POST",
    headers,
    body: JSON.stringify({ model, enabled }),
  });
}

export default defineBackground(() => {
  browser.runtime.onMessage.addListener((rawMsg: unknown, _sender, sendResponse) => {
    const msg = rawMsg as ExtensionRequest | undefined;
    if (!msg || typeof msg !== "object" || !("type" in msg)) {
      return false;
    }

    if (msg.type === "settings_changed") {
      currentSettings = null;
      urlResultCache.clear();
      closeSocket();
      void ensureSettings();
      return false;
    }

    if (msg.type === "toggle_model") {
      toggleServerModel(msg.model, msg.enabled).catch((e) => {
        console.warn("[HFM] Failed to toggle model:", e);
      });
      return false;
    }

    if (msg.type === "open_player") {
      const playerUrl = new URL(browser.runtime.getURL("/player.html"));
      if (msg.url) {
        playerUrl.searchParams.set("url", msg.url);
      }
      void browser.tabs.create({ url: playerUrl.toString() });
      return false;
    }

    if (msg.type === "classify_image") {
      classifyImageUrl(msg.url).then(sendResponse);
      return true;
    }

    return false;
  });
});
