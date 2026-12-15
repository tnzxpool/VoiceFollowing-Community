use std::{fs,path::PathBuf,process::{Command,Stdio},time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
#[path = "../src/specialist_adapter.rs"] #[allow(dead_code)] mod specialist_adapter;
#[path = "../src/specialist_durable_queue.rs"] #[allow(dead_code)] mod specialist_durable_queue;
#[path = "../src/specialist_dispatch.rs"] #[allow(dead_code)] mod specialist_dispatch;
use sha2::{Digest,Sha256};
use std::sync::{Arc,atomic::AtomicBool};

fn fixture(mode: &[u8]) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");
    fs::create_dir_all(&root).unwrap();
    let now=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let job=root.join(format!("specialist-host-{now}"));fs::create_dir(&job).unwrap();
    fs::write(job.join("input.mp3"),b"fake input").unwrap();
    fs::write(job.join("model.safetensors"),mode).unwrap();
    fs::write(job.join("profile.yaml"),b"fake profile").unwrap();job
}
fn command(job: &PathBuf) -> Command {
    let mut c=Command::new(env!("CARGO_BIN_EXE_vf-specialist-host-experimental"));
    c.arg(env!("CARGO_BIN_EXE_vf-specialist-fixture")).arg(job.join("input.mp3"))
        .arg(job.join("model.safetensors")).arg(job.join("profile.yaml")).arg(job)
        .arg("song-1").arg("guitar-v1").arg("--terms-accepted")
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());c
}
#[test]
fn fake_worker_receipt_verification_and_consent() {
    let job=fixture(b"good");let output=command(&job).output().unwrap();
    assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stdout).contains("ready-for-review"));
    assert!(job.join("result/guitar.mp3").exists());
    let job=fixture(b"corrupt");let output=command(&job).output().unwrap();
    assert!(!output.status.success());assert!(String::from_utf8_lossy(&output.stderr).contains("hash mismatch"));
    let job=fixture(b"good");let mut c=command(&job); c.arg("extra");
    assert!(!c.output().unwrap().status.success());assert!(!job.join("result").exists());
}
#[test]
fn cancel_during_synthetic_worker_stops_direct_child() {
    let job=fixture(b"block");let child=command(&job).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let started=Instant::now();fs::write(job.join("cancel.request"),b"stop").unwrap();
    let result=child.wait_with_output().unwrap();
    assert!(!result.status.success());assert!(started.elapsed()<Duration::from_secs(5));
    assert!(String::from_utf8_lossy(&result.stderr).contains("cancelled"));
    assert!(!job.join("result").exists());
}
#[test]
fn persistent_queue_runs_the_fixture_process_and_records_result(){
    use specialist_adapter::{ProcessWorker,Request,State};
    let job=fixture(b"good");fs::write(job.join("SYNTHETIC-VF-TEST-ONLY"),b"x").unwrap();
    let req=Request{id:"job-1".into(),song_id:"song-1".into(),profile:"guitar-v1".into(),stem_id:"guitar".into(),
        checkpoint:job.join("model.safetensors"),profile_yaml:job.join("profile.yaml"),input_mp3:job.join("input.mp3")};
    let model_hash:String=Sha256::digest(b"good").iter().map(|b|format!("{b:02x}")).collect();
    let mut q=specialist_durable_queue::Queue::open(&job).unwrap();
    q.enqueue(&req.id,&req.song_id,&req.profile,&req.stem_id,&model_hash).unwrap();
    let output=job.join("result");
    let mut w=ProcessWorker{executable:PathBuf::from(env!("CARGO_BIN_EXE_vf-specialist-fixture")),output_dir:output.clone(),runtime_dir:job.clone(),max_duration:Duration::from_secs(5),model_terms_accepted:true,test_seconds:None};
    let result=specialist_dispatch::execute(&mut q,req,&mut w,&output,Arc::new(AtomicBool::new(false))).unwrap();
    assert_eq!(result.state,State::Ready);assert_eq!(result.candidates.len(),2);
    drop(q);assert_eq!(specialist_durable_queue::Queue::open(&job).unwrap().jobs()[0]["state"],"ready");
}
#[test]
fn persistent_queue_cancels_running_fixture_process(){
    use specialist_adapter::{ProcessWorker,Request,State};
    let job=fixture(b"block");fs::write(job.join("SYNTHETIC-VF-TEST-ONLY"),b"x").unwrap();
    let req=Request{id:"job-1".into(),song_id:"song-1".into(),profile:"guitar-v1".into(),stem_id:"guitar".into(),
        checkpoint:job.join("model.safetensors"),profile_yaml:job.join("profile.yaml"),input_mp3:job.join("input.mp3")};
    let model_hash:String=Sha256::digest(b"block").iter().map(|b|format!("{b:02x}")).collect();
    let mut q=specialist_durable_queue::Queue::open(&job).unwrap();
    q.enqueue(&req.id,&req.song_id,&req.profile,&req.stem_id,&model_hash).unwrap();
    let output=job.join("result");let cancel_file=job.join("cancel.request");
    let mut w=ProcessWorker{executable:PathBuf::from(env!("CARGO_BIN_EXE_vf-specialist-fixture")),output_dir:output.clone(),runtime_dir:job.clone(),max_duration:Duration::from_secs(5),model_terms_accepted:true,test_seconds:None};
    let canceller=std::thread::spawn(move||{std::thread::sleep(Duration::from_millis(500));fs::write(cancel_file,b"stop").unwrap();});
    let result=specialist_dispatch::execute(&mut q,req,&mut w,&output,Arc::new(AtomicBool::new(false))).unwrap();canceller.join().unwrap();
    assert_eq!(result.state,State::Cancelled);assert!(result.candidates.is_empty());assert!(!output.exists());
    drop(q);assert_eq!(specialist_durable_queue::Queue::open(&job).unwrap().jobs()[0]["state"],"cancelled");
}
