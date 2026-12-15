//! Source-only audio separation module. Runtime capabilities are reported by
//! `profiles`; a listed candidate is not necessarily implemented or qualified.

pub mod lyrics_align;
pub mod profiles;

/// Roles emitted by the existing six-source diagnostic engine.
pub const STEMS: [&str; 6] = ["vocals", "drums", "bass", "guitar", "piano", "other"];
