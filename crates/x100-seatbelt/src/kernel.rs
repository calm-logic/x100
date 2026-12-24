use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd};

const PROC_UID_ONLY: u32 = 4;
const PROC_PIDUNIQIDENTIFIERINFO: c_int = 17;
const SANDBOX_FILTER_PATH: c_int = 1;
const SANDBOX_CHECK_NO_REPORT: c_int = 0x4000_0000;
const TASK_BOOTSTRAP_PORT: c_int = 4;
const NO_PORT: u32 = 0;
const EVERY_EXCEPTION: u32 = 0x3ffe;
const EXCEPTION_DEFAULT: c_int = 1;
const THREAD_STATE_NONE: c_int = 5;
const TIOCNOTTY: libc::c_ulong = 0x2000_7471;
const REGISTERED_PORTS: usize = 3;
const READ: &CStr = c"file-read-data";

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AuditToken {
    val: [u32; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct UniqueInfo {
    uuid: [u8; 16],
    unique: u64,
    parent_unique: u64,
    version: i32,
    parent_version: i32,
    reserved: [u64; 2],
}

unsafe extern "C" {
    fn sandbox_check_by_audit_token(
        token: AuditToken,
        operation: *const c_char,
        filter: c_int,
        ...
    ) -> c_int;
    fn proc_signal_with_audittoken(token: *mut AuditToken, signal: c_int) -> c_int;
    static mach_task_self_: u32;
    fn task_set_special_port(task: u32, which: c_int, port: u32) -> c_int;
    fn mach_ports_register(task: u32, ports: *const u32, count: u32) -> c_int;
    fn task_set_exception_ports(
        task: u32,
        mask: u32,
        port: u32,
        behavior: c_int,
        flavor: c_int,
    ) -> c_int;
}

pub(crate) struct Identity {
    pub unique: u64,
    pub version: i32,
}

fn token(pid: i32, version: i32) -> AuditToken {
    let mut token = AuditToken::default();
    token.val[5] = pid.cast_unsigned();
    token.val[7] = version.cast_unsigned();
    token
}

pub(crate) fn pids() -> io::Result<Vec<i32>> {
    let uid = unsafe { libc::geteuid() };
    let mut room = 4096;
    loop {
        let mut pids = vec![0i32; room];
        let bytes = c_int::try_from(size_of_val(pids.as_slice())).expect("a list of pids");
        let used = unsafe {
            libc::proc_listpids(
                PROC_UID_ONLY,
                uid,
                pids.as_mut_ptr().cast::<c_void>(),
                bytes,
            )
        };
        if used <= 0 {
            return Err(io::Error::last_os_error());
        }
        if used < bytes {
            pids.truncate(used.cast_unsigned() as usize / size_of::<i32>());
            pids.retain(|p| *p > 0);
            return Ok(pids);
        }
        room *= 2;
    }
}

fn info<T: Copy>(pid: i32, flavor: c_int, mut into: T) -> Option<T> {
    let size = c_int::try_from(size_of::<T>()).expect("a small record");
    let got = unsafe { libc::proc_pidinfo(pid, flavor, 0, (&raw mut into).cast::<c_void>(), size) };
    (got == size).then_some(into)
}

pub(crate) fn identity(pid: i32) -> Option<Identity> {
    info(pid, PROC_PIDUNIQIDENTIFIERINFO, UniqueInfo::default()).map(|i| Identity {
        unique: i.unique,
        version: i.version,
    })
}

pub(crate) fn name(pid: i32) -> Option<String> {
    let empty: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let found = info(pid, libc::PROC_PIDTBSDINFO, empty)?;
    let name: Vec<u8> = found
        .pbi_comm
        .iter()
        .map(|c| c.to_ne_bytes()[0])
        .take_while(|c| *c != 0)
        .collect();
    Some(String::from_utf8_lossy(&name).into_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Allowed,
    Refused,
    Unknown,
}

pub(crate) fn verdict(pid: i32, version: i32, read: Option<&CString>) -> Verdict {
    let token = token(pid, version);
    let verdict = match read {
        Some(path) => unsafe {
            sandbox_check_by_audit_token(
                token,
                READ.as_ptr(),
                SANDBOX_FILTER_PATH | SANDBOX_CHECK_NO_REPORT,
                path.as_ptr(),
            )
        },
        None => unsafe {
            sandbox_check_by_audit_token(token, std::ptr::null(), SANDBOX_CHECK_NO_REPORT)
        },
    };
    match verdict {
        0 => Verdict::Allowed,
        1 => Verdict::Refused,
        _ => Verdict::Unknown,
    }
}

pub(crate) fn signal(pid: i32, version: i32, signal: i32) -> io::Result<()> {
    let mut token = token(pid, version);
    match unsafe { proc_signal_with_audittoken(&raw mut token, signal) } {
        0 => Ok(()),
        -1 => Err(io::Error::last_os_error()),
        code => Err(io::Error::from_raw_os_error(code)),
    }
}

pub(crate) fn leave_system_ports() -> io::Result<()> {
    let none = [NO_PORT; REGISTERED_PORTS];
    let count = u32::try_from(none.len()).expect("three ports");
    let results = unsafe {
        [
            mach_ports_register(mach_task_self_, none.as_ptr(), count),
            task_set_special_port(mach_task_self_, TASK_BOOTSTRAP_PORT, NO_PORT),
            task_set_exception_ports(
                mach_task_self_,
                EVERY_EXCEPTION,
                NO_PORT,
                EXCEPTION_DEFAULT,
                THREAD_STATE_NONE,
            ),
        ]
    };
    match results.into_iter().find(|code| *code != 0) {
        None => Ok(()),
        Some(code) => Err(io::Error::other(format!("the kernel answered {code}"))),
    }
}

pub(crate) fn leave_terminal(terminal: BorrowedFd) -> io::Result<()> {
    match unsafe { libc::ioctl(terminal.as_raw_fd(), TIOCNOTTY) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}
