use std::{env,fs,thread,time::Duration};
fn main(){fs::write(env::var("VF_TEST_PID_FILE").unwrap(),std::process::id().to_string()).unwrap();thread::sleep(Duration::from_secs(60));}
