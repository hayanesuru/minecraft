use core::net::IpAddr;
use core::str::from_utf8;
use getargs::Opt::{Long, Short};
use getargs::Options;
use std::env::var_os;
use std::ffi::OsString;

#[derive(Default)]
pub struct Args {
    pub port: Option<u16>,
    pub conf: Option<OsString>,
    pub ip: Option<IpAddr>,
}

pub struct Abort;

macro_rules! err {
    ($($arg:tt)+) => {{
        eprintln!($($arg)+);
        return Err(Abort);
    }};
}

pub fn init() -> Result<Args, Abort> {
    let mut args = Args::default();
    let args_os = std::env::args_os()
        .skip(1)
        .map(|x| x.into_encoded_bytes())
        .collect::<Box<_>>();

    let mut opts = Options::new(args_os.iter().map(|x| &**x));
    while let Ok(Some(o)) = opts.next_opt() {
        match o {
            Short(b'p') | Long(b"port") => match opts.value() {
                Ok(n) => match u16::from_ascii_bytes(n) {
                    Ok(p) if args.port.is_none() => args.port = Some(p),
                    Ok(_) => err!("too many argument: port"),
                    Err(e) => err!("parse error: port {e}"),
                },
                Err(_) => err!("require value: port"),
            },
            Short(b'i') | Long(b"ip") => match opts.value() {
                Ok(x) => match from_utf8(x).map(|s| s.parse()) {
                    Ok(Ok(n)) if args.ip.is_none() => args.ip = Some(n),
                    Ok(Ok(_)) => err!("too many argument: ip"),
                    Ok(Err(e)) => err!("parse error: ip {e}"),
                    Err(e) => err!("UTF-8 error: ip {e:?}"),
                },
                Err(_) => err!("require value: ip"),
            },
            Short(b'c') | Long(b"config") => match opts.value() {
                Ok(n) => unsafe {
                    if args.conf.is_none() {
                        args.conf = Some(OsString::from_encoded_bytes_unchecked(n.to_owned()))
                    } else {
                        err!("too many argument: config")
                    }
                },
                Err(_) => err!("require value: config"),
            },
            Short(b'l') | Long(b"license") => {
                info!(env!("CARGO_PKG_LICENSE"));
                return Err(Abort);
            }
            Short(b'v') | Long(b"version") => {
                info!(env!("CARGO_PKG_VERSION"));
                return Err(Abort);
            }
            Short(x) => match char::from_u32(x as u32) {
                Some(c) => err!("unknown argument: {c}"),
                None => err!("unknown argument: {x:x}"),
            },
            Long(x) => err!("unknown argument: {}", String::from_utf8_lossy(x)),
        }
    }
    if let Some(pos) = opts.positionals().next() {
        err!(
            "unexpected positional argument: {}",
            String::from_utf8_lossy(pos)
        );
    }
    if args.conf.is_none() {
        let path = var_os("polyanthum.config");
        if let Some(x) = path {
            args.conf = Some(x);
        }
    }

    Ok(args)
}
