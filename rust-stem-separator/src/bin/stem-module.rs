//! Small, model-free CLI for host applications and prospective users.

use rust_stem_separator::profiles;

fn main() {
    let mut args = std::env::args_os();
    let _program = args.next();
    let command = args.next();
    if command.as_deref() == Some(std::ffi::OsStr::new("profiles")) && args.next().is_none() {
        println!("{}", profiles::capabilities_json());
    } else {
        eprintln!("usage: stem-module profiles");
        std::process::exit(2);
    }
}
