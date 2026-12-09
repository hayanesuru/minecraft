use crate::args::Args;
use core::net::{IpAddr, Ipv6Addr, SocketAddr};
use hashbrown::HashMap;
use simdutf8::basic::from_utf8;
use std::ffi::OsStr;
use std::io::{Error, ErrorKind};
use std::path::Path;

pub struct Config {
    pub allow_transfer: bool,
    pub addr: SocketAddr,
    pub max_players: u32,
    pub motd: Box<str>,
    pub online_mode: bool,
    pub network_compression_level: i32,
    pub network_compression_threshold: i32,
}

pub fn init(args: Args) -> Result<Config, Error> {
    let conf = load(args.conf.as_deref())?;
    let e = Err(ErrorKind::InvalidInput.into());
    let port = match args.port {
        Some(x) => x,
        None => match conf.get("port") {
            Some(x) => match x.parse() {
                Ok(y) => y,
                Err(err) => {
                    error!("parse error: port {x} {err}");
                    return e;
                }
            },
            None => 25565,
        },
    };
    let ip = match args.ip {
        Some(x) => x,
        None => match conf.get("ip") {
            Some(y) => match y.parse() {
                Ok(z) => z,
                Err(err) => {
                    error!("parse error: ip {y} {err}");
                    return e;
                }
            },
            None => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        },
    };
    let max_players = match conf.get("max-players") {
        Some(x) => match x.parse() {
            Ok(y) => y,
            Err(err) => {
                error!("parse error: max-players {x} {err}");
                return e;
            }
        },
        None => 100,
    };
    let motd = match conf.get("motd") {
        Some(x) if !x.is_empty() => x,
        _ => "{\"text\":\"polyanthum\"}",
    }
    .to_owned()
    .into_boxed_str();
    let online_mode = match conf.get("online-mode") {
        Some(x) => match x.parse() {
            Ok(y) => y,
            Err(err) => {
                error!("parse error: online-mode {x} {err}");
                return e;
            }
        },
        None => true,
    };
    let allow_transfer = match conf.get("allow-transfer") {
        Some(x) => match x.parse() {
            Ok(y) => y,
            Err(err) => {
                error!("parse error: allow-transfer {x} {err}");
                return e;
            }
        },
        None => false,
    };

    let network_compression_level = match conf.get("network-compression-level") {
        Some(x) => match x.parse() {
            Ok(y) => y,
            Err(err) => {
                error!("parse error: network-compression-level {x} {err}");
                return e;
            }
        },
        None => -1,
    };
    let network_compression_threshold = match conf.get("network-compression-threshold") {
        Some(x) => match x.parse() {
            Ok(y) => y,
            Err(err) => {
                error!("parse error: network-compression-threshold {x} {err}");
                return e;
            }
        },
        None => 256,
    };
    Ok(Config {
        allow_transfer,
        addr: SocketAddr::new(ip, port),
        max_players,
        motd,
        online_mode,
        network_compression_level,
        network_compression_threshold,
    })
}

pub fn load(conf: Option<&OsStr>) -> Result<HashMap<String, String>, Error> {
    let path = match conf {
        Some(x) => Path::new(x),
        None => Path::new("polyanthum.ini"),
    };
    let file = match std::fs::read(path) {
        Ok(f) => f,
        Err(ref e) if e.kind() == ErrorKind::NotFound => {
            let def = include_bytes!("default.ini");
            if let Err(e) = std::fs::write(path, def) {
                error!("failed to write config file {e}");
            }
            return Ok(HashMap::new());
        }
        Err(e) => {
            error!("failed to open config file {e}");
            return Err(e);
        }
    };

    let f = match from_utf8(&file) {
        Ok(f) => f,
        Err(e) => {
            error!("invalid UTF-8 config file {e}");
            return Err(Error::new(std::io::ErrorKind::InvalidData, "invalid UTF-8"));
        }
    };

    let x = f
        .split('\n')
        .map(|x| x.trim_ascii())
        .filter(|x| match x.chars().next() {
            Some('#' | '=') => false,
            Some(_) => true,
            None => false,
        })
        .filter_map(|x| x.split_once('='))
        .map(|(k, v)| {
            (
                k.trim_ascii_end().to_ascii_lowercase(),
                map_val(v.trim_ascii_start()),
            )
        })
        .collect();
    Ok(x)
}

fn map_val(n: &str) -> String {
    let mut c = n.chars();
    if c.next() != Some('"') {
        return n.to_owned();
    }
    if c.next_back() != Some('"') {
        return n.to_owned();
    }
    let n = c.as_str();

    let mut result = String::new();
    let mut end = 0;
    let mut iter = n.match_indices('\\');
    while let Some((start, _)) = iter.next() {
        let e = match n.as_bytes().get(start + 1) {
            Some(a) => *a,
            None => continue,
        };
        let repl = match e {
            b'r' => "\r",
            b'n' => "\n",
            b't' => "\t",
            b'0' => "\0",
            b'"' => "\"",
            b'\'' => "'",
            b'\n' => "",
            b'\\' => {
                iter.next();
                "\\"
            }
            _ => continue,
        };
        result.push_str(&n[end..start]);
        result.push_str(repl);
        end = start + 2;
    }
    result.push_str(&n[end..]);
    result
}
