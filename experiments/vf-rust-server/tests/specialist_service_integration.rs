#[path = "../src/specialist_adapter.rs"] #[allow(dead_code)] mod specialist_adapter;
#[path = "../src/specialist_service.rs"] #[allow(dead_code)] mod specialist_service;
use sha2::{Digest,Sha256};
use std::{fs,path::PathBuf,time::{Duration,Instant,SystemTime,UNIX_EPOCH}};

fn fixture(model:&[u8])->PathBuf{
    let parent=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();
    let root=parent.join(format!("split-service-{}",SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir_all(root.join("Models/guitar")).unwrap();fs::create_dir_all(root.join("StemBatch/.tools")).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_vf-specialist-fixture"),root.join("StemBatch/.tools/stem-specialist.exe")).unwrap();
    fs::write(root.join("Models/guitar/guitar.safetensors"),model).unwrap();fs::write(root.join("Models/guitar/profile.yaml"),b"profile").unwrap();
    fs::write(root.join("input.mp3"),b"input").unwrap();
    let hash=|b:&[u8]|->String{Sha256::digest(b).iter().map(|b|format!("{b:02x}")).collect()};
    let m=serde_json::json!({"fixture":true,"modelId":"bs-roformer-guitar","sourceUrl":"https://example.test/model",
        "termsUrl":"https://example.test/terms","modelSha256":hash(model),"profileSha256":hash(b"profile")});
    fs::write(root.join("Models/guitar/manifest.json"),serde_json::to_vec(&m).unwrap()).unwrap();root.canonicalize().unwrap()
}
#[test]
fn explicit_consent_process_and_candidate_access_are_bounded(){
    let root=fixture(b"good");let service=specialist_service::Service::default();
    assert_eq!(specialist_service::models(&root)["models"][0]["available"],true);
    assert!(service.submit(&root,"song-1","bass",&root.join("input.mp3"),false).is_err());
    let job=service.submit(&root,"song-1","bass",&root.join("input.mp3"),true).unwrap();
    let id=job["id"].as_str().unwrap();let deadline=Instant::now()+Duration::from_secs(8);
    let done=loop{let j=service.get(id).unwrap();if ["ready","failed"].contains(&j["status"].as_str().unwrap()){break j} assert!(Instant::now()<deadline);std::thread::sleep(Duration::from_millis(50));};
    assert_eq!(done["status"],"ready","{done}");assert_eq!(done["candidates"].as_array().unwrap().len(),2);
    assert!(service.candidate(id,"guitar").unwrap().is_file());assert!(service.candidate(id,"../../bad").is_none());
    assert_eq!(done["canAccept"],false);assert!(!service.cancel(id));
}
#[test]
fn cancel_and_duplicate_are_consistent(){
    let root=fixture(b"block");let service=specialist_service::Service::default();
    let job=service.submit(&root,"song-1","bass",&root.join("input.mp3"),true).unwrap();let id=job["id"].as_str().unwrap();
    assert!(service.submit(&root,"song-1","bass",&root.join("input.mp3"),true).is_err());assert!(service.cancel(id));
    let deadline=Instant::now()+Duration::from_secs(8);loop{let j=service.get(id).unwrap();if j["status"]=="cancelled"{break}assert!(Instant::now()<deadline);std::thread::sleep(Duration::from_millis(50));}
}
#[test]
fn different_jobs_are_queued_and_cancelled_without_overlap(){
    let root=fixture(b"block");let service=specialist_service::Service::default();
    let first=service.submit(&root,"song-1","bass",&root.join("input.mp3"),true).unwrap();
    let second=service.submit(&root,"song-2","bass",&root.join("input.mp3"),true).unwrap();
    let a=first["id"].as_str().unwrap();let b=second["id"].as_str().unwrap();
    assert_eq!(service.get(b).unwrap()["status"],"queued");assert!(service.has_active());
    assert!(service.cancel(b));assert_eq!(service.get(b).unwrap()["status"],"cancelled");assert!(service.cancel(a));
    let deadline=Instant::now()+Duration::from_secs(8);while service.has_active(){assert!(Instant::now()<deadline);std::thread::sleep(Duration::from_millis(50));}
}
