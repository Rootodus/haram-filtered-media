# ML & Pipeline Benchmarks

Baseline latency and Real-Time Factor (RTF) measurements for `hfm-media` (`cargo bench -p hfm-media --bench ml_latency`).

## Baseline (`PPHumanSeg` + `HT-Demucs`)

| Mode | Configuration | Latency / Throughput | Cold Start | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **0-ML** | `PipelineController` (`960×540` roundtrip) | **0.60 ms / frame** | — | Plumbing floor (~1,666 FPS) |
| **Video-Only** | `PPHumanSeg` (`Cpu` fallback) | **18.99 ms / frame** | ~28 ms | ~52.6 FPS |
| **Video-Only** | `PPHumanSeg` (`OpenVINO GPU`) | **3.61 ms / frame** | **282 ms** *(2.32 s uncached)* | ~277 FPS (6× faster than 60 FPS) |
| **Audio-Only** | `HT-Demucs` (`Cpu`, 4 intra-threads) | **5.48 s / hop** (`4.87 s – 6.35 s`) | **14.20 s** | **RTF = 0.84× – 1.09×** (`5.85 s` hop) — stalls on outliers |
| **Audio-Only** | `HT-Demucs` (`OpenVINO GPU`) | *Fails at runtime* | — | OpenVINO `Add` shape-inference error in subgraph |
| **Full-ML** | `PPHumanSeg` (`Cpu`) + `HT-Demucs` (`Cpu`) | **39.48 ms / frame** | ~14.2 s | Drops below 30 FPS due to CPU contention |
| **Full-ML** | `PPHumanSeg` (`OpenVINO GPU`) + `HT-Demucs` (`Cpu`) | **5.99 ms / frame** | ~14.2 s | ~167 FPS video, but audio still bottlenecks |

## Running the Benchmark

On Linux, ONNX Runtime loads `libonnxruntime_providers_*.so` from the same directory as the executable (`target/release/build/hfm-media/<hash>/out/` for Criterion benches, or `target/release/examples/` for examples) and loads OpenVINO from `LD_LIBRARY_PATH`:

```bash
# Symlink ORT provider libraries next to the bench/example binaries
mkdir -p target/release/examples
ln -sf "\((pwd)/target/release/libonnxruntime_providers_"*.so target/release/examples/ for dir in target/release/build/hfm-media/*/out; do ln -sf "\)(pwd)/target/release/libonnxruntime_providers_"*.so "\$dir/"
done

LD_LIBRARY_PATH="\$(pwd)/dist/hfm-player/lib" cargo bench -p hfm-media --bench ml_latency
```

Override execution providers (`cpu`, `directml`, `openvino`, `coreml`):

```bash
LD_LIBRARY_PATH="\$(pwd)/dist/hfm-player/lib" \
  HFM_BENCH_VIDEO_EP=openvino \
  HFM_BENCH_AUDIO_EP=openvino \
  cargo bench -p hfm-media --bench ml_latency
```
