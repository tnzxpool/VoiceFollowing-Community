# demucs-onnx (Rust)

Demucs v4 stem separation as a Rust library and command line tool. ONNX Runtime
(through [`ort`](https://ort.pyke.io)) is the only heavyweight dependency; the
FFT, the spectrogram, the overlap-add and the resampler are all here.

## Build

```bash
cd rust
cargo build --release
```

`ort` downloads a matching ONNX Runtime during the build, so a plain
`cargo build` gives you a working CPU binary. To link against a runtime you
already have, set `ORT_LIB_LOCATION=/path/to/onnxruntime` and drop the
`download-binaries` feature.

**GPU builds** are cargo features, because `ort` only compiles the provider
bindings you ask for:

```bash
cargo build --release --features cuda        # NVIDIA
cargo build --release --features tensorrt    # NVIDIA, ahead-of-time engines
cargo build --release --features directml    # Windows, any vendor
cargo build --release --features coreml      # macOS / iOS
cargo build --release --features rocm        # AMD
```

Each one still needs the matching native runtime at run time. A provider that
is not compiled in reports itself as unavailable and the tool falls back to CPU
with a warning rather than refusing to start.

`Cargo.lock` is committed on purpose: `ort` is pre-1.0 and its `Value` API still
moves between release candidates, so the pin is deliberate.

## Get the model

The graph is exported once with the Python tooling in this repository:

```bash
cd ../python
pip install -r requirements-export.txt
python tools/export_onnx.py --name htdemucs --out ../models
```

That produces `models/htdemucs.onnx` and `models/htdemucs.json`. The tool finds
them via `-m`, `$DEMUCS_ONNX_MODEL`, or `models/htdemucs.onnx` relative to the
working directory.

## Run

```bash
# four stems, best available device
demucs-onnx separate song.wav -o separated

# explicit GPU, four chunks per inference call
demucs-onnx separate song.wav -d cuda -b 4

# vocals plus everything else, 16-bit output
demucs-onnx separate song.wav --two-stems vocals --format int16

# how fast is this machine?
demucs-onnx bench -d cuda -b 8 --seconds 60

demucs-onnx devices
demucs-onnx separate --help
```

Input is WAV (PCM 8/16/24/32 or IEEE float, any sample rate, any channel
count — it is resampled and remixed as needed). For compressed formats, decode
first: `ffmpeg -i song.mp3 -ar 44100 -ac 2 song.wav`.

## Use it as a library

```toml
[dependencies]
demucs-onnx = { path = "../demucs-onnx/rust" }
```

```rust
use std::path::Path;
use demucs_onnx::{Device, Separator, SeparatorOptions};

let mut options = SeparatorOptions::default();
options.session.device = Device::Cuda;
options.batch = 4;

let mut separator = Separator::new(Path::new("models/htdemucs.onnx"), options)?;
let audio = demucs_onnx::audio::load(
    Path::new("song.wav"),
    separator.config().samplerate,
    separator.config().channels,
)?;

separator.separate(
    &audio.samples,
    audio.frames,
    |offset, count, block| {
        // block is [sources][channels][count], planar.
        // Spans arrive in order and never overlap.
        Ok(())
    },
    |done, total| eprintln!("{done}/{total}"),
)?;
```

`separate_to_vec()` is there when you would rather have the whole result at
once, laid out as `[sources][channels][samples]`.

## How it works

`torch.stft` and `torch.istft` have no ONNX equivalent — there is no ISTFT
operator at all — so the model is cut at the complex boundary:

| stage | where |
|---|---|
| STFT, CaC packing | `stft.rs` (radix-2 real FFT in `fft.rs`) |
| conv encoder → cross-domain transformer → conv decoder | ONNX Runtime |
| ISTFT, overlap-add, cross-fade | `stft.rs`, `overlap.rs` |

The graph takes `mix [B, 2, 343980]` and `mag [B, 4, 2048, 336]` and returns
`spec [B, 4, 4, 2048, 336]` and `wav [B, 4, 2, 343980]`; the host computes
`stem[s] = wav[s] + ISTFT(spec[s])`.

Three things differ from how upstream demucs runs the same model. None of
them made it faster -- measured on an RTX 4080, PyTorch on CUDA is about
20 % ahead and the two are level on the CPU -- but they are what lets it
run without PyTorch at all:

- **Batching.** Consecutive chunks go into one inference call. Upstream feeds
  chunks one at a time, which leaves a GPU idle between kernels.
- **Pipelining.** `rayon::join` runs the network on the calling thread while
  the next batch's spectrogram is stolen by a worker.
- **Streaming.** Once a sample can no longer be touched by a later chunk it is
  written out and dropped, so peak memory is flat in track length.

Nothing here changes the arithmetic: the chunk offsets, the triangular
cross-fade and the global normalisation are demucs' own, so the output matches
`apply_model(split=True, shifts=0)` to within float32 rounding.

## Tuning

| flag | effect |
|---|---|
| `-b/--batch` | chunks per inference call. The biggest single knob on a GPU; the default of 4 is conservative, try 8 or 16 if the VRAM is there. Leave it at 1 on CPU. |
| `--overlap` | 0.25 matches upstream. 0.1 cuts inference calls by about a fifth and is inaudible on most material; 0.0 is audibly worse at the seams. |
| `-t/--threads` | ONNX Runtime intra-op threads. The spectrogram uses rayon's global pool, which you can size with `RAYON_NUM_THREADS`. |
| `--fp16` | half precision for TensorRT. Pair it with an fp16 graph on CUDA or DirectML. |
| `--cache-dir` | TensorRT engine cache; the first run pays the build, later runs start immediately. |
| `--no-pipeline` | serialise the spectrogram and the network. Useful when profiling. |

## Tests

```bash
cargo test
```

`tests/dsp.rs` checks the FFT against a direct DFT, the spectrogram round trip
(>100 dB in the interior — the transform deliberately drops the Nyquist bin and
two frames at each edge, exactly as `HTDemucs._spec` does), that a batched
forward equals separate single calls, that cross-faded chunks sum back to
unity, and that the resampler keeps length and amplitude. None of it needs a
model, so it is the first thing to run when something looks wrong.

## Layout

```
src/
  fft.rs         radix-2 real FFT, numpy conventions
  stft.rs        STFT/ISTFT with demucs' padding, batched and parallel
  overlap.rs     sliding weighted overlap-add and the cross-fade window
  config.rs      geometry from the graph, stem names from the sidecar
  session.rs     ONNX Runtime session and provider selection
  separator.rs   chunking, batching, pipelining, streaming
  audio.rs       WAV decoding, remixing, incremental writing
  resample.rs    windowed-sinc rate conversion
  error.rs       one error type for the crate
  bin/demucs-onnx.rs   command line
```
