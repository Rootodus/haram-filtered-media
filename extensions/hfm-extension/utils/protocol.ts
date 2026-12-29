export const IMAGE_HEADER_LEN = 13;
export const IMAGE_FORMAT_RGBA = 0;
export const IMAGE_FORMAT_ENCODED = 1;
export const TARGET_IMAGE_SIZE = 192;

export type ModelKind = "vision" | "audio" | "text";

export interface ImageFilterResponse {
  id: number;
  safe?: boolean;
  coverage?: number;
  error?: string;
}

export interface ModelsStatusResponse {
  vision: boolean;
  audio: boolean;
  text: boolean;
}

/** Messages sent from content scripts or popup to background.ts */
export type ExtensionRequest =
  | { type: "classify_image"; url: string }
  | { type: "settings_changed" }
  | { type: "toggle_model"; model: ModelKind; enabled: boolean }
  | { type: "open_player"; url: string };

export interface ClassifyImageReply {
  safe: boolean;
  coverage?: number;
  error?: string;
}

/**
 * Pack a 13-byte little-endian header + pixel/encoded payload matching
 * `crates/hfm-server/src/protocol.rs`.
 */
export function buildImageFrame(
  reqId: number,
  format: typeof IMAGE_FORMAT_RGBA | typeof IMAGE_FORMAT_ENCODED,
  width: number,
  height: number,
  payload: Uint8Array,
): ArrayBuffer {
  const buffer = new ArrayBuffer(IMAGE_HEADER_LEN + payload.byteLength);
  const view = new DataView(buffer);
  view.setBigUint64(0, BigInt(reqId), true);
  view.setUint8(8, format);
  view.setUint16(9, width, true);
  view.setUint16(11, height, true);

  new Uint8Array(buffer, IMAGE_HEADER_LEN).set(payload);
  return buffer;
}

// ============================================================================
// `/ws/media` Wire Protocol
// ============================================================================

export const MEDIA_HEADER_LEN = 18;
export const MEDIA_STREAM_VIDEO = 0;
export const MEDIA_STREAM_AUDIO = 1;

export const MEDIA_VIDEO_FORMAT_RGBA = 0;
export const MEDIA_VIDEO_FORMAT_ENCODED = 1;
export const MEDIA_AUDIO_FORMAT_F32LE = 0;

export const MEDIA_VIDEO_WIDTH = 960;
export const MEDIA_VIDEO_HEIGHT = 540;
export const MEDIA_SAMPLE_RATE = 44_100;

export type MediaClientMsg =
  | {
      type: "load_url";
      url: string;
      prefer_h264?: boolean;
      vision?: boolean;
      audio?: boolean;
    }
  | {
      type: "load_browser_file";
      name: string;
      size: number;
      vision?: boolean;
      audio?: boolean;
    }
  | {
      type: "file_range_data";
      req_id: number;
      data_b64: string;
      error?: string;
    }
  | { type: "play" }
  | { type: "pause" }
  | { type: "seek"; delta_ns: number }
  | { type: "set_filters"; vision?: boolean; audio?: boolean }
  | { type: "audio_progress"; frames: number };

export type MediaServerMsg =
  | {
      type: "loaded";
      title: string;
      duration_ns: number;
      has_audio: boolean;
    }
  | {
      type: "state";
      state: string;
      buffering: boolean;
      position_ns: number;
    }
  | {
      type: "read_range";
      req_id: number;
      offset: number;
      length: number;
    }
  | { type: "eos" }
  | { type: "error"; message: string };

export interface ParsedMediaPacket {
  stream: number;
  format: number;
  ptsNs: bigint;
  generation: bigint;
  payload: Uint8Array<ArrayBuffer>;
}

/** Parse an 18-byte little-endian `/ws/media` binary packet without copying the payload. */
export function parseMediaPacket(buffer: ArrayBuffer): ParsedMediaPacket | null {
  if (buffer.byteLength < MEDIA_HEADER_LEN) return null;
  const view = new DataView(buffer);
  const stream = view.getUint8(0);
  const format = view.getUint8(1);
  const ptsNs = view.getBigUint64(2, true);
  const generation = view.getBigUint64(10, true);
  const payload = new Uint8Array(buffer, MEDIA_HEADER_LEN);
  return { stream, format, ptsNs, generation, payload };
}

/** Pack `[req_id: u64 LE][chunk bytes]` for responding to `read_range`. */
export function buildFileRangePacket(reqId: number, chunk: Uint8Array): ArrayBuffer {
  const out = new ArrayBuffer(8 + chunk.byteLength);
  new DataView(out).setBigUint64(0, BigInt(reqId), true);
  new Uint8Array(out, 8).set(chunk);
  return out;
}
