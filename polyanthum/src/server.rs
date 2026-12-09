use crate::config::Config;
use crate::http::HttpClient;
use crate::net::NetworkHandler;
use crate::signal::{running, stop};
use core::time::Duration;
use haya_ecs::EntityAllocator;
use std::sync::mpsc;
use std::thread::{JoinHandle, sleep};
use std::time::SystemTime;

pub struct Server {
    #[allow(dead_code)]
    ea: EntityAllocator,
    net: JoinHandle<()>,
    http: JoinHandle<()>,
}

impl Server {
    pub fn run(self) {
        let mut prev = SystemTime::now();
        let tick_per = Duration::from_millis(50);
        while running() {
            let mut next = match prev.checked_add(tick_per) {
                Some(x) => x,
                None => {
                    error!("add time failed");
                    break;
                }
            };
            let now = SystemTime::now();
            match next.duration_since(now) {
                Ok(t) => {
                    sleep(t);
                }
                Err(e) => {
                    if e.duration() >= tick_per.saturating_mul(5) {
                        next = now;
                    }
                }
            }
            prev = next;
        }

        info!("stopping server");
        let _ = self.net.join();
        let _ = self.http.join();
    }
}

pub fn init(config: Config) -> std::io::Result<Server> {
    let (send, recv) = mpsc::channel();
    let http = std::thread::Builder::new()
        .name("http_client".to_owned())
        .spawn(move || {
            match HttpClient::new(
                "https://sessionserver.mojang.com/session/minecraft/hasJoined"
                    .to_owned()
                    .into_boxed_str(),
                recv,
            ) {
                Ok(x) => x.run(),
                Err(e) => {
                    error!("{e}");
                    stop();
                }
            }
        })?;
    let net = std::thread::Builder::new()
        .name("net".to_owned())
        .spawn(move || match NetworkHandler::new(config, send) {
            Ok(x) => x.run(),
            Err(e) => {
                error!("{e}");
                stop();
            }
        })?;
    Ok(Server {
        ea: EntityAllocator::with_capacity(1024),
        net,
        http,
    })
}
