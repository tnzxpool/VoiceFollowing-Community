//! Waits for parent approval before spawning the decoder. A closed stdin means
//! the parent died before assigning this helper to its kill-on-close job.
use std::{io::{self,BufRead},process::{Command,Stdio}};
#[cfg(windows)] use std::os::windows::process::CommandExt;
fn main(){
 let mut line=String::new();if io::stdin().lock().read_line(&mut line).is_err()||line!="GO\n" {std::process::exit(2)}
 let mut args=std::env::args_os().skip(1);let Some(exe)=args.next() else {std::process::exit(2)};
 let mut command=Command::new(exe);command.args(args).stdin(Stdio::null()).stdout(Stdio::inherit()).stderr(Stdio::null());
 #[cfg(windows)] command.creation_flags(0x08000000);
 let code=command.status().ok().and_then(|s|s.code()).unwrap_or(1);std::process::exit(code)
}
