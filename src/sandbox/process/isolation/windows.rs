//! Windows 10+ launcher. Supply the AppContainer SID, an explicit handle
//! allowlist and the configured job at creation, before the child can run.
//! The trusted installer must place the CLI where an AppContainer can
//! execute it. This code never changes file ACLs or registers a profile.
use super::{Pipes, Process, Result};
use std::{
    fs::File,
    io,
    mem::{size_of, size_of_val, zeroed},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, PSID},
    Security::{
        FreeSid, GetTokenInformation, Isolation::DeriveAppContainerSidFromAppContainerName,
        TokenIsAppContainer, SECURITY_CAPABILITIES, TOKEN_QUERY,
    },
    System::{JobObjects::*, Pipes::CreatePipe, Threading::*},
};

pub const PROFILE: &str = "windows-appcontainer-job-v2";
fn check(ok: i32) -> Result<()> {
    if ok == 0 {
        Err(format!(
            "isolated Windows process: {}",
            io::Error::last_os_error()
        ))
    } else {
        Ok(())
    }
}
fn raw(h: &impl AsRawHandle) -> HANDLE {
    h.as_raw_handle() as HANDLE
}
fn wide(path: &Path) -> Result<Vec<u16>> {
    let mut s: Vec<_> = path.as_os_str().encode_wide().collect();
    if s.is_empty() || s.contains(&0) || s.contains(&(b'"' as u16)) {
        return Err("invalid worker path".into());
    }
    s.push(0);
    Ok(s)
}
fn pipe() -> Result<(File, File)> {
    let (mut r, mut w) = (0, 0);
    // SAFETY: CreatePipe returns two newly owned synchronous handles.
    unsafe {
        check(CreatePipe(&mut r, &mut w, null(), 0))?;
        Ok((File::from_raw_handle(r as _), File::from_raw_handle(w as _)))
    }
}
struct Sid(PSID);
impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: this is exclusively the SID obtained below.
        unsafe {
            FreeSid(self.0);
        }
    }
}
struct Attributes(Vec<usize>);
impl Attributes {
    fn new() -> Result<Self> {
        let mut bytes = 0;
        // SAFETY: the first call queries the required byte count and the
        // second initializes exactly that many bytes in word-aligned storage.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 3, 0, &mut bytes);
            if bytes == 0 || bytes > 1 << 20 {
                return Err("invalid worker attribute size".into());
            }
            let mut data = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            check(InitializeProcThreadAttributeList(
                data.as_mut_ptr().cast(),
                3,
                0,
                &mut bytes,
            ))?;
            Ok(Self(data))
        }
    }
    // The caller must retain value and all its pointees until the process
    // is created and the list has been destroyed.
    unsafe fn insert<T>(&mut self, key: u32, value: &T) -> Result<()> {
        unsafe {
            check(UpdateProcThreadAttribute(
                self.0.as_mut_ptr().cast(),
                0,
                key as usize,
                std::ptr::from_ref(value).cast(),
                size_of_val(value),
                null_mut(),
                null(),
            ))
        }
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: destruction precedes releasing the backing Vec.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) }
    }
}

pub(in crate::sandbox::process) struct Container {
    job: OwnedHandle,
    child: OwnedHandle,
}
impl Drop for Container {
    fn drop(&mut self) {
        // SAFETY: both handles are live for this operation. Kill-on-close
        // also covers a host process that terminates without running Drop.
        unsafe {
            if TerminateJobObject(raw(&self.job), 1) == 0 {
                TerminateProcess(raw(&self.child), 1);
            }
            WaitForSingleObject(raw(&self.child), INFINITE);
        }
    }
}

pub(super) fn launch(path: &Path, memory: u64) -> Result<Pipes> {
    let exe = wide(path)?;
    let dir = wide(path.parent().ok_or("missing worker directory")?)?;
    let mut cmd: Vec<u16> = format!("ink.exe sandbox worker --stdio --isolated {memory}\0")
        .encode_utf16()
        .collect();
    let (reader, input) = pipe()?;
    let (output, writer) = pipe()?;
    let errors = File::options()
        .write(true)
        .open("NUL")
        .map_err(|e| e.to_string())?;
    let handles = [raw(&reader), raw(&writer), raw(&errors)];
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let id: Vec<u16> = format!("Ink.Worker.{:032x}\0", u128::from_le_bytes(nonce))
        .encode_utf16()
        .collect();
    let env = [0u16; 2];
    // SAFETY: all handles, addresses, SID, attribute values, wide strings
    // and their backing buffers live through CreateProcessW. Only stdio
    // handles are inheritable and only those handles are in the list.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job == 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        let job = OwnedHandle::from_raw_handle(job as _);
        let mut lim: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        lim.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_PROCESS_MEMORY
            | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        lim.BasicLimitInformation.ActiveProcessLimit = 1;
        lim.ProcessMemoryLimit =
            usize::try_from(memory).map_err(|_| "worker memory out of range")?;
        check(SetInformationJobObject(
            raw(&job),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&lim).cast(),
            size_of_val(&lim) as u32,
        ))?;
        let mut ptr = null_mut();
        if DeriveAppContainerSidFromAppContainerName(id.as_ptr(), &mut ptr) != 0 || ptr.is_null() {
            return Err("cannot derive private AppContainer identity".into());
        }
        let sid = Sid(ptr);
        let mut caps: SECURITY_CAPABILITIES = zeroed();
        caps.AppContainerSid = sid.0;
        let jobs = [raw(&job)];
        let mut attrs = Attributes::new()?;
        attrs.insert(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &caps)?;
        attrs.insert(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
        for h in handles {
            check(SetHandleInformation(
                h,
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            ))?;
        }
        attrs.insert(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
        let mut start: STARTUPINFOEXW = zeroed();
        start.StartupInfo.cb = size_of_val(&start) as u32;
        start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        start.StartupInfo.hStdInput = handles[0];
        start.StartupInfo.hStdOutput = handles[1];
        start.StartupInfo.hStdError = handles[2];
        start.lpAttributeList = attrs.0.as_mut_ptr().cast();
        let mut info: PROCESS_INFORMATION = zeroed();
        check(CreateProcessW(
            exe.as_ptr(),
            cmd.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
            env.as_ptr().cast(),
            dir.as_ptr(),
            &start.StartupInfo,
            &mut info,
        ))?;
        let container = Container {
            job,
            child: OwnedHandle::from_raw_handle(info.hProcess as _),
        };
        drop(OwnedHandle::from_raw_handle(info.hThread as _));
        drop(attrs);
        drop((reader, writer, errors));
        let mut member = 0;
        check(IsProcessInJob(
            raw(&container.child),
            raw(&container.job),
            &mut member,
        ))?;
        if member == 0 {
            return Err("worker job not installed".into());
        }
        Ok((
            Process::Container { _guard: container },
            Box::new(input),
            Box::new(output),
        ))
    }
}

pub(super) fn enter(_: u64) -> Result<()> {
    // SAFETY: query the current token into a DWORD. Reject a normal desktop
    // token before reading any IPC, even if invoked directly from a shell.
    unsafe {
        let process = GetCurrentProcess();
        let mut token = 0;
        check(OpenProcessToken(process, TOKEN_QUERY, &mut token))?;
        let token = OwnedHandle::from_raw_handle(token as _);
        let mut yes = 0u32;
        let mut size = 0;
        check(GetTokenInformation(
            raw(&token),
            TokenIsAppContainer,
            std::ptr::from_mut(&mut yes).cast(),
            4,
            &mut size,
        ))?;
        let mut job = 0;
        check(IsProcessInJob(process, 0, &mut job))?;
        if size != 4 || yes != 1 || job == 0 {
            return Err("missing AppContainer job".into());
        }
    }
    Ok(())
}
