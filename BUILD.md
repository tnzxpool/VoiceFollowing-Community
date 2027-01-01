# Building VoiceFollowing

The portable desktop UI is in `prototypes/vf-portable`. Its local server is Rust. The source layout retains the internal names of the crates. Use a recent stable Rust compiler and Cargo with the included lockfiles. Native code needs a C compiler and CMake. Node.js and Python 3.11+ run the checks. Run commands at the repository root.

## Server and CLI

```sh
cargo build --locked --release --manifest-path experiments/vf-rust-server/Cargo.toml --bin vf-server-rs --bin vf-lyrics-base --features portable-separation,pcm-experimental
cargo build --locked --release --manifest-path rust-port/Cargo.toml --bin stembatch-rs
cargo build --locked --release --manifest-path experiments/vf-pcm-rs/Cargo.toml --bin vf-pcm-helper
```

With the default Cargo layout each target is under its crate's target/release directory. In a separate extracted desktop folder replace Programma/vf-server-rs and Programma/StemBatch/.tools/stembatch-rs with the corresponding builds, adding .exe on Windows. The separate PCM helper is used on Windows. Work on a clean folder and keep your music in another location.

Copy the UI files listed in `live-port/stage_studio.sh` to Programma/ui. Include credits.css and vf-mic-worklet.js. For Unix, prefix app.js as shown in that script to choose the platform. Keep the two JSON data files and the portable marker described in the same script. The standalone server uses `--portable --enable-archive-import --enable-original-import --port 0` from Programma. Use VF_DESKTOP_SESSION=1 on Unix. The browser must allow microphone access to the local page. Use the launcher for normal operation.

## Windows x64

Use Visual Studio Build Tools with the Windows SDK, .NET 10 SDK and the WebView2 Runtime. Set the VFWebViewDir environment variable to a folder containing the WebView2 Core and WinForms managed assemblies. The Windows package supplies both in Programma. To build the launcher, run `experiments/vf-rust-launcher-portable/Build-Launcher.ps1 -Version 1.0.29` in PowerShell. That version number belongs to the Windows bootstrapper. Copy the front executable beside Programma and the published application inside it. The launcher is a separate MIT-licensed program.

```sh
cmake -S . -B build
cmake --build build --config Release --target vf_desktop
```

Place the native voice process in Programma/VoiceEngine with the Vosk runtime, models and notices. See tools/prepare-vosk.ps1 and tools/stage_voice.py. Use the shipped portable.json for the VoiceEngine directory and languages.

## macOS and Linux

See live-port/build_studio_mac.sh, live-port/build_studio_linux.sh and live-port/stage_studio.sh for the platform builds and staging layout. The build scripts use a temporary working directory in RUNNER_TEMP and download pinned third-party components. Use the native architecture when compiling. The release includes additional optional engines. The scripts do not sign with an Apple developer identity or notarize a build.

The voice worker can be built with `cc -O2 -Icore/include core/src/vf_core.c desktop/vf_voice_stream.c -ldl -o vf-voice-stream`. The stage_voice.py helper downloads the two pinned Vosk models from an earlier public package and a platform-specific runtime. The models are independent of the application license. End users do not need to fetch them separately.

## Independent audio tools

The MIT-licensed rust-stem-separator folder includes the native separator and lyrics alignment tools. Use its Cargo.toml with the legacy-demucs, specialist-bs or lyrics-whisper feature for the stems-rs, stem-specialist or stem-lyrics binary respectively. Model weights are not part of this source tree. See the vendor directories, the package notices and the model terms before redistributing assets. The Whisper CLI build is described in live-port/stage_whisper.sh. See experiments/vf-rust-server/src/CREMA.md for chord recognition. FFmpeg and ffprobe are external tools. Windows ships their corresponding archive and build notices in Programma/licenze. The other platforms use separately installed or downloaded binaries.

## Checks

```sh
node --test prototypes/vf-portable/test_registration_reminder.cjs prototypes/vf-portable/test_live_microphone.cjs
python3 prototypes/vf-portable/test_i18n.py
cargo test --locked --manifest-path experiments/vf-rust-server/Cargo.toml --bin vf-server-rs --bin vf-lyrics-base --features portable-separation,pcm-experimental
cmake --build build --config Release --target vf_core_tests
```

Some integration checks need local audio tools or a Windows fixture. The legacy --experimental sandbox has path restrictions independent of the portable mode. Signing, local caches and bundled runtime versions may change binary hashes.

## RC4 desktop packages

Use the tagged tree and a common CARGO_TARGET_DIR for both Cargo builds. Start with unmodified RC3 r9 downloads. These supply the pinned, unchanged launch and separation components, demo and licenses. Never package a working library.

The GitHub workflow in .github/workflows/rc4.yml runs live-port/rc4.sh natively on Linux x86_64, Intel macOS and Apple Silicon. It verifies each base, rebuilds the Rust server, lyrics helper, StemBatch worker and Mac launcher, and adds the updated UI and portable version descriptor. The build-tempo.sh script builds a standalone Rubber Band 4.0.0 utility and libsndfile 1.2.2 from source. The Mac app is ad hoc signed, uses a new Application Support directory and is not notarized. The extracted package test checks startup, empty library, all 35 engine profiles, tempo support and a short time-map conversion.

For Windows x64, extract the upstream Rubber Band 4.0.0 GPL command-line Windows ZIP (SHA-256 f2d47fc64dbb42f6cc62edf7933ac4fa89d8f0ef8b9cf97b6afc263a7fe05644) into a tools directory. Use Python 3.11 or later. Substitute your own paths for the original Windows r9 archive, release bin folder, Rubber Band folder and new output locations.

```sh
python -B live-port/package-rc4-windows.py --base VoiceFollowing-1.1.0-RC3-Windows-x64-r9.zip --exe-dir target/release --tempo-dir rubberband-4.0.0-gpl-executable-windows --output VoiceFollowing-1.1.0-RC4-Windows-x64.zip
python -B live-port/check-rc4-windows.py --zip VoiceFollowing-1.1.0-RC4-Windows-x64.zip --qa fresh-test-dir --exe-dir target/release
```

[Rubber Band sources and utilities](https://breakfastquay.com/rubberband/) · [libsndfile source](https://github.com/libsndfile/libsndfile/releases/tag/1.2.2) · [Component notices](live-port/tempo-NOTICE.txt)

### Optional local instrument detector

The standard desktop package supports manual specialist selection. To enable the experimental Complete workflow, use a separate Python environment with numpy, scipy, soundfile and mediapipe (audio tasks). Set VF_SCAN_PYTHON to the absolute path of that Python executable and VF_SCAN_YAMNET to the absolute path of the YAMNet TFLite classifier before starting the server. The helper is installed in Programma/StemBatch/.tools. It checks the classifier against the SHA-256 in experiments/vf-rust-server/vf-complete-scan.py. No classifier, Python environment or specialist weights are included. Automatic suggestions are estimates. Check the preview before adding a track.
