# Third-Party Licenses and Attributions

This distribution bundles third-party machine learning models, inference runtimes, and tools. Each component remains subject to its respective upstream license.

---

## 1. Machine Learning Models (`models/`)

### 1.1 BART-Base-Detox (`bart-base-detox`)
- **Upstream Source:** [s-nlp/bart-base-detox](https://huggingface.co/s-nlp/bart-base-detox) (derived from `facebook/bart-base`)
- **License:** **BigScience OpenRAIL-M / OpenRAIL++ License**
- **Notice:** Redistribution and use of this model (and its ONNX export) are governed by the **OpenRAIL++** license. Downstream users are subject to the use-based restrictions set forth in the OpenRAIL++ terms (including prohibitions against unlawful, harmful, defamatory, or deceptive use) and must include these restrictions in any further redistribution.

### 1.2 PPHumanSeg (`pphumanseg_v2_lite.onnx`)
- **Upstream Source:** [opencv/human_segmentation_pphumanseg](https://huggingface.co/opencv/human_segmentation_pphumanseg) (converted from PaddlePaddle / PaddleHub)
- **License:** **Apache License 2.0**
- **Citation:** Liu et al., *PPHumanSeg: Connectivity-Aware Portrait Segmentation with a Large-Scale Teleconferencing Video Dataset*, WACV 2021.

### 1.3 Hybrid Transformer Demucs (`htdemucs.onnx`)
- **Upstream Source:** [StemSplitio/htdemucs-ft-vocals-onnx](https://huggingface.co/StemSplitio/htdemucs-ft-vocals-onnx) (exported from [facebookresearch/demucs](https://github.com/facebookresearch/demucs))
- **Copyright:** Copyright (c) Meta Platforms, Inc. and affiliates; StemSplit
- **License:** **MIT License**
- **Citation:** Rouard, S., Massa, F., & Défossez, A. (2023). *Hybrid Transformers for Music Source Separation*. ICASSP 2023 ([arXiv:2211.08553](https://arxiv.org/abs/2211.08553)).

---

## 2. Bundled Runtimes & Tools (`lib/` & root)

### 2.1 ONNX Runtime (`v1.24.2`)
- **Upstream Source:** [microsoft/onnxruntime](https://github.com/microsoft/onnxruntime)
- **Copyright:** Copyright (c) Microsoft Corporation
- **License:** **MIT License**

### 2.2 Intel OpenVINO Runtime (`2025.4.1`)
- **Upstream Source:** [openvinotoolkit/openvino](https://github.com/openvinotoolkit/openvino)
- **Copyright:** Copyright (c) Intel Corporation
- **License:** **Apache License 2.0**

### 2.3 yt-dlp (`2026.03.17`)
- **Upstream Source:** [yt-dlp/yt-dlp](https://github.com/yt-dlp/yt-dlp)
- **License:** **The Unlicense** (Public Domain)

### 2.4 QuickJS-NG (`v0.12.1`)
- **Upstream Source:** [quickjs-ng/quickjs](https://github.com/quickjs-ng/quickjs)
- **Copyright:** Copyright (c) 2017-2021 Fabrice Bellard & Charlie Gordon; QuickJS-NG contributors
- **License:** **MIT License**

---

## 3. Core Rust Dependencies
Statically linked Rust crates in this binary include `oxideav`, `ort`, `wgpu`, `eframe`/`egui`, `cpal`, `tokio`, `axum`, `tokenizers`, and `regex`, licensed under permissive open-source licenses (`MIT`, `Apache-2.0`, `ISC`, or `Zlib`).

---

## Appendix: Standard License Texts

### MIT License
Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

### Apache License 2.0
Licensed under the Apache License, Version 2.0 (the "License"); you may not use this file except in compliance with the License. You may obtain a copy of the License at <https://www.apache.org/licenses/LICENSE-2.0>. Unless required by applicable law or agreed to in writing, software distributed under the License is distributed on an "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the License for the specific language governing permissions and limitations under the License.
