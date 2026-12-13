use std::fs::{File, OpenOptions};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

pub struct HostsLock {
    _file: File,
}

impl HostsLock {
    pub fn acquire(hosts_path: &Path) -> Result<Self, String> {
        let lock_path = lock_path(hosts_path);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .map_err(|e| format!("cannot open hosts lock {}: {e}", lock_path.display()))?;
        lock_file(&file)?;
        Ok(Self { _file: file })
    }
}

impl Drop for HostsLock {
    fn drop(&mut self) {
        unlock_file(&self._file);
    }
}

fn lock_path(hosts_path: &Path) -> std::path::PathBuf {
    let name = hosts_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("hosts");
    hosts_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".{name}.ghar.lock"))
}

#[cfg(unix)]
fn lock_file(file: &File) -> Result<(), String> {
    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    use std::os::unix::io::AsRawFd;
    const LOCK_EX: i32 = 2;
    let status = unsafe { flock(file.as_raw_fd(), LOCK_EX) };
    if status == 0 {
        Ok(())
    } else {
        Err(format!(
            "cannot lock hosts: {}",
            std::io::Error::last_os_error()
        ))
    }
}

#[cfg(unix)]
fn unlock_file(file: &File) {
    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    use std::os::unix::io::AsRawFd;
    unsafe { flock(file.as_raw_fd(), 8) }; // LOCK_UN
}

#[cfg(windows)]
fn windows_handle(file: &File) -> Result<isize, String> {
    use std::os::windows::io::AsRawHandle;
    Ok(file.as_raw_handle() as isize)
}

#[cfg(windows)]
fn lock_file(file: &File) -> Result<(), String> {
    unsafe extern "system" {
        fn LockFileEx(
            file: isize,
            flags: u32,
            reserved: u32,
            low: u32,
            high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        event: isize,
    }
    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;
    let mut overlapped = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        event: 0,
    };
    let handle = windows_handle(file)?;
    let ok = unsafe { LockFileEx(handle, LOCKFILE_EXCLUSIVE_LOCK, 0, 1, 0, &mut overlapped) };
    if ok == 0 {
        Err(format!(
            "cannot lock hosts: {}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn unlock_file(file: &File) {
    unsafe extern "system" {
        fn UnlockFileEx(
            file: isize,
            reserved: u32,
            low: u32,
            high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        event: isize,
    }
    let mut overlapped = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        event: 0,
    };
    unsafe {
        UnlockFileEx(windows_handle(file).unwrap_or(0), 0, 1, 0, &mut overlapped);
    }
}

#[cfg(unix)]
pub fn install_stop_handler() {
    unsafe extern "C" {
        fn signal(signal: i32, handler: extern "C" fn(i32)) -> usize;
    }
    extern "C" fn handle(_signal: i32) {
        STOP_REQUESTED.store(true, Ordering::SeqCst);
    }
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    unsafe {
        signal(SIGINT, handle);
        signal(SIGTERM, handle);
    }
}

#[cfg(unix)]
pub fn wait_for_stop(timeout: Duration) -> bool {
    unsafe extern "C" {
        fn nanosleep(request: *const TimeSpec, remainder: *mut TimeSpec) -> i32;
    }
    #[repr(C)]
    struct TimeSpec {
        seconds: i64,
        nanoseconds: i64,
    }
    let mut remaining = TimeSpec {
        seconds: i64::try_from(timeout.as_secs()).unwrap_or(i64::MAX),
        nanoseconds: timeout.subsec_nanos() as i64,
    };
    while !STOP_REQUESTED.load(Ordering::SeqCst) {
        let status = unsafe { nanosleep(&remaining, &mut remaining) };
        if status != 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(4) {
                continue; // EINTR; the signal handler sets STOP_REQUESTED.
            }
            return STOP_REQUESTED.load(Ordering::SeqCst);
        }
        break;
    }
    STOP_REQUESTED.load(Ordering::SeqCst)
}

#[cfg(windows)]
static STOP_EVENT: std::sync::OnceLock<isize> = std::sync::OnceLock::new();

#[cfg(windows)]
pub fn install_stop_handler() {
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
        fn CreateEventW(
            attributes: *mut core::ffi::c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> isize;
    }
    extern "system" fn handle(_control: u32) -> i32 {
        request_stop();
        1
    }
    unsafe {
        let event = CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null());
        if event != 0 && event != -1isize {
            let _ = STOP_EVENT.set(event);
        }
        SetConsoleCtrlHandler(Some(handle), 1);
    }
}

#[cfg(windows)]
pub fn request_stop() {
    STOP_REQUESTED.store(true, Ordering::SeqCst);
    if let Some(event) = STOP_EVENT.get() {
        unsafe extern "system" {
            fn SetEvent(event: isize) -> i32;
        }
        unsafe { SetEvent(*event) };
    }
}

#[cfg(windows)]
pub fn wait_for_stop(timeout: Duration) -> bool {
    unsafe extern "system" {
        fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
        fn Sleep(milliseconds: u32);
    }
    let millis = u32::try_from(timeout.as_millis().min(u32::MAX as u128)).unwrap_or(u32::MAX);
    if let Some(event) = STOP_EVENT.get() {
        unsafe { WaitForSingleObject(*event, millis) };
    } else {
        unsafe { Sleep(millis) };
    }
    STOP_REQUESTED.load(Ordering::SeqCst)
}

pub fn stop_requested() -> bool {
    STOP_REQUESTED.load(Ordering::SeqCst)
}

#[cfg(windows)]
pub fn flush_dns_cache() {
    unsafe extern "system" {
        fn DnsFlushResolverCache() -> i32;
    }
    let ok = unsafe { DnsFlushResolverCache() };
    if ok == 0 {
        log_warn!("DnsFlushResolverCache failed; new hosts entries may be cached briefly");
    } else {
        log_debug!("Windows DNS resolver cache flushed");
    }
}

#[cfg(not(windows))]
pub fn flush_dns_cache() {
    // glibc and musl resolvers normally read hosts for each lookup. Running a
    // service-specific cache command here would add privileges and dependencies.
    log_debug!("hosts updated; no platform-wide DNS cache flush required on this OS");
}

#[cfg(windows)]
pub mod service {
    use std::path::PathBuf;
    use std::sync::OnceLock;

    static CONFIG_PATH: OnceLock<PathBuf> = OnceLock::new();
    static STATUS_HANDLE: OnceLock<isize> = OnceLock::new();

    const SERVICE_WIN32_OWN_PROCESS: u32 = 0x0000_0010;
    const SERVICE_ACCEPT_STOP: u32 = 0x0000_0001;
    const SERVICE_ACCEPT_SHUTDOWN: u32 = 0x0000_0004;
    const SERVICE_START_PENDING: u32 = 0x0000_0002;
    const SERVICE_RUNNING: u32 = 0x0000_0004;
    const SERVICE_STOP_PENDING: u32 = 0x0000_0003;
    const SERVICE_STOPPED: u32 = 0x0000_0001;
    const NO_ERROR: u32 = 0;
    const ERROR_FAILED_SERVICE_CONTROLLER_CONNECT: u32 = 1063;

    #[repr(C)]
    struct ServiceStatus {
        service_type: u32,
        current_state: u32,
        controls_accepted: u32,
        win32_exit_code: u32,
        service_specific_exit_code: u32,
        check_point: u32,
        wait_hint: u32,
    }

    #[repr(C)]
    struct ServiceTableEntry {
        name: *const u16,
        service_proc: Option<extern "system" fn(u32, *mut *mut u16)>,
    }

    unsafe extern "system" {
        fn StartServiceCtrlDispatcherW(table: *const ServiceTableEntry) -> i32;
        fn RegisterServiceCtrlHandlerExW(
            name: *const u16,
            handler: extern "system" fn(
                u32,
                u32,
                *mut core::ffi::c_void,
                *mut core::ffi::c_void,
            ) -> u32,
            context: *mut core::ffi::c_void,
        ) -> isize;
        fn SetServiceStatus(handle: isize, status: *mut ServiceStatus) -> i32;
    }

    pub fn run(config_path: PathBuf, daemon_main: fn(PathBuf) -> i32) -> Result<i32, String> {
        let _ = CONFIG_PATH.set(config_path);
        let name: Vec<u16> = "ghar\0".encode_utf16().collect();
        let table = [
            ServiceTableEntry {
                name: name.as_ptr(),
                service_proc: Some(service_main),
            },
            ServiceTableEntry {
                name: std::ptr::null(),
                service_proc: None,
            },
        ];
        let ok = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
        if ok != 0 {
            return Ok(0);
        }
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_FAILED_SERVICE_CONTROLLER_CONNECT as i32) {
            return Ok(daemon_main(
                CONFIG_PATH.get().expect("config path initialized").clone(),
            ));
        }
        Err(format!("StartServiceCtrlDispatcherW failed: {error}"))
    }

    extern "system" fn service_main(argc: u32, argv: *mut *mut u16) {
        let fallback: Vec<u16> = "ghar\0".encode_utf16().collect();
        let service_name = if argc > 0 && !argv.is_null() {
            let first = unsafe { *argv };
            if first.is_null() {
                fallback.as_ptr()
            } else {
                first as *const u16
            }
        } else {
            fallback.as_ptr()
        };
        let handle = unsafe {
            RegisterServiceCtrlHandlerExW(service_name, control_handler, std::ptr::null_mut())
        };
        if handle == 0 || handle == -1isize {
            return;
        }
        let _ = STATUS_HANDLE.set(handle);
        report_status(SERVICE_START_PENDING);
        report_status(SERVICE_RUNNING);

        let path = CONFIG_PATH.get().expect("config path initialized").clone();
        let code = super::super::daemon::run_path(path);
        report_status(SERVICE_STOP_PENDING);
        if code == 0 {
            report_status(SERVICE_STOPPED);
        } else {
            report_failure(code as u32);
        }
    }

    extern "system" fn control_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut core::ffi::c_void,
        _context: *mut core::ffi::c_void,
    ) -> u32 {
        const SERVICE_CONTROL_STOP: u32 = 1;
        const SERVICE_CONTROL_SHUTDOWN: u32 = 5;
        if control == SERVICE_CONTROL_STOP || control == SERVICE_CONTROL_SHUTDOWN {
            super::request_stop();
            report_status(SERVICE_STOP_PENDING);
        }
        NO_ERROR
    }

    fn report_status(state: u32) {
        set_status(state, NO_ERROR, NO_ERROR);
    }

    fn report_failure(service_code: u32) {
        // ERROR_SERVICE_SPECIFIC_ERROR activates the failure actions configured
        // by install.cmd; a normal stop must report NO_ERROR instead.
        set_status(SERVICE_STOPPED, 1066, service_code);
    }

    fn set_status(state: u32, win32_code: u32, service_code: u32) {
        let Some(handle) = STATUS_HANDLE.get() else {
            return;
        };
        let mut status = ServiceStatus {
            service_type: SERVICE_WIN32_OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
            } else {
                0
            },
            win32_exit_code: win32_code,
            service_specific_exit_code: service_code,
            check_point: if state == SERVICE_START_PENDING { 1 } else { 0 },
            wait_hint: 10_000,
        };
        unsafe { SetServiceStatus(*handle, &mut status) };
    }
}
