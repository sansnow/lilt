//! Windows equivalents of the Unix socket and child process group used by Lilt.
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    process::Child,
    ptr, thread,
    time::Duration,
};
use windows_sys::Win32::{
    Storage::FileSystem::SECURITY_IDENTIFICATION,
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Pipes::PeekNamedPipe,
    },
};

pub fn open_pipe(path: &Path) -> io::Result<File> {
    // Do not give a pipe server the ability to impersonate the player.
    OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(path)
}

pub fn readable(pipe: &impl AsRawHandle) -> io::Result<bool> {
    let mut available = 0;
    // SAFETY: the caller owns a live handle and the only output is a local DWORD.
    let ok = unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            &mut available,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(available != 0)
}

// A blocking ReadFile on a synchronous Windows pipe can stall writes even on a
// duplicate handle. There is only one reader, so test for data first.
pub struct Reader(pub File);
impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while !readable(&self.0)? {
            thread::sleep(Duration::from_millis(16));
        }
        self.0.read(buf)
    }
}

// The last job handle closing stops mpv or a cancelled yt-dlp and its FFmpeg
// children. This also works if the terminal is closed without quitting Lilt.
pub fn child_job(child: &mut Child) -> io::Result<OwnedHandle> {
    let result = make_job(child);
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn make_job(child: &Child) -> io::Result<OwnedHandle> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: CreateJobObjectW returns a fresh owned handle or null. Both
    // handles and the stack-allocated info struct outlive the Win32 calls.
    unsafe {
        let handle = CreateJobObjectW(ptr::null(), ptr::null());
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(handle);
        if SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            ptr::from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(handle, child.as_raw_handle()) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
}
