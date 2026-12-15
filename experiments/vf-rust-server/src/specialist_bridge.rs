//! Compose receipt verification with explicit staging. The caller publishes
//! approved media and the catalog only after the staging step succeeds.
use std::{fs::File,io::{self, Read},path::Path};
use sha2::{Digest,Sha256};
use vf_specialist_import::{stage_accepted,ExpectedJob};
use crate::specialist_adapter::{parse_specialist_receipt,Request};

fn digest_file(path:&Path)->Result<String,String>{
    let mut f=File::open(path).map_err(|e|e.to_string())?;let mut d=Sha256::new();let mut b=[0u8;65536];
    loop {let n=f.read(&mut b).map_err(|e|e.to_string())?;if n==0{break}d.update(&b[..n]);}
    Ok(d.finalize().iter().map(|b|format!("{b:02x}")).collect())
}

/// Staging is user-approved, never an implicit acceptance of every output.
pub fn stage_verified(req:&Request, result_dir:&Path, staging_root:&Path,
    operation_id:&str, accepted:&[String])->Result<serde_json::Value,String>{
    let receipt_path=result_dir.join("receipt.json");
    let metadata=std::fs::symlink_metadata(&receipt_path).map_err(|e|e.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len()>128*1024 {
        return Err("invalid receipt".into());
    }
    let mut f=File::open(&receipt_path).map_err(|e|e.to_string())?;
    let mut data=Vec::new();io::Read::by_ref(&mut f).take(128*1024+1).read_to_end(&mut data).map_err(|e|e.to_string())?;
    if data.len()>128*1024{return Err("receipt too large".into());}
    let receipt=serde_json::from_slice(&data).map_err(|_|"invalid receipt JSON")?;
    parse_specialist_receipt(req,result_dir,&receipt)?;
    let input=digest_file(&req.input_mp3)?;let model=digest_file(&req.checkpoint)?;let profile=digest_file(&req.profile_yaml)?;
    let expected=ExpectedJob{stem_id:&req.stem_id,input_sha256:&input,model_sha256:&model,profile_sha256:&profile};
    stage_accepted(&receipt_path,result_dir,staging_root,operation_id,accepted,&expected).map_err(|e|e.to_string())
}

#[cfg(test)]
mod tests{
    use super::*; use std::{fs,path::PathBuf,time::{SystemTime,UNIX_EPOCH}};
    #[test]
    fn receipt_and_explicit_selection_stage_only_approved_output(){
        let parent=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();
        let id=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();let root=parent.join(format!("specialist-bridge-{id}"));
        fs::create_dir(&root).unwrap();let result=root.join("result");let stage=root.join("stage");fs::create_dir(&result).unwrap();fs::create_dir(&stage).unwrap();
        let input=root.join("input.mp3");let model=root.join("model.safetensors");let profile=root.join("profile.yaml");
        fs::write(&input,b"input").unwrap();fs::write(&model,b"model").unwrap();fs::write(&profile,b"profile").unwrap();
        let one=result.join("guitar.mp3");let two=result.join("other-after-guitar.mp3");fs::write(&one,b"guitar").unwrap();fs::write(&two,b"residual").unwrap();
        let req=Request{id:"job-1".into(),song_id:"song-1".into(),profile:"guitar-v1".into(),stem_id:"guitar".into(),checkpoint:model.clone(),profile_yaml:profile.clone(),input_mp3:input.clone()};
        let receipt=serde_json::json!({"schema":"stem-specialist-receipt-v1","status":"succeeded","format":"mp3","stemId":"guitar",
            "input":input,"inputSha256":digest_file(&input).unwrap(),"model":model,"modelSha256":digest_file(&model).unwrap(),
            "profile":profile,"profileSha256":digest_file(&profile).unwrap(),"outputs":[
                {"stemId":"guitar","path":one,"sha256":digest_file(&one).unwrap()},
                {"stemId":"other-after-guitar","path":two,"sha256":digest_file(&two).unwrap()}]});
        fs::write(result.join("receipt.json"),serde_json::to_vec(&receipt).unwrap()).unwrap();
        let op="aabb2233445566778899aabbccddeeff";
        let manifest=stage_verified(&req,&result,&stage,op,&["guitar".into()]).unwrap();
        assert_eq!(manifest["tracks"].as_array().unwrap().len(),1);assert_eq!(manifest["tracks"][0]["label"],"guitar");
        assert!(stage_verified(&req,&result,&stage,op,&["guitar".into()]).is_err());
        assert_eq!(fs::read(&input).unwrap(),b"input");assert_eq!(fs::read(&one).unwrap(),b"guitar");
    }
}
