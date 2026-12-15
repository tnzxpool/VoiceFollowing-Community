# Candle RoFormer source

Fork of AlexeyShirshov/candle-roformer, upstream commit 4f1ace6, MIT license.
Original LICENSE and README are retained. The local adapter adds separate
transformer/mask expansion factors, generated rotary frequencies and in-memory
F16-to-F32 checkpoint loading for the tested BS-RoFormer guitar checkpoint.
Optional native and unrelated backends are feature-gated. No model weights or
private audio are included. The module-level CLI uses rusty_mp3 0.8.0
(Apache-2.0) for direct MP3 output.
