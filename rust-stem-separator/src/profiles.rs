//! Stable profile identifiers for hosts embedding this module.
//!
//! Keep proposed engines visible without reporting them as runnable. Model
//! acquisition and the user's rights to use weights remain separate concerns.

use serde_json::{json, Value};

pub static CPU_FIVE_ROLES: [&str; 5] = ["vocals", "drums", "bass", "guitar", "other"];
#[cfg(feature = "specialist-bs")]
pub static CPU_BS_SPECIALIST_ROLES: [&str; 2] = ["selected-stem", "other-after-selected-stem"];
pub static LEGACY_SIX_ROLES: [&str; 6] = ["vocals", "drums", "bass", "guitar", "piano", "other"];
pub static MEGA_53_ROLES: [&str; 53] = [
    "accordion", "acoustic-guitar", "back-vocal", "banjo", "bass", "bassoon",
    "bells", "bowed_strings", "brass", "cello", "clarinet", "congas",
    "digital-piano", "dobro", "double-bass", "drums", "electric-guitar",
    "flute", "french-horn", "glockenspiel", "guitar", "harmonica", "harp",
    "harpsichord", "hh", "keys", "kick", "lead-vocal", "mandolin", "marimba",
    "oboe", "organ", "percussion", "piano", "saxophone", "sitar", "snare",
    "strings", "synth", "tambourine", "timpani", "toms", "triangle",
    "trombone", "trumpet", "tuba", "ukulele", "viola", "violin", "vocal",
    "wind", "wind-chimes", "woodwind",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProfileSpec {
    pub id: &'static str,
    pub roles: &'static [&'static str],
    pub readiness: &'static str,
    pub device: &'static str,
    pub author_recommended_vram_gib: Option<u32>,
    pub automatic_weight_download: bool,
    pub note: &'static str,
}

pub static PROFILES: &[ProfileSpec] = &[
    ProfileSpec {
        id: "cpu-five",
        roles: &CPU_FIVE_ROLES,
        readiness: "planned-not-runnable",
        device: "cpu",
        author_recommended_vram_gib: None,
        automatic_weight_download: false,
        note: "SCNet plus guitar extraction is a listening candidate; Rust engine, full-song quality and 8 GiB app budget are unverified",
    },
    ProfileSpec {
        id: "gpu-mega53",
        roles: &MEGA_53_ROLES,
        readiness: "planned-not-runnable",
        device: "gpu",
        author_recommended_vram_gib: Some(16),
        automatic_weight_download: false,
        note: "Full 53-stem Mega53 was tried separately on Kaggle; local Rust runtime, speed and output quality are unverified; stems can overlap",
    },
    ProfileSpec {
        id: "legacy-six-diagnostic",
        roles: &LEGACY_SIX_ROLES,
        readiness: "diagnostic-only-quality-failed",
        device: "cpu",
        author_recommended_vram_gib: None,
        automatic_weight_download: false,
        note: "Existing Demucs ONNX CLI runs, but real listening failed; do not offer as a production profile",
    },
    #[cfg(feature = "specialist-bs")]
    ProfileSpec {
        id: "cpu-bs-specialist",
        roles: &CPU_BS_SPECIALIST_ROLES,
        readiness: "experimental-runnable",
        device: "cpu",
        author_recommended_vram_gib: None,
        automatic_weight_download: false,
        note: "Local BS-RoFormer checkpoint required; guitar passed short listening test, other checkpoints and whole-song quality remain unverified",
    },
];

pub fn find(id: &str) -> Option<&'static ProfileSpec> {
    PROFILES.iter().find(|profile| profile.id == id)
}

/// Machine-readable capability report. A host should not infer that a profile
/// is usable merely from its presence here.
pub fn capabilities_json() -> Value {
    json!({
        "schema": "stem-module-capabilities-v1",
        "profiles": PROFILES.iter().map(|profile| json!({
            "id": profile.id,
            "roles": profile.roles,
            "readiness": profile.readiness,
            "device": profile.device,
            "authorRecommendedVramGiB": profile.author_recommended_vram_gib,
            "automaticWeightDownload": profile.automatic_weight_download,
            "note": profile.note,
        })).collect::<Vec<_>>(),
    })
}
