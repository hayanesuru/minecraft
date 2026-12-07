pub static RUNNING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

#[cold]
pub fn stop() {
    RUNNING.store(false, core::sync::atomic::Ordering::Release);
}

pub fn running() -> bool {
    RUNNING.load(core::sync::atomic::Ordering::Acquire)
}

#[cfg(unix)]
pub use unix::init;

#[cfg(unix)]
mod unix {
    use core::ffi::c_void;
    use core::mem::zeroed;
    use libc::{c_int, sigaction, siginfo_t};

    pub fn init() {
        let flags = libc::SA_RESTART;
        #[allow(unused_assignments)]
        let mut siginfo = flags;
        siginfo = libc::SA_SIGINFO as _;
        let f = flags | siginfo;
        let mut new: sigaction = unsafe { zeroed() };
        new.sa_sigaction =
            handler as *const extern "C" fn(c_int, *mut siginfo_t, *mut c_void) as libc::size_t;
        new.sa_flags = f as _;
        let mut old: sigaction = unsafe { zeroed() };
        for signal in [libc::SIGINT, libc::SIGQUIT, libc::SIGTERM, libc::SIGHUP] {
            unsafe {
                libc::sigaction(signal, &new, &mut old);
            }
        }
    }

    extern "C" fn handler(_sig: c_int, _info: *mut siginfo_t, _data: *mut c_void) {
        super::stop()
    }
}

#[cfg(windows)]
pub use windows::init;

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::Foundation::BOOL;
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    const TRUE: BOOL = 1;
    const FALSE: BOOL = 0;

    pub fn init() {
        unsafe { if SetConsoleCtrlHandler(Some(handler), TRUE) == FALSE {} }
    }

    extern "system" fn handler(_: u32) -> BOOL {
        super::stop();
        TRUE
    }
}
