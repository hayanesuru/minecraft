use core::net::IpAddr;
use getargs::Opt::{Long, Short};
use getargs::Options;
use std::env::{args_os, var};

#[derive(Default)]
pub struct Args {
    pub port: Option<u16>,
    pub conf: Option<String>,
    pub ip: Option<IpAddr>,
}

pub fn init() -> Result<Args, ()> {
    let mut args = Args::default();
    let args_os = args_os().skip(1).collect::<Box<_>>();
    let mut opts = Options::new(args_os.iter().filter_map(|a| a.to_str()));

    while let Ok(Some(opt)) = opts.next_opt() {
        match opt {
            Short('p') | Long("port") if args.port.is_none() => {
                match opts.value().map(str::parse) {
                    Ok(Ok(n)) => args.port = Some(n),
                    Ok(Err(e)) => error!("failed to parse port {e}"),
                    Err(e) => error!("{e}"),
                }
            }
            Short('i') | Long("ip") if args.ip.is_none() => match opts.value().map(str::parse) {
                Ok(Ok(x)) => args.ip = Some(x),
                Ok(Err(e)) => error!("failed to parse ip {e}"),
                Err(e) => error!("{e}"),
            },
            Short('c') | Long("config") if args.conf.is_none() => match opts.value() {
                Ok(x) => args.conf = Some(x.to_owned()),
                Err(e) => error!("{e}"),
            },
            Short('l') | Long("license") => {
                info!(env!("CARGO_PKG_LICENSE"));
                return Err(());
            }
            Short('v') | Long("version") => {
                info!(env!("CARGO_PKG_VERSION"));
                return Err(());
            }
            Short(x) => {
                error!("invalid opt {x}");
                return Err(());
            }
            Long(x) => {
                error!("invalid opt {x}");
                return Err(());
            }
        }
    }

    if args.conf.is_none() {
        let path = var("polyanthum.config");
        if let Ok(x) = path {
            args.conf = Some(x);
        }
    }

    Ok(args)
}
