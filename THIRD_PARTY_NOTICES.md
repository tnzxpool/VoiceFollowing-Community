<!-- SPDX-FileCopyrightText: 2026 Voice Following Project contributors -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->
# Third-party notices

The Windows demonstration package redistributes the following third-party components:

| Component | Version | Purpose | License | Package location |
|---|---:|---|---|---|
| Vosk API runtime for Windows | 0.3.45 | Offline speech recognition runtime | Apache License 2.0 | `dist/*.dll` |
| Vosk small Italian model | 0.22 | Offline Italian speech model | Apache License 2.0 | `dist/model/vosk-model-small-it-0.22/` |

The Apache 2.0 license text is distributed as
`dist/THIRD_PARTY_LICENSES/Vosk-Apache-2.0.txt`. Downloads and SHA-256 gates are pinned in
`tools/prepare-vosk.ps1`. These components are a speech-recognition baseline and do not imply
validated singing-following performance.

Platform SDKs, compilers and CMake remain development/platform tools and are not redistributed.
