import {
  buildFileRangePacket,
  MEDIA_STREAM_AUDIO,
  MEDIA_STREAM_VIDEO,
  MEDIA_VIDEO_FORMAT_ENCODED,
  MEDIA_VIDEO_FORMAT_RGBA,
  MEDIA_VIDEO_HEIGHT,
  MEDIA_VIDEO_WIDTH,
  parseMediaPacket,
  type MediaClientMsg,
  type MediaServerMsg,
} from "@/utils/protocol";
import { getSettings, type Settings } from "@/utils/storage";
const workletUrl = browser.runtime.getURL("/worklet.js");

const IDB_NAME = "hfm-player-state";
const IDB_STORE = "handles";
const LAST_HANDLE_KEY = "lastFileHandle";

interface FileSystemFileHandleLike {
  name: string;
  getFile(): Promise<File>;
  queryPermission?(desc: { mode: "read" }): Promise<PermissionState>;
  requestPermission?(desc: { mode: "read" }): Promise<PermissionState>;
}

function openHandlesDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(IDB_NAME, 1);
    req.onupgradeneeded = () => {
      req.result.createObjectStore(IDB_STORE);
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

async function saveLastFileHandle(handle: FileSystemFileHandleLike): Promise<void> {
  try {
    const db = await openHandlesDb();
    const tx = db.transaction(IDB_STORE, "readwrite");
    tx.objectStore(IDB_STORE).put(handle, LAST_HANDLE_KEY);
  } catch {
    // Ignore IndexedDB errors in private browsing
  }
}

async function loadLastFileHandle(): Promise<FileSystemFileHandleLike | null> {
  try {
    const db = await openHandlesDb();
    return await new Promise((resolve) => {
      const tx = db.transaction(IDB_STORE, "readonly");
      const req = tx.objectStore(IDB_STORE).get(LAST_HANDLE_KEY);
      req.onsuccess = () => resolve((req.result as FileSystemFileHandleLike | undefined) ?? null);
      req.onerror = () => resolve(null);
    });
  } catch {
    return null;
  }
}

function formatNs(ns: number): string {
  if (!Number.isFinite(ns) || ns <= 0) return "0:00";
  const totalSec = Math.floor(ns / 1_000_000_000);
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  return h > 0
    ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
    : `${m}:${String(s).padStart(2, "0")}`;
}

function requireEl<T extends HTMLElement>(id: string): T {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing #${id}`);
  return el as T;
}

const dropZone = requireEl<HTMLElement>("drop-zone");
const mediaTitle = requireEl<HTMLElement>("media-title");
const urlForm = requireEl<HTMLFormElement>("url-form");
const urlInput = requireEl<HTMLInputElement>("url-input");
const preferH264Checkbox = requireEl<HTMLInputElement>("prefer-h264");
const pickFileBtn = requireEl<HTMLButtonElement>("pick-file-btn");
const fileInput = requireEl<HTMLInputElement>("file-input");

const canvas = requireEl<HTMLCanvasElement>("video-canvas");
const ctx2d = canvas.getContext("2d")!;
const overlayBanner = requireEl<HTMLElement>("overlay-banner");

const timeCurrent = requireEl<HTMLElement>("time-current");
const timeTotal = requireEl<HTMLElement>("time-total");
const scrubber = requireEl<HTMLInputElement>("scrubber");
const seekBackBtn = requireEl<HTMLButtonElement>("seek-back-btn");
const playPauseBtn = requireEl<HTMLButtonElement>("play-pause-btn");
const seekFwdBtn = requireEl<HTMLButtonElement>("seek-fwd-btn");
const volumeSlider = requireEl<HTMLInputElement>("volume-slider");

const filterVisionCheckbox = requireEl<HTMLInputElement>("filter-vision");
const filterAudioCheckbox = requireEl<HTMLInputElement>("filter-audio");
const toggleDrawerBtn = requireEl<HTMLButtonElement>("toggle-drawer-btn");
const fullscreenBtn = requireEl<HTMLButtonElement>("fullscreen-btn");
const telemetryDrawer = requireEl<HTMLElement>("telemetry-drawer");

const statFps = requireEl<HTMLElement>("stat-fps");
const statAudio = requireEl<HTMLElement>("stat-audio");
const statState = requireEl<HTMLElement>("stat-state");
const statServer = requireEl<HTMLElement>("stat-server");
const errorLog = requireEl<HTMLElement>("error-log");

let ws: WebSocket | null = null;
let audioCtx: AudioContext | null = null;
let workletNode: AudioWorkletNode | null = null;
let gainNode: GainNode | null = null;

let activeLocalFile: File | null = null;
let durationNs = 0;
let positionNs = 0;
let isPlaying = false;
let isScrubbing = false;
let activeGeneration = 0n;

let framesThisSecond = 0;
let audioChunksReceived = 0;

function appendLog(line: string): void {
  const stamp = new Date().toLocaleTimeString();
  errorLog.textContent += `[${stamp}] ${line}\n`;
  errorLog.scrollTop = errorLog.scrollHeight;
}

const DEBUG_LOGS = new URLSearchParams(window.location.search).has("debug");

function debugLog(line: string): void {
  if (DEBUG_LOGS) {
    appendLog(`[DEBUG] ${line}`);
  }
}

function sendWs(msg: MediaClientMsg): void {
  if (ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify(msg));
  }
}

async function ensureAudioPipeline(): Promise<void> {
  if (!audioCtx) {
    audioCtx = new AudioContext({ sampleRate: 44_100 });
    await audioCtx.audioWorklet.addModule(workletUrl);
    workletNode = new AudioWorkletNode(audioCtx, "hfm-pcm-processor", {
      outputChannelCount: [2],
    });
    gainNode = audioCtx.createGain();
    gainNode.gain.value = Number(volumeSlider.value);

    workletNode.port.onmessage = (ev: MessageEvent<{ type: string; frames?: number }>) => {
      if (ev.data?.type === "progress" && typeof ev.data.frames === "number") {
        sendWs({ type: "audio_progress", frames: ev.data.frames });
      }
    };

    workletNode.connect(gainNode);
    gainNode.connect(audioCtx.destination);
  }
  if (audioCtx.state === "suspended") {
    await audioCtx.resume();
  }
}

function connectMediaSocket(settings: Settings): Promise<WebSocket> {
  if (ws && ws.readyState === WebSocket.OPEN) {
    return Promise.resolve(ws);
  }

  return new Promise((resolve, reject) => {
    const endpoint = new URL("/ws/media", settings.serverUrl);
    endpoint.protocol = endpoint.protocol === "https:" ? "wss:" : "ws:";
    if (settings.authToken) {
      endpoint.searchParams.set("token", settings.authToken);
    }

    statServer.textContent = endpoint.host;
    const sock = new WebSocket(endpoint.toString());
    sock.binaryType = "arraybuffer";

    sock.onopen = () => {
      ws = sock;
      resolve(sock);
    };

    sock.onerror = () => {
      appendLog("WebSocket error connecting to /ws/media");
      reject(new Error("WebSocket error"));
    };

    sock.onclose = () => {
      if (ws === sock) ws = null;
      statState.textContent = "Disconnected";
    };

    sock.onmessage = (event) => {
      if (event.data instanceof ArrayBuffer) {
        void handleBinaryMediaPacket(event.data);
      } else if (typeof event.data === "string") {
        void handleJsonServerMsg(JSON.parse(event.data) as MediaServerMsg);
      }
    };
  });
}

async function handleBinaryMediaPacket(buffer: ArrayBuffer): Promise<void> {
  const pkt = parseMediaPacket(buffer);
  if (!pkt) return;

  if (pkt.generation < activeGeneration) {
    return;
  }
  activeGeneration = pkt.generation;

  if (pkt.stream === MEDIA_STREAM_AUDIO) {
    audioChunksReceived++;
    statAudio.textContent = String(audioChunksReceived);
    const aligned = new Float32Array(
      pkt.payload.buffer.slice(
        pkt.payload.byteOffset,
        pkt.payload.byteOffset + pkt.payload.byteLength,
      ),
    );
    workletNode?.port.postMessage({ type: "push", samples: aligned }, [aligned.buffer]);
    return;
  }

  if (pkt.stream === MEDIA_STREAM_VIDEO) {
    framesThisSecond++;
    overlayBanner.classList.add("hidden");

    if (pkt.format === MEDIA_VIDEO_FORMAT_RGBA) {
      const clamped = new Uint8ClampedArray(
        pkt.payload.buffer,
        pkt.payload.byteOffset,
        MEDIA_VIDEO_WIDTH * MEDIA_VIDEO_HEIGHT * 4,
      );
      const imgData = new ImageData(clamped, MEDIA_VIDEO_WIDTH, MEDIA_VIDEO_HEIGHT);
      ctx2d.putImageData(imgData, 0, 0);
    } else if (pkt.format === MEDIA_VIDEO_FORMAT_ENCODED) {
      const blob = new Blob([pkt.payload], { type: "image/jpeg" });
      const bitmap = await createImageBitmap(blob);
      ctx2d.drawImage(bitmap, 0, 0, MEDIA_VIDEO_WIDTH, MEDIA_VIDEO_HEIGHT);
      bitmap.close();
    }
  }
}

async function handleJsonServerMsg(msg: MediaServerMsg): Promise<void> {
  switch (msg.type) {
    case "loaded":
      mediaTitle.textContent = msg.title;
      durationNs = msg.duration_ns;
      positionNs = 0;
      timeTotal.textContent = formatNs(durationNs);
      timeCurrent.textContent = "0:00";
      scrubber.value = "0";
      isPlaying = true;
      playPauseBtn.textContent = "Pause";
      overlayBanner.classList.add("hidden");
      debugLog(
        `loaded title="${msg.title}" duration=${formatNs(msg.duration_ns)} hasAudio=${msg.has_audio}`,
      );
      break;

    case "state": {
      const nextLabel =
        msg.state === "Paused" && durationNs > 0 && msg.position_ns >= durationNs
          ? "Ended"
          : msg.buffering
            ? `${msg.state} (Buffering)`
            : msg.state;
      if (statState.textContent !== nextLabel) {
        debugLog(`state -> ${nextLabel} pos=${formatNs(msg.position_ns)}`);
      }
      statState.textContent = nextLabel;
      isPlaying = msg.state === "Playing";
      playPauseBtn.textContent = isPlaying ? "Pause" : "Play";
      if (!isScrubbing && durationNs > 0) {
        positionNs = msg.position_ns;
        timeCurrent.textContent = formatNs(positionNs);
        scrubber.value = String(Math.min(1000, Math.round((positionNs / durationNs) * 1000)));
      }
      break;
    }

    case "read_range": {
      if (!activeLocalFile || !ws || ws.readyState !== WebSocket.OPEN) {
        sendWs({
          type: "file_range_data",
          req_id: msg.req_id,
          data_b64: "",
          error: "No local file selected",
        });
        return;
      }
      try {
        const slice = activeLocalFile.slice(msg.offset, msg.offset + msg.length);
        const buf = await slice.arrayBuffer();
        ws.send(buildFileRangePacket(msg.req_id, new Uint8Array(buf)));
      } catch (e) {
        sendWs({
          type: "file_range_data",
          req_id: msg.req_id,
          data_b64: "",
          error: e instanceof Error ? e.message : String(e),
        });
      }
      break;
    }

    case "eos":
      isPlaying = false;
      playPauseBtn.textContent = "Play";
      statState.textContent = "Ended";
      debugLog(`eos received at pos=${formatNs(positionNs)} / ${formatNs(durationNs)}`);
      break;

    case "error":
      appendLog(msg.message);
      telemetryDrawer.classList.remove("hidden");
      break;
  }
}

async function loadStreamUrl(url: string): Promise<void> {
  const trimmed = url.trim();
  if (!trimmed) return;

  activeLocalFile = null;
  activeGeneration = 0n;
  audioChunksReceived = 0;
  overlayBanner.textContent = "Resolving stream...";
  overlayBanner.classList.remove("hidden");

  const settings = await getSettings();
  await connectMediaSocket(settings);

  sendWs({
    type: "load_url",
    url: trimmed,
    prefer_h264: preferH264Checkbox.checked,
    vision: filterVisionCheckbox.checked,
    audio: filterAudioCheckbox.checked,
  });

  try {
    await ensureAudioPipeline();
    workletNode?.port.postMessage({ type: "clear" });
  } catch (e) {
    appendLog(`AudioWorklet warning: ${e instanceof Error ? e.message : String(e)}`);
  }
}

async function loadLocalFile(file: File, handle?: FileSystemFileHandleLike): Promise<void> {
  activeLocalFile = file;
  activeGeneration = 0n;
  audioChunksReceived = 0;
  urlInput.value = "";
  overlayBanner.textContent = `Opening ${file.name}...`;
  overlayBanner.classList.remove("hidden");

  if (handle) {
    await saveLastFileHandle(handle);
  }

  const settings = await getSettings();
  await connectMediaSocket(settings);

  sendWs({
    type: "load_browser_file",
    name: file.name,
    size: file.size,
    vision: filterVisionCheckbox.checked,
    audio: filterAudioCheckbox.checked,
  });

  try {
    await ensureAudioPipeline();
    workletNode?.port.postMessage({ type: "clear" });
  } catch (e) {
    appendLog(`AudioWorklet warning: ${e instanceof Error ? e.message : String(e)}`);
  }
}

function triggerSeek(deltaNs: number): void {
  activeGeneration += 1n;
  positionNs = Math.max(0, Math.min(durationNs || Infinity, positionNs + deltaNs));
  timeCurrent.textContent = formatNs(positionNs);
  if (durationNs > 0) {
    scrubber.value = String(Math.min(1000, Math.round((positionNs / durationNs) * 1000)));
  }
  workletNode?.port.postMessage({ type: "clear" });
  debugLog(`seek delta=${(deltaNs / 1e9).toFixed(2)}s target=${formatNs(positionNs)}`);
  sendWs({ type: "seek", delta_ns: Math.round(deltaNs) });
}

// ============================================================================
// UI Event Listeners & Startup
// ============================================================================

urlForm.addEventListener("submit", (e) => {
  e.preventDefault();
  void loadStreamUrl(urlInput.value);
});

pickFileBtn.addEventListener("click", async () => {
  const showPicker = (
    window as unknown as {
      showOpenFilePicker?: (opts: unknown) => Promise<FileSystemFileHandleLike[]>;
    }
  ).showOpenFilePicker;

  if (showPicker) {
    try {
      const lastHandle = await loadLastFileHandle();
      const [handle] = await showPicker({
        id: "hfm-media-picker",
        mode: "read",
        ...(lastHandle ? { startIn: lastHandle } : {}),
        types: [
          {
            description: "Video & Audio Media",
            accept: {
              "video/*": [".mp4", ".mkv", ".webm", ".mov", ".avi", ".flv", ".ts"],
              "audio/*": [".mp3", ".m4a", ".aac", ".opus", ".ogg", ".flac", ".wav"],
            },
          },
        ],
      });
      if (handle) {
        const file = await handle.getFile();
        await loadLocalFile(file, handle);
      }
      return;
    } catch (err) {
      if ((err as DOMException)?.name === "AbortError") return;
    }
  }

  fileInput.click();
});

fileInput.addEventListener("change", () => {
  const file = fileInput.files?.[0];
  if (file) {
    void loadLocalFile(file);
  }
});

let dragDepth = 0;

function clearDragOverlay(): void {
  dragDepth = 0;
  dropZone.classList.remove("drag-over");
}

window.addEventListener("dragenter", (e) => {
  if (!e.dataTransfer?.types.includes("Files")) return;
  e.preventDefault();
  dragDepth++;
  dropZone.classList.add("drag-over");
});

window.addEventListener("dragover", (e) => {
  if (!e.dataTransfer?.types.includes("Files")) return;
  e.preventDefault();
});

window.addEventListener("dragleave", () => {
  dragDepth = Math.max(0, dragDepth - 1);
  if (dragDepth === 0) {
    clearDragOverlay();
  }
});

window.addEventListener("drop", clearDragOverlay);
window.addEventListener("dragend", clearDragOverlay);
window.addEventListener("blur", clearDragOverlay);

dropZone.addEventListener("drop", async (e) => {
  e.preventDefault();
  dropZone.classList.remove("drag-over");

  const item = e.dataTransfer?.items?.[0] as
    | (DataTransferItem & { getAsFileSystemHandle?: () => Promise<FileSystemFileHandleLike> })
    | undefined;

  if (item?.getAsFileSystemHandle) {
    try {
      const handle = await item.getAsFileSystemHandle();
      if (handle && "getFile" in handle) {
        const file = await handle.getFile();
        await loadLocalFile(file, handle);
        return;
      }
    } catch {
      // Fall back to DataTransfer.files
    }
  }

  const file = e.dataTransfer?.files?.[0];
  if (file) {
    void loadLocalFile(file);
  }
});

playPauseBtn.addEventListener("click", async () => {
  await ensureAudioPipeline();
  if (isPlaying) {
    sendWs({ type: "pause" });
    workletNode?.port.postMessage({ type: "set_playing", playing: false });
  } else {
    sendWs({ type: "play" });
    workletNode?.port.postMessage({ type: "set_playing", playing: true });
  }
});

seekBackBtn.addEventListener("click", () => triggerSeek(-10_000_000_000));
seekFwdBtn.addEventListener("click", () => triggerSeek(10_000_000_000));

scrubber.addEventListener("input", () => {
  isScrubbing = true;
  if (durationNs > 0) {
    const targetNs = (Number(scrubber.value) / 1000) * durationNs;
    timeCurrent.textContent = formatNs(targetNs);
  }
});

scrubber.addEventListener("change", () => {
  isScrubbing = false;
  if (durationNs > 0) {
    const targetNs = (Number(scrubber.value) / 1000) * durationNs;
    triggerSeek(targetNs - positionNs);
  }
});

volumeSlider.addEventListener("input", () => {
  if (gainNode) {
    gainNode.gain.value = Number(volumeSlider.value);
  }
});

filterVisionCheckbox.addEventListener("change", () => {
  sendWs({ type: "set_filters", vision: filterVisionCheckbox.checked });
});

filterAudioCheckbox.addEventListener("change", () => {
  sendWs({ type: "set_filters", audio: filterAudioCheckbox.checked });
});

toggleDrawerBtn.addEventListener("click", () => {
  telemetryDrawer.classList.toggle("hidden");
});

fullscreenBtn.addEventListener("click", () => {
  if (!document.fullscreenElement) {
    void canvas.requestFullscreen();
  } else {
    void document.exitFullscreen();
  }
});

document.addEventListener("keydown", (e) => {
  if (document.activeElement === urlInput) return;
  if (e.code === "Space") {
    e.preventDefault();
    playPauseBtn.click();
  } else if (e.code === "ArrowLeft") {
    e.preventDefault();
    triggerSeek(-10_000_000_000);
  } else if (e.code === "ArrowRight") {
    e.preventDefault();
    triggerSeek(10_000_000_000);
  }
});

setInterval(() => {
  statFps.textContent = framesThisSecond.toFixed(1);
  framesThisSecond = 0;
}, 1000);

// Auto-load ?url=... query param when opened from popup or content script interception
const initialUrl = new URLSearchParams(window.location.search).get("url");
if (initialUrl) {
  urlInput.value = initialUrl;
  overlayBanner.textContent =
    "Click Play or press Enter to start filtered playback (browser requires user gesture for audio).";
  // Attempt immediate load; AudioContext resumes automatically on first click/keypress if suspended
  void loadStreamUrl(initialUrl);
}
