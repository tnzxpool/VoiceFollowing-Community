//! Windows kill-on-close Job. Each decoder has a separate job.
#[cfg(windows)]
mod platform {
 use std::{ffi::c_void, io, mem::{size_of,zeroed}, os::windows::io::AsRawHandle, process::Child, thread, time::{Duration,Instant}};
 type Handle=*mut c_void;
 #[repr(C)] struct Basic { p:i64,j:i64,flags:u32,min:usize,max:usize,limit:u32,affinity:usize,priority:u32,scheduling:u32 }
 #[repr(C)] struct IoCounters { values:[u64;6] }
 #[repr(C)] struct Extended { basic:Basic,io:IoCounters,process:usize,job:usize,peak_process:usize,peak_job:usize }
 #[repr(C)] struct Accounting { user:i64,kernel:i64,period_user:i64,period_kernel:i64,faults:u32,total:u32,active:u32,terminated:u32 }
 #[link(name="kernel32")]
 extern "system" {
  fn CreateJobObjectW(attributes:*mut c_void,name:*const u16)->Handle;
  fn SetInformationJobObject(job:Handle,class:i32,info:*const c_void,len:u32)->i32;
  fn AssignProcessToJobObject(job:Handle,process:Handle)->i32;
  fn TerminateJobObject(job:Handle,code:u32)->i32;
  fn QueryInformationJobObject(job:Handle,class:i32,info:*mut c_void,len:u32,ret:*mut u32)->i32;
  fn CloseHandle(handle:Handle)->i32;
 }
 pub struct Job(usize);
 impl Job {
  pub fn new()->io::Result<Self>{unsafe{let h=CreateJobObjectW(std::ptr::null_mut(),std::ptr::null());if h.is_null(){return Err(io::Error::last_os_error())}let job=Self(h as usize);let mut info:Extended=zeroed();info.basic.flags=0x2000;if SetInformationJobObject(h,9,&info as *const _ as *const c_void,size_of::<Extended>() as u32)==0{return Err(io::Error::last_os_error())}Ok(job)}}
  pub fn assign(&self,child:&Child)->io::Result<()>{unsafe{if AssignProcessToJobObject(self.0 as Handle,child.as_raw_handle() as Handle)==0{return Err(io::Error::last_os_error())}}Ok(())}
  pub fn terminate_and_wait(&self,timeout:Duration)->io::Result<()> {unsafe{if TerminateJobObject(self.0 as Handle,1)==0{return Err(io::Error::last_os_error())}let deadline=Instant::now()+timeout;loop{let mut info:Accounting=zeroed();if QueryInformationJobObject(self.0 as Handle,1,&mut info as *mut _ as *mut c_void,size_of::<Accounting>() as u32,std::ptr::null_mut())==0{return Err(io::Error::last_os_error())}if info.active==0{return Ok(())}if Instant::now()>=deadline{return Err(io::Error::new(io::ErrorKind::TimedOut,"decoder processes did not stop"))}thread::sleep(Duration::from_millis(20));}}}
 }
 impl Drop for Job {fn drop(&mut self){unsafe{CloseHandle(self.0 as Handle);}}}
}
#[cfg(windows)] pub use platform::Job;

