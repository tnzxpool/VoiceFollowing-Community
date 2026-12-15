use std::{env,path::Path,time::{Duration,Instant}};
use vf_pcm_rs::Pool;
fn main()->Result<(),Box<dyn std::error::Error>>{
 let mut args=env::args().skip(1);let root=args.next().ok_or("root")?;let file=args.next().ok_or("file")?;let mode=args.next().ok_or("mode")?;let here=env::current_exe()?.parent().ok_or("dir")?.to_path_buf();
 let mut pool=Pool::new(Path::new(&root),&here.join("vf-staller.exe"),&here.join("vf-pcm-helper.exe"))?;
 pool.activate("test",Path::new(&file),0)?;if mode=="kill"{std::thread::sleep(Duration::from_secs(60));return Ok(())}
 if mode=="cancel"{let handle=pool.cancel_handle("test")?;std::thread::spawn(move||{std::thread::sleep(Duration::from_millis(200));handle.cancel()});}
 let start=Instant::now();let e=pool.read("test",Duration::from_secs(2)).err().ok_or("unexpected result")?;
 println!("error={:?} elapsed_ms={} active={}",e.kind(),start.elapsed().as_millis(),pool.active_count());if e.kind()!=if mode=="cancel" {std::io::ErrorKind::Interrupted} else {std::io::ErrorKind::TimedOut} || pool.active_count()!=0{return Err("timeout failed".into())}Ok(())
}

