# Demucs ONNX Rust source

This directory contains the Rust library/CLI source copied from
[HRSadeghi/demucs-onnx](https://github.com/HRSadeghi/demucs-onnx), commit
`757ab9face37c20edd2e08ac82410da82320763b`. The original `LICENSE`
(MIT, copyright 2026 Hamidreza Sadeghi) is retained. The copied files are
`rust/Cargo.toml`, `rust/README.md`, `rust/src/**`, and repository `LICENSE`;
this tree contains no model weights, user audio, ONNX Runtime binary, or
FFmpeg binary. The local copies were checked byte for byte against that
checkout on 2026-12-08.

This source is used as a path dependency so the public separator folder can
be built without a private sibling checkout. Upstream code is distinct from
the MIT license of the surrounding application. ONNX model weights and runtime
binaries require their own provenance and distribution review.
