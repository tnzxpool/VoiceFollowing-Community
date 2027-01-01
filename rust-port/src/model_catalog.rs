//! Pinned CPU assets shared by the standalone CLI and VoiceFollowing.
use crate::{model_profiles,job::BaseModel};
use serde_json::{json,Value};
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub enum Asset {
    Https(&'static str),
    Recipe(&'static [u8]),
}

#[derive(Clone, Copy)]
pub struct Source {
    pub id: &'static str,
    pub page: &'static str,
    pub second_page: Option<&'static str>,
    pub terms: &'static str,
    pub bytes: u64,
    pub assets: &'static [Asset],
}

pub const SEPARATORS:[Source;37] = [
    Source {
        id: "cpu5",
        page: "https://huggingface.co/lumabeat/mvsep-mega53-guitar",
        second_page: Some("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1"),
        terms: "https://github.com/ZFTurbo/Music-Source-Separation-Training/issues/245",
        bytes: model_profiles::CPU_FIVE_BUNDLE_BYTES,
        assets: &[
            Asset::Https("https://huggingface.co/lumabeat/mvsep-mega53-guitar/resolve/ba42e7dec9f73631b3a89a3d0c365a5c21bd487c/mvsep_mega53_guitar.safetensors"),
            Asset::Recipe(include_bytes!("model_recipes/guitar.yaml")),
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_bass_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/bass.yaml")),
        ],
    },
    Source {
        id: "cpu6",
        page: "https://huggingface.co/HRSadeghi/demucs-onnx/tree/9128f6ee0f1b8e333b5b8d12613aefb3bebc249a",
        second_page: None,
        terms: "https://github.com/facebookresearch/demucs/issues/327",
        bytes: model_profiles::CPU_SIX_BUNDLE_BYTES,
        assets: &[
            Asset::Https("https://huggingface.co/HRSadeghi/demucs-onnx/resolve/9128f6ee0f1b8e333b5b8d12613aefb3bebc249a/htdemucs_6s.onnx"),
            Asset::Https("https://huggingface.co/HRSadeghi/demucs-onnx/resolve/9128f6ee0f1b8e333b5b8d12613aefb3bebc249a/htdemucs_6s.json"),
        ],
    },
    Source {
        id: "studio-strings", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77623581, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_bowed_strings_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/strings.yaml")),
        ],
    },
    Source {
        id: "studio-choir", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77621463, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_back-vocal_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/choir.yaml")),
        ],
    },
    Source {
        id: "studio-drums", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617933, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_drums_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/drums.yaml")),
        ],
    },
    Source {
        id: "studio-guitar", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77618636, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_guitar_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-guitar.yaml")),
        ],
    },
    Source {
        id: "studio-piano", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617930, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_piano_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-piano.yaml")),
        ],
    },
    Source {
        id: "studio-percussion", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77621460, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_percussion_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-percussion.yaml")),
        ],
    },
    Source {
        id: "studio-wind", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617160, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_wind_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-wind.yaml")),
        ],
    },
    Source {
        id: "studio-woodwind", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77620048, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_woodwind_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-woodwind.yaml")),
        ],
    },
    Source {
        id: "studio-brass", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617930, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_brass_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-brass.yaml")),
        ],
    },
    Source {
        id: "studio-violin", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77618636, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_violin_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-violin.yaml")),
        ],
    },
    Source {
        id: "studio-viola", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617930, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_viola_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-viola.yaml")),
        ],
    },
    Source {
        id: "studio-cello", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617930, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_cello_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-cello.yaml")),
        ],
    },
    Source {
        id: "studio-doublebass", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77622166, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_double-bass_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-double-bass.yaml")),
        ],
    },
    Source {
        id: "studio-flute", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617930, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_flute_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-flute.yaml")),
        ],
    },
    Source {
        id: "studio-oboe", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617160, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_oboe_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-oboe.yaml")),
        ],
    },
    Source {
        id: "studio-clarinet", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77620048, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_clarinet_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-clarinet.yaml")),
        ],
    },
    Source {
        id: "studio-bassoon", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77619342, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_bassoon_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-bassoon.yaml")),
        ],
    },
    Source {
        id: "studio-saxophone", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77620754, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_saxophone_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-saxophone.yaml")),
        ],
    },
    Source {
        id: "studio-trumpet", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77619342, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_trumpet_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-trumpet.yaml")),
        ],
    },
    Source {
        id: "studio-trombone", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77620048, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_trombone_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-trombone.yaml")),
        ],
    },
    Source {
        id: "studio-tuba", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617160, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_tuba_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-tuba.yaml")),
        ],
    },
    Source {
        id: "studio-frenchhorn", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77622166, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_french-horn_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-french-horn.yaml")),
        ],
    },
    Source {
        id: "studio-kick", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617160, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_kick_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-kick.yaml")),
        ],
    },
    Source {
        id: "studio-snare", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617930, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_snare_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-snare.yaml")),
        ],
    },
    Source {
        id: "studio-toms", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617160, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_toms_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-toms.yaml")),
        ],
    },
    Source {
        id: "studio-hh", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77615748, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_hh_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-hh.yaml")),
        ],
    },
    Source {
        id: "studio-congas", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77618636, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_congas_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-congas.yaml")),
        ],
    },
    Source {
        id: "studio-tambourine", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77621460, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_tambourine_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-tambourine.yaml")),
        ],
    },
    Source {
        id: "studio-timpani", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77619342, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_timpani_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-timpani.yaml")),
        ],
    },
    Source {
        id: "studio-electricguitar", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77624990, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_electric-guitar_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-electric-guitar.yaml")),
        ],
    },
    Source {
        id: "studio-acousticguitar", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77624990, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_acoustic-guitar_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-acoustic-guitar.yaml")),
        ],
    },
    Source {
        id: "studio-harmonica", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77620754, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_harmonica_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-harmonica.yaml")),
        ],
    },
    Source {
        id: "studio-organ", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617930, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_organ_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-organ.yaml")),
        ],
    },
    Source {
        id: "studio-accordion", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77620754, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_accordion_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-accordion.yaml")),
        ],
    },
    Source {
        id: "studio-synth", page: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/tree/0677941f9cdfd891a6bc3336229244e197035327/v1",
        second_page: None, terms: "https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/blob/0677941f9cdfd891a6bc3336229244e197035327/README.md",
        bytes: 77617930, assets: &[
            Asset::Https("https://huggingface.co/noblebarkrr/BS-Roformer-MVSep-Mega-53-stems/resolve/0677941f9cdfd891a6bc3336229244e197035327/v1/bs_mega_53stem_synth_mvsep.ckpt"),
            Asset::Recipe(include_bytes!("model_recipes/studio-synth.yaml")),
        ],
    },
];

pub fn catalog() -> Value {
    let profiles:Vec<_>=SEPARATORS.iter().map(|s|json!({
        "id":s.id,"sourceUrl":s.page,"secondSourceUrl":s.second_page,
        "authorTermsUrl":s.terms,"totalBytes":s.bytes
    })).collect();
    json!({"schema":1,"profiles":profiles,"filters":crate::studio::FILTERS})
}

/// Explicit permission for one named bundle. Hosts manage their own preferences.
pub fn install(root:&Path,id:&str,consent:bool)->Result<Value,String>{
    if !consent {return Err("Leggi model-catalog e conferma con --consent".into())}
    let source=SEPARATORS.iter().find(|s|s.id==id).ok_or("Profilo non previsto")?;
    let root=root.canonicalize().map_err(|e|e.to_string())?;
    let state=model_profiles::all_profiles(&root);
    let status=state["profiles"].as_array().and_then(|list|list.iter().find(|p|p["id"]==id)).ok_or("Profilo assente")?;
    if status["available"]==true{return Ok(state)}
    if status["engineReady"]!=true{return Err("Motore assente. Verifica gli eseguibili StemBatch.".into())}
    if status["memoryReady"]!=true{return Err("RAM insufficiente per usare il modello".into())}
    if id=="cpu5" {model_profiles::verify_scnet(&root)?;}
    let agent:ureq::Agent=ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600))).https_only(true)
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier).build()).build().into();
    let writer=|index:usize,expected:u64,out:&mut std::fs::File|{
        let result=match source.assets.get(index).ok_or("File non previsto")? {
            Asset::Recipe(bytes)=>io::copy(&mut &bytes[..],out),
            Asset::Https(url)=>{
                let mut response=agent.get(*url).call().map_err(|e|e.to_string())?;
                io::copy(&mut response.body_mut().as_reader().take(expected+1),out)
            }
        };
        result.map_err(|e|e.to_string())
    };
    match id {
        "cpu5"=>model_profiles::install_source_profile(&root,BaseModel::Cpu5,writer),
        "cpu6"=>model_profiles::install_source_profile(&root,BaseModel::Cpu6,writer),
        _=>model_profiles::install_studio(&root,id,writer)
    }
}

#[test]
fn no_fetch_without_specific_consent(){
    assert!(install(Path::new("."),"cpu6",false).is_err());
    assert!(install(Path::new("."),"custom",true).is_err());
    assert_eq!(catalog()["profiles"].as_array().unwrap().len(),2+model_profiles::STUDIO_IDS.len());
}
