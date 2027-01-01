//! Discover deliberately configured CPU profiles without loading their models.

use crate::{job::BaseModel, local_mp3_direct::hash_file, separator, storage};
use serde_json::{json, Value};
use std::{fs, io::{self, Read}, path::{Path, PathBuf}, sync::Mutex, time::{SystemTime, UNIX_EPOCH}};

const PROFILE_SETUP: &str = ".tools/rust-separator/local-profiles.json";
const MIN_CPU_HEADROOM: u64 = 2_500 * 1024 * 1024;
static MODEL_INSTALL: Mutex<()> = Mutex::new(());
const SCNET: (&str, u64, &str) = (".tools/rust-separator/scnet.int8.onnx", 12_900_277,
    "98228931494151762a1c4ab1ec7899a894b1f81fd4a509921a9d2f9bacc50845");
const GUITAR: (&str, u64, &str) = (".tools/rust-separator/cpu5/guitar.safetensors", 77_455_608,
    "24fbd2bd29f134f94cb2396e5f43d6b8dcbcef621ae75783275b1c9c281c6fec");
const GUITAR_PROFILE: (&str, u64, &str) = (".tools/rust-separator/cpu5/guitar.yaml", 938,
    "18186a81869b482fdc6b0ad51b3a55e618ae148005384e0ae0af24d1e6ba300d");
const BASS: (&str, u64, &str) = (".tools/rust-separator/cpu5/bass.ckpt", 77_616_219,
    "b17600dd1c2027a72ab34180ff6191d3bdeb786db9fbb13c58337c33fc10163c");
const BASS_PROFILE: (&str, u64, &str) = (".tools/rust-separator/cpu5/bass.yaml", 944,
    "0d74e598a681fb5aa662d42c3612169cebf1058c6c51cefc540fa31a63f68c8c");
pub(crate) const DEMUCS: (&str, u64, &str) = (".tools/rust-separator/htdemucs_6s.onnx", 110_396_023,
    "8bf891f10eb208f6fd945f427c8e348ddddef38069d47b8afb7d4aabc24bc15f");
pub(crate) const DEMUCS_PROFILE: (&str, u64, &str) = (".tools/rust-separator/htdemucs_6s.json", 333,
    "c770b3a2c1583b555f6da293c753547bab5e52d3995432ea50ec72bab510bcb0");
#[cfg(windows)]
const STEMS_ENGINE: (&str, u64, &str) = (".tools/stems-rs.exe", 27_074_048,
    "2ae89dca6664f2d2992784075fb9e709e29465b3951a22ea6db85bc82a93263b");

pub(crate) struct CpuFiveAssets {
    pub specialist: PathBuf,
    pub guitar: PathBuf,
    pub guitar_profile: PathBuf,
    pub bass: PathBuf,
    pub bass_profile: PathBuf,
}

pub(crate) fn tool(root: &Path, name: &str) -> Result<PathBuf, String> {
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.into() };
    contained_file(root, &format!(".tools/{exe}"), None)
}

fn contained_file(root: &Path, relative: &str, size: Option<u64>) -> Result<PathBuf, String> {
    let path = storage::within(root, &root.join(relative))?;
    let metadata = fs::symlink_metadata(&path).map_err(|_| format!("Componente assente: {relative}"))?;
    if !metadata.is_file() || metadata.len() == 0 || size.is_some_and(|size| metadata.len() != size) {
        return Err(format!("Componente non valido: {relative}"));
    }
    Ok(path)
}

pub(crate) fn verify_asset(root: &Path, asset: (&str, u64, &str), verify_hash: bool) -> Result<PathBuf, String> {
    let path = contained_file(root, asset.0, Some(asset.1))?;
    if verify_hash && hash_file(&path)? != asset.2 {
        return Err(format!("SHA-256 del modello non valido: {}", asset.0));
    }
    Ok(path)
}

fn local_use_confirmed(root: &Path, model: BaseModel) -> Result<(), String> {
    confirmed_id(root,model.id())
}
fn confirmed_id(root:&Path, id:&str) -> Result<(),String> {
    let path = contained_file(root, PROFILE_SETUP, None)
        .map_err(|_| "Serve una configurazione locale esplicita per questo profilo".to_string())?;
    if fs::metadata(&path).map_err(|e| e.to_string())?.len() > 4096 {
        return Err("Configurazione profili oltre 4 KiB".into());
    }
    let profile: Value = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|_| "Configurazione profili non valida")?;
    if profile["schema"] != 1 || profile["profiles"][id]["localUseConfirmed"] != true {
        return Err("Uso locale del profilo non confermato".into());
    }
    Ok(())
}

fn cpu_five_assets(root: &Path, verify_hashes: bool) -> Result<CpuFiveAssets, String> {
    tool(root, "scnet-audio")?;
    // The SCNet worker verifies its pinned hash before inference.
    verify_asset(root, SCNET, false)?;
    Ok(CpuFiveAssets {
        specialist: tool(root, "stem-specialist")?,
        guitar: verify_asset(root, GUITAR, verify_hashes)?,
        guitar_profile: verify_asset(root, GUITAR_PROFILE, verify_hashes)?,
        bass: verify_asset(root, BASS, verify_hashes)?,
        bass_profile: verify_asset(root, BASS_PROFILE, verify_hashes)?,
    })
}

pub(crate) fn cpu_six_engine(root: &Path, verify_hashes: bool) -> Result<PathBuf, String> {
    #[cfg(windows)]
    { verify_asset(root, STEMS_ENGINE, verify_hashes) }
    #[cfg(not(windows))]
    { let _ = verify_hashes; tool(root, "stems-rs") }
}

fn cpu_six_assets(root: &Path) -> Result<(), String> {
    cpu_six_engine(root, false)?;
    verify_asset(root, DEMUCS, false)?;
    verify_asset(root, DEMUCS_PROFILE, false)?;
    Ok(())
}

pub const CPU_SIX_BUNDLE_BYTES: u64 = DEMUCS.1 + DEMUCS_PROFILE.1;
pub const CPU_FIVE_BUNDLE_BYTES: u64 = GUITAR.1 + GUITAR_PROFILE.1 + BASS.1 + BASS_PROFILE.1;

/// Import the two local assets in ONNX, JSON order.
pub fn install_cpu_six<R: Read>(root: &Path, input: &mut R) -> Result<Value, String> {
    install_stream(root, BaseModel::Cpu6, input)
}

/// Import the four local assets in guitar weights, guitar recipe, bass weights,
/// bass recipe order. SCNet is installed separately using the base setup.
pub fn install_cpu_five<R: Read>(root: &Path, input: &mut R) -> Result<Value, String> {
    install_stream(root, BaseModel::Cpu5, input)
}

fn install_stream<R: Read>(root: &Path, model: BaseModel, input: &mut R) -> Result<Value, String> {
    install_source_profile(root, model, |_, size, file| {
        io::copy(&mut (&mut *input).take(size), file).map_err(|error| error.to_string())
    })
}

fn check_engine(root: &Path, model: BaseModel) -> Result<(), String> {
    tool(root, "ffmpeg")?;
    tool(root, "ffprobe")?;
    match model {
        BaseModel::Cpu5 => { tool(root, "scnet-audio")?; tool(root, "stem-specialist")?; }
        BaseModel::Cpu6 | BaseModel::HtDemucs6s => { cpu_six_engine(root, false)?; }
        BaseModel::ScnetInt8 => { tool(root, "scnet-audio")?; }
    }
    Ok(())
}

pub const STUDIO_IDS: [&str;35] = ["studio-strings","studio-choir","studio-drums",
    "studio-guitar",
    "studio-piano",
    "studio-percussion",
    "studio-wind",
    "studio-woodwind",
    "studio-brass",
    "studio-violin",
    "studio-viola",
    "studio-cello",
    "studio-doublebass",
    "studio-flute",
    "studio-oboe",
    "studio-clarinet",
    "studio-bassoon",
    "studio-saxophone",
    "studio-trumpet",
    "studio-trombone",
    "studio-tuba",
    "studio-frenchhorn",
    "studio-kick",
    "studio-snare",
    "studio-toms",
    "studio-hh",
    "studio-congas",
    "studio-tambourine",
    "studio-timpani",
    "studio-electricguitar",
    "studio-acousticguitar",
    "studio-harmonica",
    "studio-organ",
    "studio-accordion",
    "studio-synth"];
type Entry = (&'static str,u64,&'static str);
fn studio_entries(id:&str) -> Result<&'static [Entry],String> {
    Ok(match id {
        "studio-strings" => &[
            (".tools/rust-separator/strings.ckpt", 77622628, "598a644d78dd6a385140b2134733eef42d9525805a84d55f224c80a1ca39ff61"),
            (".tools/rust-separator/strings.yaml", 953, "39a78ff42d4d4da22bd36e27a7745347b4aa02f2025cb86a93cc720fb6b93f97"),
        ],
        "studio-choir" => &[
            (".tools/rust-separator/choir.ckpt", 77620513, "9e60a9057340574977b0f858084113d952ba4731a7bbe054bf49d1d5338ca9d9"),
            (".tools/rust-separator/choir.yaml", 950, "ffbcf0775f3fda723bebfdb250115cb7583ae2875270c72c1892da6089287130"),
        ],
        "studio-drums" => &[
            (".tools/rust-separator/drums.ckpt", 77616988, "abfa64203417f0874aa3936320b1666364ef1badd917f5613a3017d0ea73c7a2"),
            (".tools/rust-separator/drums.yaml", 945, "e6dc72fae4eda2d679475e9b96fbea9cac348438fa23c79569163980e06e7d5a"),
        ],
        "studio-guitar" => &[
            (".tools/rust-separator/studio-guitar.ckpt", 77617693, "9e4524d60cc7eb01eae4048ecda6e3fbf9a9a404e12838f4ed58b8dfb733762d"),
            (".tools/rust-separator/studio-guitar.yaml", 943, "a41f100d49adca805563a38098349a7994e452eab9f9f1638e26ef6fb70c52b6"),
        ],
        "studio-piano" => &[
            (".tools/rust-separator/studio-piano.ckpt", 77616988, "8e58ad544386136028ec1f5764bb95a235235492144112d94782ff1333905fe9"),
            (".tools/rust-separator/studio-piano.yaml", 942, "4a78e6e81ddc5835093da0e20d9ddcb293f762b8c5d2464c2b495663508ea1d3"),
        ],
        "studio-percussion" => &[
            (".tools/rust-separator/studio-percussion.ckpt", 77620513, "82187665185d51e6050b4d6afaf45e7acafd85d1eefffd86c47ac0aa601e089f"),
            (".tools/rust-separator/studio-percussion.yaml", 947, "141985a672826b2fe59fb8f3d2be4832a17dcc687a22611108ce72960bc50e1e"),
        ],
        "studio-wind" => &[
            (".tools/rust-separator/studio-wind.ckpt", 77616219, "c2ae2f8b7aa777dba3596fa8a8c0aec42b1bf3c493ebdc9aaf2daeffcab9d025"),
            (".tools/rust-separator/studio-wind.yaml", 941, "bf31eb3347788f2fe8212c1764e8a0b166c3adf745b595363b1eec346f3b4a6e"),
        ],
        "studio-woodwind" => &[
            (".tools/rust-separator/studio-woodwind.ckpt", 77619103, "9a1335d2cd21cd4fdd6964e7ab96c9e9776b2643644f763e2f59bb6c53d39060"),
            (".tools/rust-separator/studio-woodwind.yaml", 945, "6631d166565ec8a7982b309e2f313e76e3f83715b48ef4a2fe44c072f97c9593"),
        ],
        "studio-brass" => &[
            (".tools/rust-separator/studio-brass.ckpt", 77616988, "e7d7bf86a031f3253019ff9dc424485d8085946fc428ab66522c568ee17b8027"),
            (".tools/rust-separator/studio-brass.yaml", 942, "2af9f12ce9f6df97b1b75e573ccfc26d257955ef2dc9f871252e8f4d4fc9cb6d"),
        ],
        "studio-violin" => &[
            (".tools/rust-separator/studio-violin.ckpt", 77617693, "43dd11a1816ba7c58d74f4de1a48ffc05b98fc499dfb24cf8e71c5ba729f2ada"),
            (".tools/rust-separator/studio-violin.yaml", 943, "15b60fbedd4a5e5acb17685b530b7b9630badc8edb2830d85d5becaec90d2afe"),
        ],
        "studio-viola" => &[
            (".tools/rust-separator/studio-viola.ckpt", 77616988, "41d47d879a45fe94bba0db01476cce5e93395b06c756b98463b1eda95a468354"),
            (".tools/rust-separator/studio-viola.yaml", 942, "6041508aa4d6a53ef41d93e9ab879bb993adcfe2d46d4e9d9827d00e38954403"),
        ],
        "studio-cello" => &[
            (".tools/rust-separator/studio-cello.ckpt", 77616988, "bb6600ebc4dfe1d896d221073d114f51902a0b385afa23503034b9e8befba62c"),
            (".tools/rust-separator/studio-cello.yaml", 942, "353098afce68a8633adb0c8ad99da3ad9948c1901aba510d16f97024b1fd863e"),
        ],
        "studio-doublebass" => &[
            (".tools/rust-separator/studio-double-bass.ckpt", 77621218, "731d7bcaae4ce02f5a19116c1b5c1004bfe7208d14cc6b93aaab2753c0302cfb"),
            (".tools/rust-separator/studio-double-bass.yaml", 948, "503f155b30f75544904a25cb2eaedae8a81cd9f94b677657125209997050f3dc"),
        ],
        "studio-flute" => &[
            (".tools/rust-separator/studio-flute.ckpt", 77616988, "65dfa1e2c093165812cbdf8945715e7f71566bc3a8196ecad3edce1d29bb2e45"),
            (".tools/rust-separator/studio-flute.yaml", 942, "4c8c51bb7953b467da15c11f99bd4135a6787e26f06787356cc4598a66d61183"),
        ],
        "studio-oboe" => &[
            (".tools/rust-separator/studio-oboe.ckpt", 77616219, "7de88790f82b86af910f943f5a31f30237c48997011e6123c5922449f2a22285"),
            (".tools/rust-separator/studio-oboe.yaml", 941, "49b3d5bbadcdea99aa2502f9f59d14fb0274a82b7cdac49167f722e4c093b443"),
        ],
        "studio-clarinet" => &[
            (".tools/rust-separator/studio-clarinet.ckpt", 77619103, "3c4ac033c03727943a491e05dc9c9aebbd92afc3d8e83b3484881e9ed3f3dde7"),
            (".tools/rust-separator/studio-clarinet.yaml", 945, "4427e6f1bd1a0fbcc2992152b583ee2b62835f000e3083320f672581d84ab345"),
        ],
        "studio-bassoon" => &[
            (".tools/rust-separator/studio-bassoon.ckpt", 77618398, "2d7329356a80027377e11d6d20c1c37a6b1c8a97e6fc502379142ba88773caae"),
            (".tools/rust-separator/studio-bassoon.yaml", 944, "7a3df6c89298e10b98bebbf86ea7d194ca8dd337ab67fe181f900fd50caf93dc"),
        ],
        "studio-saxophone" => &[
            (".tools/rust-separator/studio-saxophone.ckpt", 77619808, "7027da3852828194f224f5f822582a38015b0afc452fe3e407229084c10de6a9"),
            (".tools/rust-separator/studio-saxophone.yaml", 946, "278131edb8b0a9f6facb6a0e169bc4e4364eebf3b376dd9e9da1a7bfc688e509"),
        ],
        "studio-trumpet" => &[
            (".tools/rust-separator/studio-trumpet.ckpt", 77618398, "47530e8c6ee14eb3f4469efc629b0a3942cfff062f3a7eb788cb15355fd7b724"),
            (".tools/rust-separator/studio-trumpet.yaml", 944, "932c23089a943643c60e95e38b5fb761390b89c9b6f38f50a1893c057a73991e"),
        ],
        "studio-trombone" => &[
            (".tools/rust-separator/studio-trombone.ckpt", 77619103, "f50d2e13e3e02cd74c3a5e084975d64a2a1f2090757c64495944a00823947f0d"),
            (".tools/rust-separator/studio-trombone.yaml", 945, "7e94d88d6e4b53f8981f274b2f4a6c73788a8c57ec5ed1a315313a017af11ebe"),
        ],
        "studio-tuba" => &[
            (".tools/rust-separator/studio-tuba.ckpt", 77616219, "0bb341f247101ba9e723a57089e0bdade930eab9fa09c349d1d36c3272bce34f"),
            (".tools/rust-separator/studio-tuba.yaml", 941, "895b47892f5e82e72ae841416e3d9067f74c6cb425516a51964151f954248e06"),
        ],
        "studio-frenchhorn" => &[
            (".tools/rust-separator/studio-french-horn.ckpt", 77621218, "484b9e68a962891daffb1d671f847509a7e6c7f72de42c445c774881dfe2c420"),
            (".tools/rust-separator/studio-french-horn.yaml", 948, "57e5b7a4ab83005f67279b276076696599e4c398403ece3c35efc356e59d368b"),
        ],
        "studio-kick" => &[
            (".tools/rust-separator/studio-kick.ckpt", 77616219, "ad914b83f9ef13bedf9608771f4f1a86174e27a84f7f235dc2d1dd91bab85fbc"),
            (".tools/rust-separator/studio-kick.yaml", 941, "142667555ced1f6eb9231393886814864ecdbd885299ddb696b1b16e79f15241"),
        ],
        "studio-snare" => &[
            (".tools/rust-separator/studio-snare.ckpt", 77616988, "c4cde14867f1311836d4aa07649e39df4df43c4ba98780783fe96cd4fe8293bf"),
            (".tools/rust-separator/studio-snare.yaml", 942, "e5522dadc6c4eeeedfb6ba725d95097c58e1506d53113083ff36e50a0ec44d4f"),
        ],
        "studio-toms" => &[
            (".tools/rust-separator/studio-toms.ckpt", 77616219, "ceb45bbc16419363bb842484dadcc786a9ca290c4553c9eced0e98dc8f0f2458"),
            (".tools/rust-separator/studio-toms.yaml", 941, "2928bb9abcf6d6523fc5a482b78bb1dfcb9833d2ece0514318838ad8b4fc2b98"),
        ],
        "studio-hh" => &[
            (".tools/rust-separator/studio-hh.ckpt", 77614809, "94901a05d358f16b2de4064eec45f0947bb28bf239040a3fe79e2ae7fadd2984"),
            (".tools/rust-separator/studio-hh.yaml", 939, "9e5d9a8a8d64d4a80a631147a10cd716c8048f49060e17a5d3d300e636825143"),
        ],
        "studio-congas" => &[
            (".tools/rust-separator/studio-congas.ckpt", 77617693, "78885092a3fdf0f63f349ba34e8fa4ff1ef84959a7e94f544b437e2404af5287"),
            (".tools/rust-separator/studio-congas.yaml", 943, "3b30a17c2c1c3dd7f20cf2f5a6c1501bcbf3fd596758fa242825f345cc2fc350"),
        ],
        "studio-tambourine" => &[
            (".tools/rust-separator/studio-tambourine.ckpt", 77620513, "8e22d5e185ab3db1262f1fc6b98eff22d9f97fc6f6e7f381cacf4624e6b69ad2"),
            (".tools/rust-separator/studio-tambourine.yaml", 947, "dcdf5a0cbf39a52169bd8dc4e1dec76c2c92b4309068b7fb85369f6026407e44"),
        ],
        "studio-timpani" => &[
            (".tools/rust-separator/studio-timpani.ckpt", 77618398, "a2f4813c366246f3af010340d9f1c7854bcb48e3187e51065dfaff34ca515b54"),
            (".tools/rust-separator/studio-timpani.yaml", 944, "dfc1c2ed3cb858b081db17eacaa8c0d85af00baad6e739a002c0a94a34ae972d"),
        ],
        "studio-electricguitar" => &[
            (".tools/rust-separator/studio-electric-guitar.ckpt", 77624038, "cd506bfce9474f91a31001967f2c4935ce4e67f643da3df20d04058da927c553"),
            (".tools/rust-separator/studio-electric-guitar.yaml", 952, "4e7b754f4917f1bf8380ec8facb4e5a66b66354d73588d94ca8f901096b64ff6"),
        ],
        "studio-acousticguitar" => &[
            (".tools/rust-separator/studio-acoustic-guitar.ckpt", 77624038, "fa386b2e7b1ea4f12b9b5c557444c0dc78648ef4ee299de2759d86457e182b3e"),
            (".tools/rust-separator/studio-acoustic-guitar.yaml", 952, "1328e67496be5dbe38fc9cf71592d273d7d52b442b782054bfa35fa4abe29da1"),
        ],
        "studio-harmonica" => &[
            (".tools/rust-separator/studio-harmonica.ckpt", 77619808, "90f9e794573c6492695efb18c5bd8967f28f7a1832aa9d237a2ebe53ffd7347c"),
            (".tools/rust-separator/studio-harmonica.yaml", 946, "662455ba5031345236b5dd90a454ced93a78990564aa9403032f5796a050b168"),
        ],
        "studio-organ" => &[
            (".tools/rust-separator/studio-organ.ckpt", 77616988, "14c1c2a26fbd5061be85a31a170b6989ba296871895905ea6a1a048d200895ba"),
            (".tools/rust-separator/studio-organ.yaml", 942, "81c40c8fd14dced490edd1f0b0324b7cc7b2b4938bcec9bdd08b268e44edc1c0"),
        ],
        "studio-accordion" => &[
            (".tools/rust-separator/studio-accordion.ckpt", 77619808, "aafcbe186aaec0489d28e388d9d1d3c12660c5640a8494bdaf3cbfee60c08c78"),
            (".tools/rust-separator/studio-accordion.yaml", 946, "75c4c5734f5517adb0cff6ad6e21b902c3e7a6659abf640ef9a3cf90f905ecb6"),
        ],
        "studio-synth" => &[
            (".tools/rust-separator/studio-synth.ckpt", 77616988, "04749df7e2fab770a0d26bf9aa4850c1a6cd89547fc8bfe9c9d223602c0afb82"),
            (".tools/rust-separator/studio-synth.yaml", 942, "fd19df875eb09d7c452d62d862fb77e54eb3c811f3585333a0f19906f1959be3"),
        ],
        _ => return Err("Specialista non valido".into())
    })
}

pub fn studio_status(root:&Path,id:&str) -> Value {
    studio_entry(root,id,studio_engine(root),require_specialist_headroom())
}

fn studio_engine(root:&Path)->Result<PathBuf,String>{
    tool(root,"stem-specialist").and_then(|_|tool(root,"ffmpeg"))
}

/// All entries in a single UI response share one RAM sample. Starting a job
/// still rechecks the current headroom and the requested audio duration.
pub fn studio_profiles(root:&Path)->Vec<Value>{
    let engine=studio_engine(root);
    let memory=require_specialist_headroom();
    STUDIO_IDS.iter().map(|id|studio_entry(root,id,engine.clone(),memory.clone())).collect()
}

fn studio_entry(root:&Path,id:&str,engine:Result<PathBuf,String>,memory:Result<(),String>)->Value{
    let installed = studio_entries(id).and_then(|entries| {
        for &e in entries { verify_asset(root,e,false)?; }
        confirmed_id(root,id)
    });
    let ready = installed.is_ok() && memory.is_ok() && engine.is_ok();
    json!({"id":id,"studioOnly":true,"available":ready,"installed":installed.is_ok(),
           "memoryReady":memory.is_ok(),"engineReady":engine.is_ok(),"minimumFreeRamMiB":2500,
           "reason":engine.err().or_else(||memory.err()).or_else(||installed.err())})
}
pub(crate) fn studio_files(root:&Path,id:&str)->Result<(PathBuf,PathBuf),String>{
    let entries=studio_entries(id)?;
    confirmed_id(root,id)?;
    require_specialist_headroom()?;
    Ok((verify_asset(root,entries[0],true)?,verify_asset(root,entries[1],true)?))
}
pub fn all_profiles(root:&Path)->Value{
    let mut result=model_readiness(root);
    result["profiles"].as_array_mut().unwrap().extend(studio_profiles(root));
    result
}
pub fn install_source_profile(
    root: &Path, model: BaseModel,
    write_asset: impl FnMut(usize, u64, &mut fs::File) -> Result<u64, String>,
) -> Result<Value, String> {
    let entries: &[(_, _, _)] = match model {
        BaseModel::Cpu5 => &[GUITAR, GUITAR_PROFILE, BASS, BASS_PROFILE],
        BaseModel::Cpu6 => &[DEMUCS, DEMUCS_PROFILE],
        _ => return Err("Profilo opzionale non riconosciuto".into()),
    };
    install_entries(root,model.id(),Some(model),entries,write_asset)
}
pub fn install_studio(root:&Path,id:&str,write:impl FnMut(usize,u64,&mut fs::File)->Result<u64,String>)->Result<Value,String>{
    install_entries(root,id,None,studio_entries(id)?,write)
}
fn install_entries(root:&Path,id:&str,base:Option<BaseModel>,entries:&[Entry],
    mut write_asset:impl FnMut(usize,u64,&mut fs::File)->Result<u64,String>)->Result<Value,String>{
    let _install = MODEL_INSTALL.lock().map_err(|error| error.to_string())?;
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    if let Some(model)=base {check_engine(&root,model)?;} else {
        tool(&root,"stem-specialist")?;
        require_specialist_headroom()?;
    }
    if base == Some(BaseModel::Cpu6) { cpu_six_engine(&root, true)?; }
    let directory = root.join(".tools/rust-separator");
    if directory.canonicalize().map_err(|error| error.to_string())? != directory {
        return Err("Cartella dei modelli non valida.".into());
    }
    let config = root.join(PROFILE_SETUP);
    let mut setup = match fs::symlink_metadata(&config) {
        Ok(meta) if meta.is_file() && meta.len() <= 4096 => {
            serde_json::from_slice::<Value>(&fs::read(&config).map_err(|error| error.to_string())?)
                .map_err(|_| "Configurazione profili non valida")?
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => json!({"schema":1,"profiles":{}}),
        _ => return Err("Configurazione profili non valida".into()),
    };
    if setup["schema"] != 1 || !setup["profiles"].is_object() {
        return Err("Configurazione profili non valida".into());
    }
    let profile = &mut setup["profiles"][id];
    if profile.is_null() { *profile = json!({}); }
    if !profile.is_object() { return Err("Configurazione profili non valida".into()); }
    profile["localUseConfirmed"] = json!(true);
    let contents = serde_json::to_vec_pretty(&setup).map_err(|error| error.to_string())?;
    if contents.len() > 4096 { return Err("Configurazione profili oltre 4 KiB".into()); }
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|error| error.to_string())?.as_nanos();
    let staging = directory.join(format!(".profile-import-{}-{nonce}", std::process::id()));
    fs::create_dir(&staging).map_err(|error| error.to_string())?;
    let result = (|| {
        for (index, asset) in entries.iter().enumerate() {
            let staged = staging.join(index.to_string());
            let mut file = fs::OpenOptions::new().create_new(true).write(true).open(&staged)
                .map_err(|error| error.to_string())?;
            let bytes = write_asset(index, asset.1, &mut file)?;
            file.sync_all().map_err(|error| error.to_string())?;
            drop(file);
            if bytes != asset.1 || hash_file(&staged)? != asset.2 {
                return Err("I file non corrispondono al modello supportato.".into());
            }
            let target = root.join(asset.0);
            match fs::symlink_metadata(&target) {
                Ok(_) => { verify_asset(&root, *asset, true)
                    .map_err(|_| "Nella cartella dei modelli esiste già un file diverso.")?; }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        if base == Some(BaseModel::Cpu5) {
            let assets = directory.join("cpu5");
            if !assets.exists() { fs::create_dir(&assets).map_err(|error| error.to_string())?; }
            if assets.canonicalize().map_err(|error| error.to_string())? != assets || !assets.is_dir() {
                return Err("Cartella dei modelli non valida.".into());
            }
        }
        for (index, asset) in entries.iter().enumerate() {
            let target = root.join(asset.0);
            if !target.is_file() {
                fs::rename(staging.join(index.to_string()), target).map_err(|error| error.to_string())?;
            }
        }
        storage::atomic_write(&root, &config, &contents)?;
        Ok(if base.is_some(){model_readiness(&root)}else{all_profiles(&root)})
    })();
    for index in 0..entries.len() {
        let _ = fs::remove_file(staging.join(index.to_string()));
    }
    let _ = fs::remove_dir(staging);
    result
}

fn check_installation(root: &Path, model: BaseModel) -> Result<(), String> {
    check_engine(root, model)?;
    match model {
        BaseModel::ScnetInt8 => {
            tool(root, "scnet-audio")?;
            verify_asset(root, SCNET, false)?;
        }
        BaseModel::Cpu5 => { cpu_five_assets(root, false)?; }
        BaseModel::Cpu6 | BaseModel::HtDemucs6s => cpu_six_assets(root)?,
    }
    Ok(())
}

pub(crate) fn require_optional_profile(root: &Path, model: BaseModel) -> Result<(), String> {
    local_use_confirmed(root, model)?;
    check_installation(root, model)?;
    separator::require_cpu_headroom(MIN_CPU_HEADROOM)
}

pub(crate) fn load_cpu_five(root: &Path) -> Result<CpuFiveAssets, String> {
    require_optional_profile(root, BaseModel::Cpu5)?;
    cpu_five_assets(root, true)
}

pub(crate) fn require_specialist_headroom() -> Result<(), String> {
    separator::require_cpu_headroom(MIN_CPU_HEADROOM)
}

/// Read-only status used by the host. Exact digests are validated on job start.
pub fn model_readiness(root: &Path) -> Value {
    let memory_ready = separator::require_cpu_headroom(MIN_CPU_HEADROOM).is_ok();
    let profiles = [BaseModel::Cpu5, BaseModel::Cpu6].map(|model| {
        let assets = check_installation(root, model);
        let installed = assets.is_ok();
        let readiness = assets.and_then(|_| local_use_confirmed(root, model))
            .and_then(|_| separator::require_cpu_headroom(MIN_CPU_HEADROOM));
        json!({"id":model.id(), "available":readiness.is_ok(), "installed":installed,
            "engineReady":check_engine(root, model).is_ok(), "memoryReady":memory_ready,
            "roles":model.roles(), "reason":readiness.err(),
            "experimental":true, "minimumFreeRamMiB":MIN_CPU_HEADROOM / (1024 * 1024)})
    });
    json!({"schema":1,"profiles":profiles})
}

pub(crate) fn verify_scnet(root: &Path) -> Result<(),String> {
    verify_asset(root, SCNET, true).map(|_| ()).map_err(|_|"Installa prima SCNet nella cartella dei modelli".to_string())
}

#[test]
fn studio_assets_match_catalog_and_recipe() {
    use sha2_010::{Digest,Sha256};
    use crate::model_catalog::{SEPARATORS,Asset};
    for id in STUDIO_IDS {
        let entries=studio_entries(id).unwrap();
        let profile=SEPARATORS.iter().find(|p|p.id==id).unwrap();
        assert_eq!(entries[0].1+entries[1].1,profile.bytes);
        let Asset::Recipe(raw)=profile.assets[1] else {panic!("missing recipe")};
        assert_eq!(format!("{:x}",Sha256::digest(raw)),entries[1].2);
        assert!(crate::studio::FILTERS.iter().any(|&(_,target,key)|key==id && id.strip_prefix("studio-")==Some(target)));
    }
}
