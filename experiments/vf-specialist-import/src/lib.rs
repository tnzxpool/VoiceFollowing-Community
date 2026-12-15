use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fs::{self, File, OpenOptions}, io::{self, Read, Write}, path::{Component, Path, PathBuf}};

pub mod synthetic_transaction;

fn invalid(msg: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, msg) }
fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }
fn text<'a>(v: &'a Value, key: &str) -> io::Result<&'a str> {
    v.get(key).and_then(Value::as_str).ok_or_else(|| invalid("receipt field missing"))
}
fn valid_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn valid_role(s: &str) -> bool {
    !s.is_empty() && s.len() <= 76 && !s.starts_with('-') && !s.ends_with('-') &&
        s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn reject_reparse_components(path: &Path) -> io::Result<()> {
    if !path.is_absolute() { return Err(invalid("absolute path required")); }
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) => { current.push(component.as_os_str()); continue; }
            Component::RootDir | Component::Normal(_) => current.push(component.as_os_str()),
            _ => return Err(invalid("invalid path component")),
        }
        let metadata = fs::symlink_metadata(&current)?;
        if metadata.file_type().is_symlink() { return Err(invalid("symlink component")); }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 { return Err(invalid("reparse component")); }
        }
    }
    Ok(())
}

/// Hashes saved by the host for the explicit job before launching the worker.
/// These correlate a receipt with its job; they are not a digital signature.
pub struct ExpectedJob<'a> {
    pub stem_id: &'a str,
    pub input_sha256: &'a str,
    pub model_sha256: &'a str,
    pub profile_sha256: &'a str,
}

/// Stages explicitly accepted tracks as immutable files in a new operation folder.
/// The manifest is written last; a folder without it is not a completed import.
pub fn stage_accepted(receipt: &Path, job_root: &Path, staging_root: &Path,
                      operation_id: &str, accepted: &[String], expected_job: &ExpectedJob<'_>) -> io::Result<Value> {
    if !valid_hex(operation_id, 32) || accepted.is_empty() || accepted.len() > 64 {
        return Err(invalid("invalid operation or selection"));
    }
    reject_reparse_components(job_root)?;
    reject_reparse_components(receipt)?;
    reject_reparse_components(staging_root)?;
    let src_root = job_root.canonicalize()?;
    let receipt_path = receipt.canonicalize()?;
    if !receipt_path.starts_with(&src_root) || fs::metadata(&receipt_path)?.len() > 128 * 1024 {
        return Err(invalid("receipt outside job or too large"));
    }
    let v: Value = serde_json::from_slice(&fs::read(receipt_path)?).map_err(|_| invalid("invalid receipt"))?;
    if text(&v, "schema")? != "stem-specialist-receipt-v1" || text(&v, "status")? != "succeeded" || text(&v, "format")? != "mp3" {
        return Err(invalid("unsupported receipt"));
    }
    if !valid_role(expected_job.stem_id) || expected_job.stem_id.len() > 64 ||
       ![expected_job.input_sha256, expected_job.model_sha256, expected_job.profile_sha256].iter().all(|s| valid_hex(s, 64)) ||
       text(&v, "stemId")? != expected_job.stem_id || text(&v, "inputSha256")? != expected_job.input_sha256 ||
       text(&v, "modelSha256")? != expected_job.model_sha256 || text(&v, "profileSha256")? != expected_job.profile_sha256 {
        return Err(invalid("receipt does not match expected job"));
    }
    let outputs = v.get("outputs").and_then(Value::as_array).ok_or_else(|| invalid("missing outputs"))?;
    if outputs.is_empty() || outputs.len() > 64 { return Err(invalid("invalid output count")); }
    let requested: HashSet<_> = accepted.iter().map(String::as_str).collect();
    if requested.len() != accepted.len() || !requested.iter().all(|s| valid_role(s)) { return Err(invalid("invalid roles")); }
    let mut plans = Vec::new();
    let mut roles = HashSet::new();
    for output in outputs {
        let role = text(output, "stemId")?;
        if !valid_role(role) || !roles.insert(role) { return Err(invalid("duplicate or invalid role")); }
        if !requested.contains(role) { continue; }
        let digest = text(output, "sha256")?;
        if !valid_hex(digest, 64) { return Err(invalid("invalid digest")); }
        let original = Path::new(text(output, "path")?);
        reject_reparse_components(original)?;
        let source = original.canonicalize()?;
        if !source.starts_with(&src_root) || !source.is_file() || source.extension().and_then(|s| s.to_str()).map(|x| x.eq_ignore_ascii_case("mp3")) != Some(true) {
            return Err(invalid("output outside job or not mp3"));
        }
        let role_hash = hex(&Sha256::digest(role.as_bytes()));
        let id = format!("sp_{}_{}", &role_hash[..12], &digest[..12]);
        plans.push((role.to_owned(), digest.to_owned(), source, id));
    }
    if plans.len() != requested.len() { return Err(invalid("selected output missing")); }
    let stage_root = staging_root.canonicalize()?;
    let op = stage_root.join(operation_id);
    fs::create_dir(&op)?; // refuses existing operation; never overwrites
    let mut tracks = Vec::new();
    for (role, expected, source, id) in plans {
        let filename = format!("{id}.mp3");
        let mut input = File::open(source)?;
        let mut output = OpenOptions::new().write(true).create_new(true).open(op.join(&filename))?;
        let mut hash = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 { break; }
            hash.update(&buf[..n]); output.write_all(&buf[..n])?;
        }
        output.sync_all()?;
        let actual = hex(&hash.finalize());
        if actual != expected { return Err(invalid("output hash mismatch")); }
        tracks.push(json!({"id":id,"label":role,"file":filename,"sha256":actual}));
    }
    let manifest = json!({"schema":"vf-specialist-stage-v1","operationId":operation_id,
        "inputSha256":expected_job.input_sha256,"modelSha256":expected_job.model_sha256,
        "profileSha256":expected_job.profile_sha256,"stemId":expected_job.stem_id,"tracks":tracks});
    let temporary = op.join("manifest.part");
    let mut published = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
    serde_json::to_writer(&mut published, &manifest)?;
    published.write_all(b"\n")?; published.sync_all()?;
    drop(published);
    fs::rename(temporary, op.join("manifest.json"))?;
    Ok(manifest)
}

/// Build a new catalog song value in memory; no settings, files or live state are modified.
/// The caller must commit this projection and staged files transactionally under the profile lock.
pub fn project_song_tracks(song: &Value, manifest: &Value, relative_folder: &Path) -> io::Result<Value> {
    if relative_folder.as_os_str().is_empty() || !relative_folder.components().all(|c| match c {
        Component::Normal(part) => part.to_str().map(|s| !s.contains('\\') && !s.contains(':')).unwrap_or(false),
        _ => false,
    }) {
        return Err(invalid("invalid profile-relative folder"));
    }
    if text(manifest, "schema")? != "vf-specialist-stage-v1" { return Err(invalid("unsupported stage manifest")); }
    let existing = song.get("tracks").and_then(Value::as_array).ok_or_else(|| invalid("song tracks missing"))?;
    let added = manifest.get("tracks").and_then(Value::as_array).ok_or_else(|| invalid("staged tracks missing"))?;
    if added.is_empty() || existing.len() + added.len() > 64 { return Err(invalid("track limit")); }
    let mut ids = HashSet::new();
    for track in existing {
        let id = text(track, "id")?;
        if !ids.insert(id.to_owned()) { return Err(invalid("duplicate existing track")); }
    }
    let mut result = song.clone();
    let target = result.get_mut("tracks").and_then(Value::as_array_mut).ok_or_else(|| invalid("song tracks missing"))?;
    for track in added {
        let id = text(track, "id")?;
        let label = text(track, "label")?;
        let file = text(track, "file")?;
        let hash = text(track, "sha256")?;
        let role_hash = hex(&Sha256::digest(label.as_bytes()));
        if id.len() != 28 || !id.is_ascii() || !id.starts_with("sp_") || id.as_bytes().get(15) != Some(&b'_') ||
            !valid_hex(&id[3..15], 12) || !valid_hex(&id[16..], 12) || !valid_role(label) ||
            !valid_hex(hash, 64) || id != format!("sp_{}_{}", &role_hash[..12], &hash[..12]) ||
            file != format!("{id}.mp3") || !ids.insert(id.to_owned()) {
            return Err(invalid("invalid or duplicate staged track"));
        }
        let relative = relative_folder.join(file);
        let relative = relative.to_str().ok_or_else(|| invalid("non-utf8 path"))?.replace('\\', "/");
        // The player integration must honor this conservative default; the
        // prototype does not modify existing per-setlist mixer settings.
        target.push(json!({"id":id,"label":label,"file":relative,"defaultGain":0}));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::PathBuf, time::{SystemTime, UNIX_EPOCH}};

    const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    fn expected() -> ExpectedJob<'static> {
        ExpectedJob { stem_id:"guitar", input_sha256:DIGEST, model_sha256:DIGEST, profile_sha256:DIGEST }
    }
    fn fixture() -> (PathBuf, PathBuf, PathBuf) {
        let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");
        fs::create_dir_all(&parent).unwrap();
        let name = format!("{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos());
        let root = parent.join(name);
        let job = root.join("job"); let stage = root.join("stage");
        fs::create_dir_all(&job).unwrap(); fs::create_dir_all(&stage).unwrap();
        let source = job.join("guitar.mp3"); fs::write(&source, b"synthetic mp3 bytes").unwrap();
        let digest = hex(&Sha256::digest(b"synthetic mp3 bytes"));
        let receipt = job.join("receipt.json");
        fs::write(&receipt, serde_json::to_vec(&json!({"schema":"stem-specialist-receipt-v1","status":"succeeded","format":"mp3","stemId":"guitar","inputSha256":DIGEST,"modelSha256":DIGEST,"profileSha256":DIGEST, "outputs":[{"stemId":"guitar","path":source,"sha256":digest}]})).unwrap()).unwrap();
        (job, stage, receipt)
    }
    #[cfg(windows)]
    fn approve_job(profile: &Path, manifest: &Value, source: Value, song_id: &str, track_id: &str, intent: &str) {
        let folder = profile.join("data/specialist-jobs"); fs::create_dir_all(&folder).unwrap();
        let op = manifest["operationId"].as_str().unwrap();
        let outputs: Vec<_> = manifest["tracks"].as_array().unwrap().iter().map(|t|t["id"].clone()).collect();
        let job = json!({"schema":"vf-specialist-approved-job-v1","status":"approved","operationId":op,
            "songId":song_id,"inputTrackId":track_id,"inputSha256":manifest["inputSha256"],
            "modelSha256":manifest["modelSha256"],"profileSha256":manifest["profileSha256"],
            "stemId":manifest["stemId"],"source":source,"intent":intent,"approvedOutputIds":outputs});
        fs::write(folder.join(format!("{op}.json")), serde_json::to_vec(&job).unwrap()).unwrap();
    }
    #[test]
    fn stages_only_approved_and_never_overwrites() {
        let (job, stage, receipt) = fixture();
        let id = "00112233445566778899aabbccddeeff";
        let selection = vec!["guitar".to_owned()];
        let result = stage_accepted(&receipt, &job, &stage, id, &selection, &expected()).unwrap();
        let file = result["tracks"][0]["file"].as_str().unwrap();
        assert_eq!(fs::read(stage.join(id).join(file)).unwrap(), b"synthetic mp3 bytes");
        assert!(stage.join(id).join("manifest.json").is_file());
        assert!(stage_accepted(&receipt, &job, &stage, id, &selection, &expected()).is_err());
        assert_eq!(fs::read(job.join("guitar.mp3")).unwrap(), b"synthetic mp3 bytes");
    }
    #[test]
    fn rejects_tampered_without_manifest() {
        let (job, stage, receipt) = fixture();
        fs::write(job.join("guitar.mp3"), b"changed").unwrap();
        let id = "11112233445566778899aabbccddeeff";
        assert!(stage_accepted(&receipt, &job, &stage, id, &["guitar".into()], &expected()).is_err());
        assert!(!stage.join(id).join("manifest.json").exists());
    }
    #[test]
    fn rejects_unselected_missing_and_bad_operation() {
        let (job, stage, receipt) = fixture();
        assert!(stage_accepted(&receipt, &job, &stage, "../bad", &["guitar".into()], &expected()).is_err());
        assert!(stage_accepted(&receipt, &job, &stage, "22222233445566778899aabbccddeeff", &["bass".into()], &expected()).is_err());
        assert_eq!(fs::read_dir(stage).unwrap().count(), 0);
    }
    #[test]
    fn rejects_output_outside_job() {
        let (job, stage, receipt) = fixture();
        let external = stage.join("external.mp3"); fs::write(&external, b"x").unwrap();
        let mut v: Value = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
        v["outputs"][0]["path"] = json!(external); fs::write(&receipt, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(stage_accepted(&receipt, &job, &stage, "33332233445566778899aabbccddeeff", &["guitar".into()], &expected()).is_err());
    }
    #[test]
    fn rejects_receipt_from_different_job() {
        let (job, stage, receipt) = fixture();
        let mismatch = ExpectedJob { stem_id:"guitar", input_sha256:"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", ..expected() };
        assert!(stage_accepted(&receipt, &job, &stage, "44442233445566778899aabbccddeeff", &["guitar".into()], &mismatch).is_err());
        assert_eq!(fs::read_dir(stage).unwrap().count(), 0);
    }
    #[test]
    fn projects_only_approved_tracks_without_touching_song_or_settings() {
        let (job, stage, receipt) = fixture();
        let result = stage_accepted(&receipt, &job, &stage, "55552233445566778899aabbccddeeff", &["guitar".into()], &expected()).unwrap();
        let song = json!({"id":"song-1", "title":"Song", "tracks":[{"id":"bass","file":"old/bass.mp3"}], "lyrics":"testo", "other":123});
        let settings = json!({"speed":1.1,"key":2,"levels":{"bass":37}});
        let before_song = song.clone(); let before_settings = settings.clone();
        let projection = project_song_tracks(&song, &result, Path::new("Songs/song-1/refined")).unwrap();
        assert_eq!(song, before_song); assert_eq!(settings, before_settings);
        assert_eq!(projection["tracks"][0], before_song["tracks"][0]);
        assert_eq!(projection["tracks"].as_array().unwrap().len(), 2);
        assert_eq!(projection["lyrics"], before_song["lyrics"]);
        assert!(projection["tracks"][1]["file"].as_str().unwrap().starts_with("Songs/song-1/refined/"));
        assert!(project_song_tracks(&projection, &result, Path::new("Songs/song-1/refined")).is_err());
        assert!(project_song_tracks(&song, &result, Path::new("../outside")).is_err());
    }
    #[test]
    fn stable_identifiers_across_operations() {
        let (job, stage, receipt) = fixture();
        let a = stage_accepted(&receipt, &job, &stage, "66662233445566778899aabbccddeeff", &["guitar".into()], &expected()).unwrap();
        let b = stage_accepted(&receipt, &job, &stage, "77772233445566778899aabbccddeeff", &["guitar".into()], &expected()).unwrap();
        assert_eq!(a["tracks"][0]["id"], b["tracks"][0]["id"]);
    }
    #[test]
    fn rejects_forged_ids_and_above_track_limit() {
        let (job, stage, receipt) = fixture();
        let mut result = stage_accepted(&receipt, &job, &stage, "88882233445566778899aabbccddeeff", &["guitar".into()], &expected()).unwrap();
        let mut existing = Vec::new();
        for i in 0..64 { existing.push(json!({"id":format!("track_{i}")})); }
        assert!(project_song_tracks(&json!({"tracks":existing}), &result, Path::new("Songs/a")).is_err());
        result["tracks"][0]["id"] = json!("sp_aaaaaaaaaaaa_bbbbbbbbbbbb");
        assert!(project_song_tracks(&json!({"tracks":[]}), &result, Path::new("Songs/a")).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn synthetic_transaction_recovers_all_interrupted_stages() {
        for stop in 1..=4 {
            let (job, stage, receipt) = fixture();
            let op = "bbbb2233445566778899aabbccddeeff";
            stage_accepted(&receipt, &job, &stage, op, &["guitar".into()], &expected()).unwrap();
            let profile = job.parent().unwrap().join("profile");
            fs::create_dir_all(profile.join("data")).unwrap();
            fs::write(profile.join("SYNTHETIC-VF-TEST-ONLY"), b"fixture").unwrap();
            let old = json!({"songs":[{"id":"song-1","lyrics":"hello","tracks":[{"id":"bass","file":"original.mp3"}]}]});
            let state = json!({"settings":{"speed":1.2,"volumes":{"bass":32}}});
            let old_bytes = serde_json::to_vec(&old).unwrap();
            let state_bytes = serde_json::to_vec(&state).unwrap();
            fs::write(profile.join("data/catalog.json"), &old_bytes).unwrap();
            fs::write(profile.join("data/state.json"), &state_bytes).unwrap();
            fs::write(profile.join("original.mp3"), b"original untouched").unwrap();
            let lock = synthetic_transaction::SyntheticLock::acquire(&profile).unwrap();
            assert!(synthetic_transaction::SyntheticLock::acquire(&profile).is_err());
            let result = synthetic_transaction::apply(&lock, "song-1", &stage.join(op), op, stop);
            if stop < 4 { assert!(result.is_err()); } else { assert!(result.is_ok()); }
            synthetic_transaction::recover(&lock, op).unwrap();
            synthetic_transaction::recover(&lock, op).unwrap();
            let actual: Value = serde_json::from_slice(&fs::read(profile.join("data/catalog.json")).unwrap()).unwrap();
            assert_eq!(actual["songs"][0]["tracks"].as_array().unwrap().len(), if stop < 4 { 1 } else { 2 });
            assert_eq!(fs::read(profile.join("data/state.json")).unwrap(), state_bytes);
            assert_eq!(fs::read(profile.join("original.mp3")).unwrap(), b"original untouched");
        }
    }
    #[cfg(windows)]
    #[test]
    fn synthetic_transaction_rejects_tampered_staged_audio() {
        let (job, stage, receipt) = fixture();
        let op = "eeee2233445566778899aabbccddeeff";
        let manifest = stage_accepted(&receipt, &job, &stage, op, &["guitar".into()], &expected()).unwrap();
        let staged = stage.join(op);
        fs::write(staged.join(text(&manifest["tracks"][0], "file").unwrap()), b"tampered").unwrap();
        let profile = job.parent().unwrap().join("profile-tamper");
        fs::create_dir_all(profile.join("data")).unwrap();
        fs::write(profile.join("SYNTHETIC-VF-TEST-ONLY"), b"fixture").unwrap();
        let catalog = serde_json::to_vec(&json!({"songs":[{"id":"song-1","tracks":[{"id":"bass","file":"original.mp3"}]}]})).unwrap();
        fs::write(profile.join("data/catalog.json"), &catalog).unwrap();
        fs::write(profile.join("data/state.json"), b"unchanged state").unwrap();
        fs::write(profile.join("original.mp3"), b"unchanged original").unwrap();
        let lock = synthetic_transaction::SyntheticLock::acquire(&profile).unwrap();
        assert!(synthetic_transaction::apply(&lock, "song-1", &staged, op, 0).is_err());
        assert_eq!(fs::read(profile.join("data/catalog.json")).unwrap(), catalog);
        assert_eq!(fs::read(profile.join("data/state.json")).unwrap(), b"unchanged state");
        assert_eq!(fs::read(profile.join("original.mp3")).unwrap(), b"unchanged original");
        assert!(!profile.join("data/specialist-tracks").join(op).exists());
    }
    #[cfg(windows)]
    #[test]
    fn synthetic_pending_transaction_blocks_next_until_recovery() {
        let (job, stage, receipt) = fixture();
        let first = "11112233445566778899aabbccddeeff";
        let second = "22222233445566778899aabbccddeeff";
        stage_accepted(&receipt, &job, &stage, first, &["guitar".into()], &expected()).unwrap();
        stage_accepted(&receipt, &job, &stage, second, &["guitar".into()], &expected()).unwrap();
        let profile = job.parent().unwrap().join("profile-pending");
        fs::create_dir_all(profile.join("data")).unwrap();
        fs::write(profile.join("SYNTHETIC-VF-TEST-ONLY"), b"fixture").unwrap();
        let catalog = serde_json::to_vec(&json!({"songs":[{"id":"song-1","tracks":[{"id":"bass","file":"original.mp3"}]}]})).unwrap();
        fs::write(profile.join("data/catalog.json"), &catalog).unwrap();
        let lock = synthetic_transaction::SyntheticLock::acquire(&profile).unwrap();
        assert!(synthetic_transaction::apply(&lock, "song-1", &stage.join(first), first, 2).is_err());
        assert!(synthetic_transaction::apply(&lock, "song-1", &stage.join(second), second, 0).is_err());
        assert_eq!(fs::read(profile.join("data/catalog.json")).unwrap(), catalog);
        synthetic_transaction::recover(&lock, first).unwrap();
        synthetic_transaction::apply(&lock, "song-1", &stage.join(second), second, 0).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn refinement_preserves_originals_settings_and_records_source() {
        use super::synthetic_transaction::{apply_refinement, recover, RefinementIntent, RefinementOrigin, RefinementSource, SyntheticLock};
        for stop in 0..=3 {
            let (job, stage, receipt_path) = fixture();
            let op = "ffff2233445566778899aabbccddeeff";
            let input_hash = hex(&Sha256::digest(b"bass original"));
            let mut receipt: Value = serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
            receipt["inputSha256"] = json!(input_hash);
            fs::write(&receipt_path, serde_json::to_vec(&receipt).unwrap()).unwrap();
            let job_expected = ExpectedJob { input_sha256:&input_hash, ..expected() };
            let manifest = stage_accepted(&receipt_path, &job, &stage, op, &["guitar".into()], &job_expected).unwrap();
            let profile = job.parent().unwrap().join("profile-refinement");
            fs::create_dir_all(profile.join("data")).unwrap();
            fs::create_dir_all(profile.join("Songs/a")).unwrap();
            fs::write(profile.join("SYNTHETIC-VF-TEST-ONLY"), b"fixture").unwrap();
            fs::write(profile.join("Songs/a/bass.mp3"), b"bass original").unwrap();
            fs::write(profile.join("Songs/a/drums.mp3"), b"drums original").unwrap();
            fs::write(profile.join("Songs/a/lyrics.chordpro"), b"{title: Hello}\noriginal words").unwrap();
            let url = "https://www.youtube.com/watch?v=AbCdEf12345";
            let song = json!({"id":"song-1","youtubeUrl":url,"chordPro":"Songs/a/lyrics.chordpro",
                "lyricsHistory":[{"id":"v1","text":"older"},{"id":"v2","text":"current"}], "tracks":[
                {"id":"bass","file":"Songs/a/bass.mp3"},{"id":"drums","file":"Songs/a/drums.mp3"}]});
            let catalog = serde_json::to_vec(&json!({"songs":[song]})).unwrap();
            let state = br#"{"setlists":[{"id":"set-1","settings":[{"speed":1.2,"key":-1,"levels":{"bass":37,"drums":81}}]}]}"#;
            fs::write(profile.join("data/catalog.json"), &catalog).unwrap();
            fs::write(profile.join("data/state.json"), state).unwrap();
            let lock = SyntheticLock::acquire(&profile).unwrap();
            let wrong_url = RefinementOrigin { source:RefinementSource::YouTube { expected_url:"https://youtu.be/ZzCdEf12345" }, input_track_id:"bass", intent:RefinementIntent::Add };
            assert!(apply_refinement(&lock, "song-1", &stage.join(op), op, 0, &wrong_url).is_err());
            let wrong_track = RefinementOrigin { source:RefinementSource::YouTube { expected_url:url }, input_track_id:"drums", intent:RefinementIntent::Add };
            assert!(apply_refinement(&lock, "song-1", &stage.join(op), op, 0, &wrong_track).is_err());
            assert_eq!(fs::read(profile.join("data/catalog.json")).unwrap(), catalog);
            let origin = RefinementOrigin { source:RefinementSource::YouTube { expected_url:"https://youtu.be/AbCdEf12345" }, input_track_id:"bass", intent:RefinementIntent::ProposeReplacement };
            assert!(apply_refinement(&lock, "song-1", &stage.join(op), op, 0, &origin).is_err());
            approve_job(&profile, &manifest, json!({"type":"youtube","url":url,"videoId":"AbCdEf12345"}), "song-1", "bass", "propose-replacement");
            let job_file = profile.join("data/specialist-jobs").join(format!("{op}.json"));
            let approved_bytes = fs::read(&job_file).unwrap();
            let mut changed_job: Value = serde_json::from_slice(&approved_bytes).unwrap();
            changed_job["approvedOutputIds"] = json!(["unapproved"]);
            fs::write(&job_file, serde_json::to_vec(&changed_job).unwrap()).unwrap();
            assert!(apply_refinement(&lock, "song-1", &stage.join(op), op, 0, &origin).is_err());
            let mut changed_job: Value = serde_json::from_slice(&approved_bytes).unwrap();
            changed_job["modelSha256"] = json!("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
            fs::write(&job_file, serde_json::to_vec(&changed_job).unwrap()).unwrap();
            assert!(apply_refinement(&lock, "song-1", &stage.join(op), op, 0, &origin).is_err());
            let mut changed_job: Value = serde_json::from_slice(&approved_bytes).unwrap();
            changed_job["intent"] = json!("add");
            fs::write(&job_file, serde_json::to_vec(&changed_job).unwrap()).unwrap();
            assert!(apply_refinement(&lock, "song-1", &stage.join(op), op, 0, &origin).is_err());
            assert_eq!(fs::read(profile.join("data/catalog.json")).unwrap(), catalog);
            fs::write(&job_file, &approved_bytes).unwrap();
            let result = apply_refinement(&lock, "song-1", &stage.join(op), op, stop, &origin);
            if stop == 0 { assert!(result.is_ok()); } else { assert!(result.is_err()); recover(&lock, op).unwrap(); }
            let after: Value = serde_json::from_slice(&fs::read(profile.join("data/catalog.json")).unwrap()).unwrap();
            let actual = &after["songs"][0];
            assert_eq!(actual["tracks"][0]["id"], "bass"); assert_eq!(actual["tracks"][1]["id"], "drums");
            assert_eq!(actual["lyricsHistory"], song["lyricsHistory"]);
            if stop == 0 {
                assert_eq!(actual["tracks"][2]["defaultGain"], 0);
                assert_eq!(actual["refinements"][0]["source"]["url"], url);
                assert_eq!(actual["refinements"][0]["source"]["videoId"], "AbCdEf12345");
                assert_eq!(actual["refinements"][0]["replacementActivated"], false);
            } else { assert_eq!(actual["tracks"].as_array().unwrap().len(), 2); }
            assert_eq!(fs::read(profile.join("data/state.json")).unwrap(), state);
            assert_eq!(fs::read(profile.join("Songs/a/bass.mp3")).unwrap(), b"bass original");
            assert_eq!(fs::read(profile.join("Songs/a/drums.mp3")).unwrap(), b"drums original");
            assert_eq!(fs::read(profile.join("Songs/a/lyrics.chordpro")).unwrap(), b"{title: Hello}\noriginal words");
        }
    }
    #[cfg(windows)]
    #[test]
    fn local_refinement_requires_matching_original_audio_hash() {
        use super::synthetic_transaction::{apply_refinement, RefinementIntent, RefinementOrigin, RefinementSource, SyntheticLock};
        let (job, stage, receipt_path) = fixture();
        let op = "abab2233445566778899aabbccddeeff";
        let track_hash = hex(&Sha256::digest(b"bass original"));
        let audio_hash = hex(&Sha256::digest(b"original full mix"));
        let mut receipt: Value = serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        receipt["inputSha256"] = json!(track_hash);
        fs::write(&receipt_path, serde_json::to_vec(&receipt).unwrap()).unwrap();
        let job_expected = ExpectedJob { input_sha256:&track_hash, ..expected() };
        let manifest = stage_accepted(&receipt_path, &job, &stage, op, &["guitar".into()], &job_expected).unwrap();
        let profile = job.parent().unwrap().join("profile-local");
        fs::create_dir_all(profile.join("data")).unwrap(); fs::create_dir_all(profile.join("Songs/a")).unwrap();
        fs::write(profile.join("SYNTHETIC-VF-TEST-ONLY"), b"fixture").unwrap();
        fs::write(profile.join("Songs/a/audio.mp3"), b"original full mix").unwrap();
        fs::write(profile.join("Songs/a/bass.mp3"), b"bass original").unwrap();
        let catalog = json!({"songs":[{"id":"song-1","audio":"Songs/a/audio.mp3","youtubeUrl":null,
            "tracks":[{"id":"bass","file":"Songs/a/bass.mp3"}]}]});
        fs::write(profile.join("data/catalog.json"), serde_json::to_vec(&catalog).unwrap()).unwrap();
        let lock = SyntheticLock::acquire(&profile).unwrap();
        let bad = RefinementOrigin { source:RefinementSource::LocalAudio { expected_sha256:DIGEST }, input_track_id:"bass", intent:RefinementIntent::Add };
        assert!(apply_refinement(&lock, "song-1", &stage.join(op), op, 0, &bad).is_err());
        assert_eq!(fs::read(profile.join("Songs/a/audio.mp3")).unwrap(), b"original full mix");
        let correct = RefinementOrigin { source:RefinementSource::LocalAudio { expected_sha256:&audio_hash }, input_track_id:"bass", intent:RefinementIntent::Add };
        approve_job(&profile, &manifest, json!({"type":"local-audio","sha256":audio_hash}), "song-1", "bass", "add");
        apply_refinement(&lock, "song-1", &stage.join(op), op, 0, &correct).unwrap();
        let after: Value = serde_json::from_slice(&fs::read(profile.join("data/catalog.json")).unwrap()).unwrap();
        assert_eq!(after["songs"][0]["refinements"][0]["source"]["sha256"], audio_hash);
        assert_eq!(after["songs"][0]["tracks"][1]["defaultGain"], 0);
    }
    #[cfg(windows)]
    #[test]
    fn approved_job_commits_into_real_shaped_isolated_catalog() {
        use super::synthetic_transaction::{apply_refinement, RefinementIntent, RefinementOrigin, RefinementSource, SyntheticLock};
        let (job, stage, receipt_path) = fixture();
        let op = "abac2233445566778899aabbccddeeff";
        let input_hash = hex(&Sha256::digest(b"synthetic existing bass"));
        let mut receipt: Value = serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        receipt["inputSha256"] = json!(input_hash);
        fs::write(&receipt_path, serde_json::to_vec(&receipt).unwrap()).unwrap();
        let job_expected = ExpectedJob { input_sha256:&input_hash, ..expected() };
        let manifest = stage_accepted(&receipt_path, &job, &stage, op, &["guitar".into()], &job_expected).unwrap();
        let profile = job.parent().unwrap().join("profile-real-shape");
        fs::create_dir_all(profile.join("data")).unwrap(); fs::create_dir_all(profile.join("StemBatch")).unwrap();
        fs::create_dir_all(profile.join("Songs/catalog-a")).unwrap();
        fs::write(profile.join("SYNTHETIC-VF-TEST-ONLY"), b"fixture").unwrap();
        let template = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vf-domain-rs/tests/fixtures/profile");
        let catalog: Value = serde_json::from_slice(&fs::read(template.join("data/catalog.json")).unwrap()).unwrap();
        let mut state: Value = serde_json::from_slice(&fs::read(template.join("data/state.json")).unwrap()).unwrap();
        state["setlists"][0]["settings"][0]["levels"] = json!({"bass":37,"drums":81});
        let state_bytes = serde_json::to_vec(&state).unwrap();
        fs::write(profile.join("data/catalog.json"), serde_json::to_vec(&catalog).unwrap()).unwrap();
        fs::write(profile.join("data/state.json"), &state_bytes).unwrap();
        fs::write(profile.join("Songs/catalog-a/audio.mp3"), b"synthetic original mix").unwrap();
        for track in catalog["songs"][0]["tracks"].as_array().unwrap() {
            let path = profile.join(track["file"].as_str().unwrap());
            let content = if track["id"] == "bass" { b"synthetic existing bass".as_slice() } else { b"synthetic existing track".as_slice() };
            fs::write(path, content).unwrap();
        }
        let url = "https://www.youtube.com/watch?v=AAAAAAAAAAA";
        approve_job(&profile, &manifest, json!({"type":"youtube","url":url,"videoId":"AAAAAAAAAAA"}), "catalog-a", "bass", "propose-replacement");
        let origin = RefinementOrigin { source:RefinementSource::YouTube { expected_url:"https://youtu.be/AAAAAAAAAAA" },
            input_track_id:"bass", intent:RefinementIntent::ProposeReplacement };
        let lock = SyntheticLock::acquire(&profile).unwrap();
        apply_refinement(&lock, "catalog-a", &stage.join(op), op, 0, &origin).unwrap();
        let resolved = vf_domain_rs::resolve_song(&profile, &profile.join("StemBatch"), "catalog-a").unwrap().unwrap();
        assert_eq!(resolved.public["tracks"].as_array().unwrap().len(), 8);
        assert_eq!(resolved.public["tracks"][7]["defaultGain"], 0);
        assert_eq!(resolved.public["provenanceStatus"], "verified");
        assert_eq!(fs::read(profile.join("data/state.json")).unwrap(), state_bytes);
        assert_eq!(fs::read(profile.join("Songs/catalog-a/bass.mp3")).unwrap(), b"synthetic existing bass");
        assert_eq!(fs::read(profile.join("Songs/catalog-a/drums.mp3")).unwrap(), b"synthetic existing track");
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "owned subprocess invoked only by refinement interruption test"]
    fn refinement_kill_child() {
        use super::synthetic_transaction::{apply_refinement, RefinementIntent, RefinementOrigin, RefinementSource, SyntheticLock};
        use std::{thread, time::Duration};
        let profile = PathBuf::from(std::env::var_os("VF_TEST_PROFILE").unwrap());
        let stage = PathBuf::from(std::env::var_os("VF_TEST_STAGE").unwrap());
        let ready = PathBuf::from(std::env::var_os("VF_TEST_READY").unwrap());
        let op = "acac2233445566778899aabbccddeeff";
        let origin = RefinementOrigin { source:RefinementSource::YouTube { expected_url:"https://youtu.be/AAAAAAAAAAA" },
            input_track_id:"bass", intent:RefinementIntent::ProposeReplacement };
        let lock = SyntheticLock::acquire(&profile).unwrap();
        assert!(apply_refinement(&lock, "catalog-a", &stage, op, 3, &origin).is_err());
        fs::write(ready, b"ready").unwrap();
        loop { thread::sleep(Duration::from_millis(100)); }
    }
    #[cfg(windows)]
    #[test]
    fn approved_refinement_recovers_after_owned_process_kill() {
        use super::synthetic_transaction::{recover, SyntheticLock};
        use std::{process::Command, thread, time::{Duration, Instant}};
        let (job, stage, receipt_path) = fixture();
        let op = "acac2233445566778899aabbccddeeff";
        let input_hash = hex(&Sha256::digest(b"synthetic existing bass"));
        let mut receipt: Value = serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        receipt["inputSha256"] = json!(input_hash);
        fs::write(&receipt_path, serde_json::to_vec(&receipt).unwrap()).unwrap();
        let job_expected = ExpectedJob { input_sha256:&input_hash, ..expected() };
        let manifest = stage_accepted(&receipt_path, &job, &stage, op, &["guitar".into()], &job_expected).unwrap();
        let profile = job.parent().unwrap().join("profile-real-shape-kill");
        fs::create_dir_all(profile.join("data")).unwrap(); fs::create_dir_all(profile.join("Songs/catalog-a")).unwrap();
        fs::write(profile.join("SYNTHETIC-VF-TEST-ONLY"), b"fixture").unwrap();
        let template = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vf-domain-rs/tests/fixtures/profile");
        let catalog_bytes = fs::read(template.join("data/catalog.json")).unwrap();
        let state_bytes = fs::read(template.join("data/state.json")).unwrap();
        fs::write(profile.join("data/catalog.json"), &catalog_bytes).unwrap();
        fs::write(profile.join("data/state.json"), &state_bytes).unwrap();
        fs::write(profile.join("Songs/catalog-a/bass.mp3"), b"synthetic existing bass").unwrap();
        fs::write(profile.join("Songs/catalog-a/drums.mp3"), b"synthetic original drums").unwrap();
        approve_job(&profile, &manifest, json!({"type":"youtube","url":"https://www.youtube.com/watch?v=AAAAAAAAAAA","videoId":"AAAAAAAAAAA"}),
            "catalog-a", "bass", "propose-replacement");
        let ready = profile.join("child-ready");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "tests::refinement_kill_child"])
            .env("VF_TEST_PROFILE", &profile).env("VF_TEST_STAGE", stage.join(op)).env("VF_TEST_READY", &ready).spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while !ready.exists() && Instant::now() < deadline { thread::sleep(Duration::from_millis(20)); }
        let did_reach = ready.exists(); child.kill().unwrap(); child.wait().unwrap();
        assert!(did_reach, "owned child did not reach kill point");
        let lock = SyntheticLock::acquire(&profile).unwrap(); recover(&lock, op).unwrap();
        assert_eq!(fs::read(profile.join("data/catalog.json")).unwrap(), catalog_bytes);
        assert_eq!(fs::read(profile.join("data/state.json")).unwrap(), state_bytes);
        assert_eq!(fs::read(profile.join("Songs/catalog-a/bass.mp3")).unwrap(), b"synthetic existing bass");
        assert_eq!(fs::read(profile.join("Songs/catalog-a/drums.mp3")).unwrap(), b"synthetic original drums");
    }
    #[cfg(windows)]
    #[test]
    fn synthetic_recovery_can_resume_after_interruption() {
        for recovery_stop in 1..=3 {
            let (job, stage, receipt) = fixture();
            let op = "cccc2233445566778899aabbccddeeff";
            stage_accepted(&receipt, &job, &stage, op, &["guitar".into()], &expected()).unwrap();
            let profile = job.parent().unwrap().join("profile-recovery");
            fs::create_dir_all(profile.join("data")).unwrap();
            fs::write(profile.join("SYNTHETIC-VF-TEST-ONLY"), b"fixture").unwrap();
            let catalog = serde_json::to_vec(&json!({"songs":[{"id":"song-1","tracks":[{"id":"bass","file":"original.mp3"}]}]})).unwrap();
            fs::write(profile.join("data/catalog.json"), &catalog).unwrap();
            fs::write(profile.join("data/state.json"), b"settings unchanged").unwrap();
            fs::write(profile.join("original.mp3"), b"original untouched").unwrap();
            let lock = synthetic_transaction::SyntheticLock::acquire(&profile).unwrap();
            assert!(synthetic_transaction::apply(&lock, "song-1", &stage.join(op), op, 3).is_err());
            assert!(synthetic_transaction::test_recover_stop(&lock, op, recovery_stop).is_err());
            synthetic_transaction::recover(&lock, op).unwrap();
            assert_eq!(fs::read(profile.join("data/catalog.json")).unwrap(), catalog);
            assert_eq!(fs::read(profile.join("data/state.json")).unwrap(), b"settings unchanged");
            assert_eq!(fs::read(profile.join("original.mp3")).unwrap(), b"original untouched");
        }
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "owned subprocess invoked only by interruption test"]
    fn synthetic_kill_child() {
        use std::{thread, time::Duration};
        let profile = PathBuf::from(std::env::var_os("VF_TEST_PROFILE").unwrap());
        let stage = PathBuf::from(std::env::var_os("VF_TEST_STAGE").unwrap());
        let ready = PathBuf::from(std::env::var_os("VF_TEST_READY").unwrap());
        let mode = std::env::var("VF_TEST_MODE").unwrap();
        let op = "dddd2233445566778899aabbccddeeff";
        let lock = synthetic_transaction::SyntheticLock::acquire(&profile).unwrap();
        if mode == "apply" {
            assert!(synthetic_transaction::apply(&lock, "song-1", &stage, op, 3).is_err());
        } else {
            assert!(synthetic_transaction::test_recover_stop(&lock, op, 1).is_err());
        }
        fs::write(ready, b"ready").unwrap();
        loop { thread::sleep(Duration::from_millis(100)); }
    }
    #[cfg(windows)]
    #[test]
    fn synthetic_recovery_after_owned_process_kill() {
        use std::{process::Command, thread, time::{Duration, Instant}};
        for mode in ["apply", "recover"] {
            let (job, stage, receipt) = fixture();
            let op = "dddd2233445566778899aabbccddeeff";
            stage_accepted(&receipt, &job, &stage, op, &["guitar".into()], &expected()).unwrap();
            let profile = job.parent().unwrap().join("profile-kill");
            fs::create_dir_all(profile.join("data")).unwrap();
            fs::write(profile.join("SYNTHETIC-VF-TEST-ONLY"), b"fixture").unwrap();
            let original_catalog = serde_json::to_vec(&json!({"songs":[{"id":"song-1","tracks":[{"id":"bass","file":"original.mp3"}]}]})).unwrap();
            fs::write(profile.join("data/catalog.json"), &original_catalog).unwrap();
            fs::write(profile.join("data/state.json"), b"unchanged state").unwrap();
            fs::write(profile.join("original.mp3"), b"unchanged audio").unwrap();
            if mode == "recover" {
                let lock = synthetic_transaction::SyntheticLock::acquire(&profile).unwrap();
                assert!(synthetic_transaction::apply(&lock, "song-1", &stage.join(op), op, 3).is_err());
            }
            let ready = profile.join("child-ready");
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "tests::synthetic_kill_child"])
                .env("VF_TEST_PROFILE", &profile).env("VF_TEST_STAGE", stage.join(op))
                .env("VF_TEST_READY", &ready).env("VF_TEST_MODE", mode).spawn().unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            while !ready.exists() && Instant::now() < deadline { thread::sleep(Duration::from_millis(20)); }
            let did_reach = ready.exists();
            child.kill().unwrap(); child.wait().unwrap();
            assert!(did_reach, "owned child did not reach kill point");
            let lock = synthetic_transaction::SyntheticLock::acquire(&profile).unwrap();
            synthetic_transaction::recover(&lock, op).unwrap();
            assert_eq!(fs::read(profile.join("data/catalog.json")).unwrap(), original_catalog);
            assert_eq!(fs::read(profile.join("data/state.json")).unwrap(), b"unchanged state");
            assert_eq!(fs::read(profile.join("original.mp3")).unwrap(), b"unchanged audio");
        }
    }
    #[cfg(windows)]
    #[test]
    fn refuses_junction_in_any_path_component() {
        let (job, stage, receipt) = fixture();
        let junction = job.parent().unwrap().join("junction-job");
        let link_arg = junction.to_string_lossy().replace('/', "\\");
        let job_arg = job.to_string_lossy().replace('/', "\\");
        let status = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link_arg).arg(&job_arg).status().unwrap();
        assert!(status.success(), "fixture junction creation failed");
        assert!(reject_reparse_components(&junction.join("guitar.mp3")).is_err());
        assert!(stage_accepted(&junction.join("receipt.json"), &junction, &stage,
            "99992233445566778899aabbccddeeff", &["guitar".into()], &expected()).is_err());
        assert!(receipt.is_file());
        assert_eq!(fs::read_dir(stage).unwrap().count(), 0);
    }
    #[test]
    #[ignore = "private real audio; run only when explicitly authorized"]
    fn qualify_private_real_receipt() {
        fn digest_file(path: &Path) -> String {
            let mut input = File::open(path).unwrap();
            let mut digest = Sha256::new(); let mut bytes = [0u8; 64 * 1024];
            loop { let n = input.read(&mut bytes).unwrap(); if n == 0 { break; } digest.update(&bytes[..n]); }
            hex(&digest.finalize())
        }
        let job = Path::new(r"H:\VoiceFollowing\experiments\vf-rust-server\.runtime\tests\specialist-real-20261208234445475\result");
        let receipt_path = job.join("receipt.json");
        let receipt: Value = serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        let input = digest_file(Path::new(text(&receipt, "input").unwrap()));
        let model = digest_file(Path::new(text(&receipt, "model").unwrap()));
        let profile = digest_file(Path::new(text(&receipt, "profile").unwrap()));
        let before: Vec<_> = receipt["outputs"].as_array().unwrap().iter()
            .map(|o| digest_file(Path::new(text(o, "path").unwrap()))).collect();
        let expected = ExpectedJob { stem_id:"guitar", input_sha256:&input, model_sha256:&model, profile_sha256:&profile };
        let (_, stage, _) = fixture();
        let operation = "aaaa2233445566778899aabbccddeeff";
        let manifest = stage_accepted(&receipt_path, job, &stage, operation,
            &["guitar".into(), "other-after-guitar".into()], &expected).unwrap();
        for track in manifest["tracks"].as_array().unwrap() {
            assert_eq!(digest_file(&stage.join(operation).join(text(track, "file").unwrap())), text(track, "sha256").unwrap());
        }
        let after: Vec<_> = receipt["outputs"].as_array().unwrap().iter()
            .map(|o| digest_file(Path::new(text(o, "path").unwrap()))).collect();
        assert_eq!(before, after);
        let song = json!({"id":"real-fixture","tracks":[{"id":"bass","file":"old/bass.mp3"}],"lyrics":"original"});
        let settings = json!({"speed":1.2,"key":-1,"levels":{"bass":42}});
        let original_song = song.clone(); let original_settings = settings.clone();
        let updated = project_song_tracks(&song, &manifest, Path::new("Songs/real-fixture/refined")).unwrap();
        assert_eq!(updated["tracks"].as_array().unwrap().len(), 3);
        assert_eq!(song, original_song); assert_eq!(settings, original_settings);
        #[cfg(windows)]
        {
            let profile_root = stage.parent().unwrap().join("profile-real-audio-synthetic-catalog");
            fs::create_dir_all(profile_root.join("data")).unwrap();
            fs::write(profile_root.join("SYNTHETIC-VF-TEST-ONLY"), b"fixture").unwrap();
            fs::write(profile_root.join("data/catalog.json"), serde_json::to_vec(&json!({"songs":[song]})).unwrap()).unwrap();
            let settings_bytes = serde_json::to_vec(&settings).unwrap();
            fs::write(profile_root.join("data/state.json"), &settings_bytes).unwrap();
            let lock = synthetic_transaction::SyntheticLock::acquire(&profile_root).unwrap();
            synthetic_transaction::apply(&lock, "real-fixture", &stage.join(operation), operation, 0).unwrap();
            let catalog: Value = serde_json::from_slice(&fs::read(profile_root.join("data/catalog.json")).unwrap()).unwrap();
            assert_eq!(catalog["songs"][0]["tracks"].as_array().unwrap().len(), 3);
            assert_eq!(catalog["songs"][0]["lyrics"], "original");
            assert_eq!(fs::read(profile_root.join("data/state.json")).unwrap(), settings_bytes);
            for track in manifest["tracks"].as_array().unwrap() {
                let path = profile_root.join("data/specialist-tracks").join(operation).join(text(track, "file").unwrap());
                assert_eq!(digest_file(&path), text(track, "sha256").unwrap());
            }
            let final_source_hashes: Vec<_> = receipt["outputs"].as_array().unwrap().iter()
                .map(|o| digest_file(Path::new(text(o, "path").unwrap()))).collect();
            assert_eq!(before, final_source_hashes);
        }
    }
}
