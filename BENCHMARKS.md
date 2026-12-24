# ML & Pipeline Benchmarks

Latency and Real-Time Factor (RTF) measurements for `hfm-media` (`cargo bench -p hfm-media --bench ml_latency`).

## Current Production (`PPHumanSeg` + Spectrogram Vocal Isolation)

Default audio model is **`dttnet_vocals.onnx`** (`262,144` stereo samples / `5.94 s` window, `25%` overlap = `4.46 s` hop; lightest on the default `Cpu` runtime), with **`UVR-MDX-NET-Voc_FT.onnx`** (`0.150×` RTF on `OpenVINO GPU`) and **`Kim_Vocal_2.onnx`** also selectable in `hfm-player`.

| Mode | Configuration | Latency / Throughput | Cold Start | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **0-ML** | `PipelineController` (`960×540` roundtrip) | **1.03 – 1.10 ms / frame** *(0.60 ms floor)* | — | Plumbing floor (~910 – 1,666 FPS) |
| **Video-Only** | `PPHumanSeg` (`Cpu` fallback) | **18.99 ms / frame** | ~28 ms | ~52.6 FPS |
| **Video-Only** | `PPHumanSeg` (`OpenVINO GPU`) | **3.61 – 5.30 ms / frame** | **282 – 617 ms** | ~188 – 277 FPS (6×+ faster than 30 FPS) |
| **Audio-Only** | `dttnet_vocals` (`Cpu`, default) | **3.64 s / hop** *(all cores)* | **3.71 s** | **RTF = 0.816×** (`4.46 s` hop) — lightest real-time CPU option |
| **Audio-Only** | `UVR-MDX-NET-Voc_FT` (`OpenVINO GPU`) | **672.42 ms / hop** (`665 – 679 ms`) | **2.50 s** | **RTF = 0.150×** (`4.46 s` hop) — **6.7× faster** than real-time (85% iGPU idle) |
| **Audio-Only** | `UVR-MDX-NET-Voc_FT` (`Cpu`, thermal-capped) | **5.78 s / hop** (`5.71 – 5.85 s`) | **6.03 s** | **RTF = 1.295×** (`Level3`, half logical cores for low fan noise) |
| **Full-ML** | `PPHumanSeg (OpenVINO GPU)` + `Voc_FT (OpenVINO GPU)` | **21.08 ms / frame** *(at 100% synthetic audio duty cycle)* | ~3.1 s | **~47.4 FPS** worst-case; ~188 FPS in `1.0×` playback |
| **Full-ML** | `PPHumanSeg (OpenVINO GPU)` + `Voc_FT (Cpu)` | **7.64 ms / frame** | ~6.5 s | ~130.9 FPS, zero GPU contention |

### Audio Candidate Comparison (`cargo bench -p hfm-media --bench audio_models`, `4.46 s` hop)

| Model | OpenVINO GPU Hop | OpenVINO GPU RTF | OpenVINO GPU Cold Start | CPU Hop (All Cores, `Level3`) | CPU RTF (All Cores) |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`dttnet_vocals.onnx`** *(Default)* | **960 ms** | **0.218×** | 8.61 s | **3.64 s** | **0.816×** |
| **`UVR-MDX-NET-Voc_FT.onnx`** | **660 – 672 ms** | **0.148 – 0.150×** | **2.19 – 2.50 s** | 4.23 s | 0.948× |
| **`Kim_Vocal_2.onnx`** | **652 ms** | **0.154×** | 37.90 s | 4.20 s | 0.942× |

---

## Previous Baseline (`PPHumanSeg` + `HT-Demucs`, Retired)

| Mode | Configuration | Latency / Throughput | Cold Start | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **0-ML** | `PipelineController` (`960×540` roundtrip) | **0.60 ms / frame** | — | Plumbing floor (~1,666 FPS) |
| **Video-Only** | `PPHumanSeg` (`Cpu` fallback) | **18.99 ms / frame** | ~28 ms | ~52.6 FPS |
| **Video-Only** | `PPHumanSeg` (`OpenVINO GPU`) | **3.61 ms / frame** | **282 ms** *(2.32 s uncached)* | ~277 FPS (6× faster than 60 FPS) |
| **Audio-Only** | `HT-Demucs` (`Cpu`, 4 intra-threads) | **5.48 s / hop** (`4.87 s – 6.35 s`) | **14.20 s** | **RTF = 0.84× – 1.09×** (`5.85 s` hop) — stalls on outliers |
| **Audio-Only** | `HT-Demucs` (`OpenVINO GPU`) | *Fails at runtime* | — | OpenVINO `Add` shape-inference error in subgraph |
| **Full-ML** | `PPHumanSeg` (`Cpu`) + `HT-Demucs` (`Cpu`) | **39.48 ms / frame** | ~14.2 s | Drops below 30 FPS due to CPU contention |
| **Full-ML** | `PPHumanSeg` (`OpenVINO GPU`) + `HT-Demucs` (`Cpu`) | **5.99 ms / frame** | ~14.2 s | ~167 FPS video, but audio still bottlenecks |

---

## Running the Benchmark

On Linux, ONNX Runtime loads `libonnxruntime_providers_*.so` from the same directory as the executable (`target/release/build/hfm-media/<hash>/out/` for Criterion benches, or `target/release/examples/` for examples) and loads OpenVINO from `LD_LIBRARY_PATH`:

```bash
# Build bench binary and symlink ORT provider libraries next to the bench/example binaries
cargo bench -p hfm-media --bench ml_latency --no-run
mkdir -p target/release/examples
ln -sf "$(pwd)/target/release/libonnxruntime_providers_"*.so target/release/examples/
for dir in target/release/build/hfm-media/*/out; do
  ln -sf "$(pwd)/target/release/libonnxruntime_providers_"*.so "dir/"
done

LD_LIBRARY_PATH="$(pwd)/dist/hfm-player/lib" cargo bench -p hfm-media --bench ml_latency
```

Override execution providers (`cpu`, `directml`, `openvino`, `coreml`):

```bash
LD_LIBRARY_PATH="$(pwd)/dist/hfm-player/lib" \
  HFM_BENCH_VIDEO_EP=openvino \
  HFM_BENCH_AUDIO_EP=openvino \
  cargo bench -p hfm-media --bench ml_latency
```
