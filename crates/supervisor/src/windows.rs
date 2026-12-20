//! Windows-only isolation. All child-side handles are allowlisted before resume.
use anyhow::{ensure, Context, Result};
use std::{
    ffi::{c_void, OsStr},
    fs::File,
    io,
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    sync::Arc,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, Isolation::*, *},
    Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ},
    System::{JobObjects::*, Pipes::CreatePipe, Threading::*},
};

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}
fn ok(v: i32) -> Result<()> {
    if v == 0 {
        Err(io::Error::last_os_error().into())
    } else {
        Ok(())
    }
}
fn status(v: u32) -> Result<()> {
    if v != 0 {
        Err(io::Error::from_raw_os_error(v as i32).into())
    } else {
        Ok(())
    }
}
struct Memory(*mut c_void);
impl Drop for Memory {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// Permission applies only to a fresh disposable directory or file, never its parent.
fn allow_rx(path: &Path, sid: PSID) -> Result<()> {
    let name = wide(path);
    unsafe {
        let (mut acl, mut desc, mut revised) = (null_mut(), null_mut(), null_mut());
        status(GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut acl,
            null_mut(),
            &mut desc,
        ))?;
        let _security = Memory(desc);
        ensure!(!acl.is_null(), "missing DACL");
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
            grfAccessMode: GRANT_ACCESS,
            Trustee: TRUSTEE_W {
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                ptstrName: sid.cast(),
                ..Default::default()
            },
            ..Default::default()
        };
        status(SetEntriesInAclW(1, &entry, acl, &mut revised))?;
        let _updated = Memory(revised.cast());
        status(SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            revised,
            null_mut(),
        ))
    }
}
struct Container(Vec<u16>);
impl Drop for Container {
    fn drop(&mut self) {
        unsafe {
            DeleteAppContainerProfile(self.0.as_ptr());
        }
    }
}
struct Sid(PSID);
impl Drop for Sid {
    fn drop(&mut self) {
        unsafe {
            FreeSid(self.0);
        }
    }
}
struct Attributes(Vec<usize>);
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast());
        }
    }
}
fn pipe() -> Result<(File, File)> {
    let (mut r, mut w) = (null_mut(), null_mut());
    unsafe {
        ok(CreatePipe(&mut r, &mut w, null(), 0))?;
        Ok((File::from_raw_handle(r), File::from_raw_handle(w)))
    }
}
#[derive(Clone)]
pub struct Kill(Arc<OwnedHandle>);
impl Kill {
    pub fn stop(&self) {
        unsafe {
            TerminateJobObject(self.0.as_raw_handle(), 1);
        }
    }
}
pub struct Sandbox {
    pub stdin: File,
    pub stdout: File,
    pub kill: Kill,
    process: OwnedHandle,
    _temp: tempfile::TempDir,
    _container: Container,
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        self.kill.stop();
        unsafe {
            WaitForSingleObject(self.process.as_raw_handle(), 1500);
        }
    }
}
impl Sandbox {
    pub fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }
    pub fn launch(image: &[u8]) -> Result<Self> {
        let dir = tempfile::Builder::new().prefix("dj2-").tempdir()?;
        let exe = dir.path().join("worker.exe");
        std::fs::write(&exe, image)?;
        let name = wide(format!(
            "Doujiao2.Worker.{}",
            hex::encode(rand::random::<[u8; 12]>())
        ));
        let mut ptr = null_mut();
        // No capabilities: no implicit internet, LAN, clipboard or user-directory grant.
        unsafe {
            let hr = CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null(),
                0,
                &mut ptr,
            );
            ensure!(hr >= 0, "AppContainer profile HRESULT 0x{:08x}", hr);
            let container = Container(name);
            let sid = Sid(ptr);
            allow_rx(dir.path(), sid.0).context("container directory ACL")?;
            allow_rx(&exe, sid.0).context("container executable ACL")?;
            let (input, stdin) = pipe()?;
            let (stdout, output) = pipe()?;
            let handles = [input.as_raw_handle(), output.as_raw_handle()];
            for h in handles {
                ok(SetHandleInformation(
                    h,
                    HANDLE_FLAG_INHERIT,
                    HANDLE_FLAG_INHERIT,
                ))?;
            }
            let caps = SECURITY_CAPABILITIES {
                AppContainerSid: sid.0,
                ..Default::default()
            };
            let mut bytes = 0;
            InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut bytes);
            ensure!(bytes > 0, "cannot size attribute list");
            let mut list = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            let attributes = list.as_mut_ptr().cast();
            ok(InitializeProcThreadAttributeList(
                attributes, 2, 0, &mut bytes,
            ))?;
            let _attrs = Attributes(list);
            ok(UpdateProcThreadAttribute(
                attributes,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                size_of_val(&handles),
                null_mut(),
                null(),
            ))?;
            ok(UpdateProcThreadAttribute(
                attributes,
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                (&raw const caps).cast(),
                size_of_val(&caps),
                null_mut(),
                null(),
            ))?;
            let raw_job = CreateJobObjectW(null(), null());
            ensure!(!raw_job.is_null(), "cannot create job");
            let kill = Kill(Arc::new(OwnedHandle::from_raw_handle(raw_job)));
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            limits.BasicLimitInformation.ActiveProcessLimit = 1;
            limits.ProcessMemoryLimit = 384 * 1024 * 1024;
            ok(SetInformationJobObject(
                raw_job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            ))?;
            let mut si = STARTUPINFOEXW::default();
            si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            si.lpAttributeList = attributes;
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            si.StartupInfo.hStdInput = handles[0];
            si.StartupInfo.hStdOutput = handles[1];
            si.StartupInfo.hStdError = null_mut();
            let root = std::env::var("SystemRoot")?;
            // Windows resolves Packages from LOCALAPPDATA during AppContainer process creation.
            let local = std::env::var("LOCALAPPDATA").context("missing LOCALAPPDATA")?;
            let environment = wide(format!(
                "LOCALAPPDATA={local}\0SystemRoot={root}\0WINDIR={root}\0"
            ));
            let mut proc = PROCESS_INFORMATION::default();
            let mut cmd = wide("worker.exe");
            ok(CreateProcessW(
                wide(&exe).as_ptr(),
                cmd.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_SUSPENDED
                    | CREATE_UNICODE_ENVIRONMENT
                    | CREATE_NO_WINDOW
                    | EXTENDED_STARTUPINFO_PRESENT,
                environment.as_ptr().cast(),
                wide(dir.path()).as_ptr(),
                &si.StartupInfo,
                &mut proc,
            ))
            .context("AppContainer launch")?;
            let process = OwnedHandle::from_raw_handle(proc.hProcess);
            let _thread = OwnedHandle::from_raw_handle(proc.hThread);
            let result = (|| -> Result<()> {
                ok(AssignProcessToJobObject(raw_job, proc.hProcess)).context("job assignment")?;
                let mut token = null_mut();
                ok(OpenProcessToken(proc.hProcess, TOKEN_QUERY, &mut token))?;
                let _token = OwnedHandle::from_raw_handle(token);
                let (mut actual, mut len) = (0u32, 0u32);
                ok(GetTokenInformation(
                    token,
                    TokenIsAppContainer,
                    (&raw mut actual).cast(),
                    4,
                    &mut len,
                ))?;
                ensure!(actual == 1, "worker not sandboxed");
                ensure!(ResumeThread(proc.hThread) == 1, "failed to resume worker");
                Ok(())
            })();
            if let Err(err) = result {
                TerminateProcess(proc.hProcess, 1);
                return Err(err);
            }
            Ok(Self {
                stdin,
                stdout,
                kill,
                process,
                _temp: dir,
                _container: container,
            })
        }
    }
}
