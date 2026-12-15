//! Synthetic specialist fixture: emits no audio and invokes no model.
use sha2::{Digest,Sha256};
use std::{env,fs,path::Path,time::Duration};
fn hash(path: &Path) -> String { Sha256::digest(fs::read(path).unwrap()).iter().map(|b|format!("{b:02x}")).collect() }
fn main() {
    let args:Vec<_>=env::args_os().collect(); assert_eq!(args.len(),6);
    let input=Path::new(&args[1]);let model=Path::new(&args[2]);let profile=Path::new(&args[3]);let out=Path::new(&args[4]);
    let mode=fs::read(model).unwrap();
    if mode==b"block" { std::thread::sleep(Duration::from_secs(30)); }
    fs::create_dir(out).unwrap();
    let one=out.join("guitar.mp3");let two=out.join("other-after-guitar.mp3");
    fs::write(&one,b"fixture guitar").unwrap();fs::write(&two,b"fixture residual").unwrap();
    let receipt=serde_json::json!({"schema":"stem-specialist-receipt-v1","status":"succeeded","format":"mp3","stemId":"guitar",
        "input":input,"inputSha256":hash(input),"model":model,"modelSha256":hash(model),"profile":profile,"profileSha256":hash(profile),
        "outputs":[{"stemId":"guitar","path":one,"sha256":if mode==b"corrupt" {"0".repeat(64)}else{hash(&one)}},
                   {"stemId":"other-after-guitar","path":two,"sha256":hash(&two)}]});
    fs::write(out.join("receipt.json"),serde_json::to_vec(&receipt).unwrap()).unwrap();
}
