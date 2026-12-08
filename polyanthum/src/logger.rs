use crate::signal::running;
use alloc::sync::Arc;
use core::sync::atomic::AtomicU64;
use core::time::Duration;
use log::Level::{Debug, Error, Info, Trace, Warn};
use log::{Log, Metadata, Record, max_level, set_logger, set_max_level};
use parking_lot::Mutex;
use std::io::Write as _;
use std::thread::JoinHandle;
use std::time::UNIX_EPOCH;

struct Logger(Arc<Mutex<Vec<u8>>>);

pub static TZ_OFFSET: AtomicU64 = AtomicU64::new(0);

pub struct Handle {
    g: Arc<Mutex<Vec<u8>>>,
    t: Option<JoinHandle<()>>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        crate::signal::stop();
        let j = match self.t.take() {
            Some(x) => x.join(),
            None => Ok(()),
        };
        if let Err(e) = j {
            error!("failed to join log thread {e:?}");
        }
        let mut rest = self.g.lock();
        if !rest.is_empty() {
            if let Err(e) = std::io::stdout().write_all(rest.as_slice()) {
                panic!("failed to print {e}");
            }
            rest.clear();
        }
        drop(rest);
    }
}

pub fn init() -> Handle {
    set_max_level(log::STATIC_MAX_LEVEL);

    unsafe {
        set_tz_offset();
        #[cfg(windows)]
        enable_ansi();
    }
    let xlogger = Arc::new(Mutex::new(Vec::with_capacity(0x100)));
    let logger = Box::leak(Box::new(Logger(xlogger.clone())));
    match set_logger(logger) {
        Ok(_) => {}
        Err(e) => {
            panic!("{e}")
        }
    }

    let log = xlogger.clone();

    let h = std::thread::Builder::new()
        .name("logger".to_owned())
        .spawn(move || run(log))
        .expect("failed to spawn logger thread");

    Handle {
        g: xlogger,
        t: Some(h),
    }
}

fn run(log: Arc<Mutex<Vec<u8>>>) {
    while running() {
        let mut take = {
            let mut l = log.lock();
            core::mem::take(&mut *l)
        };
        if !take.is_empty() {
            let mut out = std::io::stdout().lock();
            if let Err(e) = out.write_all(take.as_slice()) {
                panic!("failed to print log: {e}");
            }
            drop(out);
            take.clear();
        }
        {
            let mut l = log.lock();
            if l.is_empty() {
                *l = take;
            } else {
                continue;
            }
        }
        std::thread::sleep(core::time::Duration::from_millis(100));
    }
}

#[cfg(unix)]
unsafe fn set_tz_offset() {
    let st = match std::time::SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(x) => x,
        Err(_) => return,
    };
    let sec = st.as_secs() as libc::time_t;
    let mut out = unsafe { core::mem::zeroed() };
    if unsafe { libc::localtime_r(&sec, &mut out).is_null() } {
        error!("localtime_r failed: {}", std::io::Error::last_os_error());
        return;
    }

    #[cfg(any(target_os = "solaris", target_os = "illumos"))]
    extern "C" {
        static timezone: libc::time_t;
        static altzone: libc::time_t;
        fn tzset();
    }

    #[cfg(any(target_os = "solaris", target_os = "illumos"))]
    let gmtoff = {
        tzset();
        if out.tm_isdst == 0 {
            -timezone
        } else if out.tm_isdst > 0 {
            -altzone
        } else {
            -timezone
        }
    };
    #[cfg(not(any(target_os = "solaris", target_os = "illumos")))]
    let gmtoff = out.tm_gmtoff;
    TZ_OFFSET.store(gmtoff as u64, core::sync::atomic::Ordering::Relaxed);
}

#[cfg(windows)]
unsafe fn enable_ansi() -> bool {
    use windows_sys::Win32::Foundation::{FALSE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, SetConsoleMode,
    };
    use windows_sys::w;

    unsafe {
        let console_handle = CreateFileW(
            w!("CONOUT$"),
            FILE_GENERIC_READ | FILE_GENERIC_WRITE,
            FILE_SHARE_WRITE,
            core::ptr::null_mut(), // SECURITY_ATTRIBUTES
            OPEN_EXISTING,
            0,                     // FILE_FLAGS_AND_ATTRIBUTES
            core::ptr::null_mut(), // hTemplateFile: HANDLE
        );
        if console_handle == INVALID_HANDLE_VALUE {
            return false;
        }

        // ref: https://docs.microsoft.com/en-us/windows/console/getconsolemode
        let mut console_mode = 0;
        if FALSE == GetConsoleMode(console_handle, &mut console_mode) {
            return false;
        }

        // VT processing not already enabled?
        if console_mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING == 0 {
            // https://docs.microsoft.com/en-us/windows/console/setconsolemode
            if FALSE
                == SetConsoleMode(
                    console_handle,
                    console_mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
                )
            {
                return false;
            }
        }
    }
    true
}

#[cfg(windows)]
unsafe fn set_tz_offset() {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    };
    unsafe {
        let mut local = core::mem::zeroed();
        let mut utc = core::mem::zeroed();
        let t1 = 1_164_447_360_010_000_000;
        let ft = FILETIME {
            dwLowDateTime: t1 as u32,
            dwHighDateTime: (t1 >> 32) as u32,
        };

        let mut ft1 = core::mem::zeroed();

        if 0 != FileTimeToSystemTime(&ft, &mut utc)
            && 0 != SystemTimeToTzSpecificLocalTime(core::ptr::null(), &utc, &mut local)
            && 0 != SystemTimeToFileTime(&local, &mut ft1)
        {
            TZ_OFFSET.store(
                ((u64::from(ft1.dwHighDateTime) << 32 | u64::from(ft1.dwLowDateTime)) - t1)
                    / 10_000_000,
                core::sync::atomic::Ordering::Relaxed,
            );
        }
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= max_level()
    }

    fn log(&self, record: &Record) {
        let c = match record.level() {
            Error => b"\x1B[31m",
            Warn => b"\x1B[33m",
            Info | Debug => b"\x1B[97m",
            Trace => b"\x1B[90m",
        };
        let st = match UNIX_EPOCH.elapsed() {
            Ok(x) => x,
            Err(_) => Duration::ZERO,
        };
        let sec = st
            .as_secs()
            .wrapping_add(TZ_OFFSET.load(core::sync::atomic::Ordering::Relaxed));
        let secs_of_day = sec % 86400;
        let nano = st.subsec_nanos();
        let sec = (secs_of_day % 60) as u8;
        let min = ((secs_of_day % 3600) / 60) as u8;
        let hour = (secs_of_day / 3600) as u8;

        let mut d = *b"[00:00:00.0000";
        d[1] = b'0' + (hour / 10);
        d[2] = b'0' + (hour % 10);
        d[4] = b'0' + (min / 10);
        d[5] = b'0' + (min % 10);
        d[7] = b'0' + (sec / 10);
        d[8] = b'0' + (sec % 10);
        d[10] = b'0' + (nano / 100_000_000 % 10) as u8;
        d[11] = b'0' + (nano / 10_000_000 % 10) as u8;
        d[12] = b'0' + (nano / 1_000_000 % 10) as u8;
        d[13] = b'0' + (nano / 100_000 % 10) as u8;

        let mut b = itoa::Buffer::new();
        let line = if let Some(x) = record.line() {
            b.format(x)
        } else {
            ""
        };
        let mut buf = self.0.lock();
        buf.reserve(128);
        buf.extend(c);
        buf.extend(&d);
        buf.push(b' ');
        match record.level() {
            Error => buf.extend(b"E"),
            Warn => buf.extend(b"W"),
            Info => buf.extend(b"\x1B[32mI\x1B[97m"),
            Debug => buf.extend(b"D"),
            Trace => buf.extend(b"T"),
        }
        buf.extend(b"] ");
        if let Some(x) = record.file() {
            buf.extend(x.as_bytes());
            buf.push(b':');
            buf.extend(line.as_bytes());
        }
        buf.extend(b" - ");
        buf.extend(record.target().as_bytes());
        buf.extend(b"\n - ");
        match buf.write_fmt(*record.args()) {
            Ok(_) => {}
            Err(e) => {
                let _ = buf.write_fmt(format_args!("{e}"));
            }
        }

        buf.extend(b"\x1B[0m\n\n");
    }

    fn flush(&self) {}
}
