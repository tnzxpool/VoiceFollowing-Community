# Building VoiceFollowing

The portable desktop UI is in `prototypes/vf-portable`. Its local server is Rust. The source layout retains the internal names of the crates. Use a recent stable Rust compiler and Cargo with the included lockfiles. Native code needs a C compiler and CMake. Node.js and Python 3.11+ run the checks. Run commands at the repository root.

## Server and CLI

```sh
cargo build --locked --release --manifest-path experiments/vf-rust-server/Cargo.toml --bin vf-server-rs --features portable-separation,pcm-experimental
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
cargo test --locked --manifest-path experiments/vf-rust-server/Cargo.toml --bin vf-server-rs --features portable-separation,pcm-experimental
cmake --build build --config Release --target vf_core_tests
```

Some integration checks need local audio tools or a Windows fixture. The legacy --experimental sandbox has path restrictions independent of the portable mode. Signing, local caches and bundled runtime versions may change binary hashes.

## RC3 r9 package verification

The native matrix in .github/workflows/rc3-r9.yml pins Linux r8 and Mac test 1 as base packages. live-port/rc3-r9.sh verifies their hashes, builds the server and lyrics helper, updates the shared UI and recompiles the Mac launcher. Verify after extraction with live-port/check-r9.py on a fresh runner. Mac installation checks download audio tools. The launcher uses a new Application Support directory. Keep the old library until archive import is confirmed.

Windows x64 uses the published r8 ZIP (SHA-256 a4b06037ee7ade9753959dc9bd3b28cc59091d143eee526e5fc123779804673a). Build vf-server-rs and vf-lyrics-base in release mode with portable-separation,pcm-experimental. Replace Programma/vf-server-rs.exe, Programma/StemBatch/.tools/vf-lyrics-base.exe and the same five UI files as Linux without the Unix platform prefix. Update the manual, portable.json and the two readme files. All other entries retain the original bytes, including historical license notices. Never package the runtime or data of a working installation.
