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
  | { type: "toggle_model"; model: ModelKind; enabled: boolean };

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
