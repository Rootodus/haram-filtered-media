// AudioWorkletProcessor for 44.1 kHz interleaved stereo f32 PCM playback.
// Runs on the Web Audio real-time rendering thread.

declare class AudioWorkletProcessor {
  readonly port: MessagePort;
  process(
    inputs: Float32Array[][],
    outputs: Float32Array[][],
    parameters: Record<string, Float32Array>,
  ): boolean;
}

declare function registerProcessor(
  name: string,
  processorCtor: new () => AudioWorkletProcessor,
): void;

type WorkletInboundMsg =
  | { type: "push"; samples: Float32Array }
  | { type: "clear" }
  | { type: "set_playing"; playing: boolean };

export default defineUnlistedScript(() => {
  class HfmPcmProcessor extends AudioWorkletProcessor {
    private readonly queue: Float32Array[] = [];
    private readOffset = 0;
    private playing = true;
    private framesSinceReport = 0;

    constructor() {
      super();
      this.port.onmessage = (event: MessageEvent<WorkletInboundMsg>) => {
        const msg = event.data;
        if (!msg) return;

        if (msg.type === "push") {
          this.queue.push(msg.samples);
        } else if (msg.type === "clear") {
          this.queue.length = 0;
          this.readOffset = 0;
          this.framesSinceReport = 0;
        } else if (msg.type === "set_playing") {
          this.playing = msg.playing;
        }
      };
    }

    override process(_inputs: Float32Array[][], outputs: Float32Array[][]): boolean {
      const output = outputs[0];
      if (!output || output.length === 0) return true;

      const left = output[0]!;
      const right = output[1] ?? left;
      const frameCount = left.length;

      left.fill(0);
      if (right !== left) right.fill(0);

      if (!this.playing) {
        return true;
      }

      let outFrame = 0;
      while (outFrame < frameCount && this.queue.length > 0) {
        const chunk = this.queue[0]!;
        const availableFrames = Math.floor((chunk.length - this.readOffset) / 2);
        const framesToCopy = Math.min(frameCount - outFrame, availableFrames);

        for (let i = 0; i < framesToCopy; i++) {
          const idx = this.readOffset + i * 2;
          left[outFrame + i] = chunk[idx] ?? 0;
          right[outFrame + i] = chunk[idx + 1] ?? 0;
        }

        outFrame += framesToCopy;
        this.readOffset += framesToCopy * 2;

        if (this.readOffset >= chunk.length) {
          this.queue.shift();
          this.readOffset = 0;
        }
      }

      if (outFrame > 0) {
        this.framesSinceReport += outFrame;
        // Report roughly every ~46 ms (2048 frames @ 44.1 kHz) to advance AudioClock
        if (this.framesSinceReport >= 2048) {
          this.port.postMessage({ type: "progress", frames: this.framesSinceReport });
          this.framesSinceReport = 0;
        }
      }

      return true;
    }
  }

  registerProcessor("hfm-pcm-processor", HfmPcmProcessor);
});
