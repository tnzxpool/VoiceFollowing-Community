//! Conservative memory admission, not a process-wide memory cap.
use std::{io,mem::size_of};
#[repr(C)] struct Status {size:u32,load:u32,total:u64,available:u64,page:u64,page_available:u64,virtual_total:u64,virtual_available:u64,extended:u64}
#[link(name="kernel32")] extern "system" {fn GlobalMemoryStatusEx(status:*mut Status)->i32;}
pub fn available()->io::Result<u64>{let mut s=Status{size:size_of::<Status>() as u32,load:0,total:0,available:0,page:0,page_available:0,virtual_total:0,virtual_available:0,extended:0};unsafe{if GlobalMemoryStatusEx(&mut s)==0{return Err(io::Error::last_os_error())}}Ok(s.available)}
