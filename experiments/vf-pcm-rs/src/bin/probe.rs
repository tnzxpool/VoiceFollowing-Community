use std::{env,path::Path,process::{Command,Stdio},time::{Instant,Duration}};
use vf_pcm_rs::{Pool,RATE};
fn reference(ffmpeg:&Path,track:&Path,frame:u64)->Result<Vec<u8>,Box<dyn std::error::Error>> {
 let out=Command::new(ffmpeg).args(["-nostdin","-v","error","-threads","1","-i"]).arg(track).arg("-ss").arg(format!("{:.12}",frame as f64/RATE as f64)).args(["-t","1","-ac","2","-ar","44100","-f","f32le","pipe:1"]).stdin(Stdio::null()).output()?;
 if !out.status.success(){return Err("reference failed".into())} Ok(out.stdout)
}
fn main()->Result<(),Box<dyn std::error::Error>> {
 let args:Vec<String>=env::args().collect(); if args.len()!=3{return Err("root ffmpeg".into())}
 let root=Path::new(&args[1]);let ffmpeg=Path::new(&args[2]);let frame=98*RATE+17;
 let helper=std::env::current_exe()?.with_file_name("vf-pcm-helper.exe");let mut pool=Pool::new(root,ffmpeg,&helper)?; let names=["bass","brass","back-vocal"];
 let ids=["bass","brass","back_vocal"]; let t=Instant::now();
 for (id,name) in ids.iter().zip(names) {pool.activate(id,&root.join(format!("{name}.mp3")),frame)?}
 for (id,name) in ids.iter().zip(names) {let block=pool.read(id,Duration::from_secs(5))?;let equal=block.data==reference(ffmpeg,&root.join(format!("{name}.mp3")),frame)?;println!("id={id} start={} frames={} equal={equal}",block.start,block.frames);if !equal{return Err("sample mismatch".into())}}
 let next=120*RATE+31;pool.seek("bass",next)?;let block=pool.read("bass",Duration::from_secs(5))?;let equal=block.data==reference(ffmpeg,&root.join("bass.mp3"),next)?;println!("seek={} equal={equal}",block.start);if !equal{return Err("seek mismatch".into())}
 for id in ids {pool.deactivate(id);} println!("active_after={} elapsed_ms={}",pool.active_count(),t.elapsed().as_millis());Ok(())
}

