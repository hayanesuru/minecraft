use crate::args::Args;
use core::net::{IpAddr, Ipv6Addr, SocketAddr};
use hashbrown::HashMap;
use simdutf8::basic::from_utf8;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::{Error, Read as _, Write};
use std::path::Path;

pub struct Config {
    pub allow_transfer: bool,
    pub addr: SocketAddr,
    pub max_players: u32,
    pub motd: Box<str>,
    pub online_mode: bool,
}

pub fn init(args: Args) -> Result<Config, Error> {
    let conf = load(args.conf.as_deref())?;
    let port = match args.port {
        Some(x) => x,
        None => match conf.get("port") {
            Some(x) => x.parse().unwrap_or_default(),
            None => 0,
        },
    };
    let ip = match args.ip {
        Some(x) => x,
        None => match conf.get("ip") {
            Some(y) => match y.parse() {
                Ok(z) => z,
                Err(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            },
            None => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        },
    };
    let max_players = match conf.get("max-players") {
        Some(x) => x.parse().unwrap_or(100u32),
        None => 100,
    };
    let motd = match conf.get("motd") {
        Some(x) if !x.is_empty() => x,
        _ => "{\"text\":\"polyanthum\"}",
    }
    .to_owned()
    .into_boxed_str();
    let online_mode = match conf.get("online-mode") {
        Some(x) => x.parse().unwrap_or(true),
        None => true,
    };
    let allow_transfer = match conf.get("allow-transfer") {
        Some(x) => x.parse().unwrap_or(false),
        None => true,
    };
    Ok(Config {
        allow_transfer,
        addr: SocketAddr::new(ip, port),
        max_players,
        motd,
        online_mode,
    })
}

pub fn load(conf: Option<&OsStr>) -> Result<HashMap<String, String>, Error> {
    let path = match conf {
        Some(x) => Path::new(x),
        None => Path::new("polyanthum.ini"),
    };
    let mut file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
    {
        Ok(f) => f,
        Err(e) => {
            error!("failed to open config file {e}");
            return Err(e);
        }
    };

    let mut buf = match file.metadata() {
        Ok(t) => Vec::with_capacity(t.len() as usize),
        _ => Vec::new(),
    };

    if let Err(e) = file.read_to_end(&mut buf) {
        error!("failed to read config file {e}");
        return Err(e);
    }

    let mut f = match from_utf8(&buf) {
        Ok(f) => f,
        Err(e) => {
            error!("invalid UTF-8 config file {e}");
            return Err(Error::new(std::io::ErrorKind::InvalidData, "invalid UTF-8"));
        }
    };

    if f.split_ascii_whitespace().next().is_none() {
        f = include_str!("default.ini");
        if let Err(e) = file.write_all(f.as_bytes()) {
            error!("failed to write config file {e}");
            return Ok(HashMap::new());
        }
    }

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
        let a = match n.as_bytes().get(start) {
            Some(x) => *x,
            None => continue,
        };
        let b0 = match a {
            b'n' => "\n",
            b'r' => "\r",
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
        result.push_str(unsafe { n.get_unchecked(end..start) });
        result.push_str(b0);
        end = 2 + start;
    }
    result.push_str(unsafe { n.get_unchecked(end..) });
    result.shrink_to_fit();
    result
}
