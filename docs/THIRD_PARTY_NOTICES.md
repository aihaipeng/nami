# Third-Party Notices

Nami is licensed under the [MIT License](../LICENSE). Binary distributions of Nami include open-source software and models under their respective licenses, including the following notable components:

## Application Framework & UI

- **Tauri** (`tauri`, `@tauri-apps/api`, `tauri-plugin-global-shortcut`, `tauri-plugin-updater`) — Apache-2.0 OR MIT — https://tauri.app
- **tao** — Apache-2.0 — https://github.com/tauri-apps/tao
- **React & React DOM** — MIT — https://react.dev
- **Lucide React** (`lucide-react`) — ISC — https://lucide.dev

## Rust Core & Networking Dependencies

- **SQLite / rusqlite** (`rusqlite`, `libsqlite3-sys`) — MIT / Public Domain — https://www.sqlite.org
- **Tokio** — MIT — https://tokio.rs
- **Reqwest / Hyper / Rustls** — Apache-2.0 / MIT — https://github.com/seanmonstar/reqwest
- **ring** — Apache-2.0 AND ISC — https://github.com/briansmith/ring
- **aws-lc-rs / aws-lc-sys** *(Windows build-time)* — `aws-lc-rs`: ISC AND (Apache-2.0 OR ISC); `aws-lc-sys`: ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0) — https://github.com/aws/aws-lc-rs
- **webpki-roots / webpki-root-certs** — CDLA-Permissive-2.0 — https://github.com/rustls/webpki-roots
- **brotli** — BSD-3-Clause AND MIT — https://github.com/dropbox/rust-brotli
- **Serde & Serde JSON** — Apache-2.0 OR MIT — https://serde.rs
- **Regex** — Apache-2.0 OR MIT — https://github.com/rust-lang/regex
- **encoding_rs** — (Apache-2.0 OR MIT) AND BSD-3-Clause — https://github.com/hsivonen/encoding_rs
- **Chrono / UUID / SHA-2 / HTML-Escape** — Apache-2.0 / MIT

### Mozilla Public License 2.0 (MPL-2.0) Components

The following crates are licensed under the **Mozilla Public License 2.0 (MPL-2.0)** and are used unmodified from crates.io (`option-ext` in macOS and Windows runtimes; `cssparser`, `cssparser-macros`, `dtoa-short`, and `selectors` as compile-time/proc-macro dependencies). Source code for these crates is publicly available from their upstream repositories (and via crates.io / `Cargo.lock` in this repository) in accordance with MPL-2.0 §3.2(a):

- **option-ext** *(runtime)* — MPL-2.0 — https://github.com/soc/option-ext
- **cssparser** & **cssparser-macros** *(build/proc-macro)* — MPL-2.0 — https://github.com/servo/rust-cssparser
- **dtoa-short** *(build/proc-macro)* — MPL-2.0 — https://github.com/upsuper/dtoa-short
- **selectors** *(build/proc-macro)* — MPL-2.0 — https://github.com/servo/stylo

## Platform & Offline OCR Components

- **objc2** (`objc2`, `objc2-foundation`, `block2`) — MIT; (`objc2-app-kit`, `objc2-core-foundation`, `objc2-image-io`, `objc2-vision`, `objc2-web-kit`) — Zlib OR Apache-2.0 OR MIT — https://github.com/madsmtm/objc2
- **windows-rs** (`windows`, `windows-core`) — Apache-2.0 OR MIT — https://github.com/microsoft/windows-rs
- **webview2-com-sys** *(Windows)* — MIT — https://github.com/wravery/webview2-rs
- **rxing** *(Windows QR/barcode decoding)* — Apache-2.0 — https://github.com/rxing-core/rxing
- **ort** *(ONNX Runtime Rust bindings)* — Apache-2.0 OR MIT — https://github.com/pykeio/ort
- **ONNX Runtime** — MIT — Copyright (c) Microsoft Corporation — https://github.com/microsoft/onnxruntime
- **Microsoft DirectML** (`DirectML.dll`) *(Windows)* — Microsoft Software License Terms for DirectML (redistributed unmodified binary) — https://github.com/microsoft/DirectML
- **ocrblaze** — Apache-2.0 — https://github.com/sundarshahi/ocrblaze
- **RapidOCR / PaddleOCR PP-OCRv5 Models** (`ch_PP-OCRv5_mobile_det`, `ch_PP-OCRv5_rec_server_infer`, `ppocrv5_dict.txt`) — Apache-2.0 — https://github.com/RapidAI/RapidOCR & https://github.com/PaddlePaddle/PaddleOCR

---

### Upstream `ocrblaze` Notice (Apache-2.0 §4(d))

Nami's Windows builds include `ocrblaze` (Apache License, Version 2.0). The following attribution notices are reproduced from `ocrblaze`'s upstream `NOTICE` file for the components compiled into Nami:

- **PaddleOCR and the PP-OCRv5 models (Apache License 2.0)** — Copyright (c) PaddlePaddle Authors (https://github.com/PaddlePaddle/PaddleOCR).
- **RapidOCR (Apache License 2.0)** — Copyright (c) RapidAI (https://github.com/RapidAI/RapidOCR). `ocrblaze` reproduces RapidOCR 3.10's pre-processing, DBPostProcess, `sorted_boxes`, crop, and CTC decoding.
- **OpenCV (Apache License 2.0) and Carotene HAL (BSD 3-Clause, Copyright (c) 2015-2016 NVIDIA Corporation)** — https://github.com/opencv/opencv. `ocrblaze` reproduces OpenCV 4.10's image resize, perspective transform, contour/polygon operations, and Carotene's 1-channel linear resize.
- **NumPy (BSD 3-Clause)** — Copyright (c) 2005-2025, NumPy Developers (https://numpy.org).
- **Clipper 6.4.2 (Boost Software License 1.0)** — Copyright (c) 2010-2017 Angus Johnson (https://www.angusj.com). Ported in `ocrblaze`'s `cvgeom/clipper.rs`.
- **Shapely 2.2 / GEOS 3.14 (Shapely: BSD 3-Clause)** — `ocrblaze` matches area/length calculation order without including GEOS source code.
- **ONNX Runtime (MIT)** — Copyright (c) Microsoft Corporation (https://github.com/microsoft/onnxruntime).

---

### Apache License 2.0 Notice

Where components above are licensed under the Apache License, Version 2.0, you may obtain a copy of the License at:

> http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software distributed under the Apache License 2.0 is distributed on an "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
