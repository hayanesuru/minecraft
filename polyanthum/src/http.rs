pub mod has_joined;

use crate::http::has_joined::HasJoinedCallback;
use crate::signal::{running, stop};
use alloc::collections::VecDeque;
use alloc::sync::{Arc, Weak};
use core::time::Duration;
use io_uring::squeue::{Entry, Flags};
use io_uring::types::Fd;
use io_uring::{IoUring, SubmissionQueue, opcode, squeue};
use std::io::Error;
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

fn oserr(e: i32) -> Error {
    Error::from_raw_os_error(-e)
}

unsafe fn op(
    mut e: Entry,
    user_data: u64,
    sq: &mut SubmissionQueue,
    backlog: &mut VecDeque<Entry>,
) {
    e.set_user_data(user_data);
    if !backlog.is_empty() || unsafe { sq.push(&e).is_err() } {
        backlog.push_back(e);
    }
}

pub struct HttpClient {
    ring: IoUring,
    agent: Agent,
    has_joined: Box<str>,
    recv: Receiver<Task>,
    backlog: VecDeque<squeue::Entry>,
}

impl Drop for HttpClient {
    fn drop(&mut self) {
        stop();
    }
}

pub enum Task {
    HasJoined(HasJoined),
}

pub struct HasJoined {
    pub username: Box<str>,
    pub server_id: Box<str>,
    pub fd: Fd,
    pub user_data: u64,
    pub cb: Weak<OnceLock<HasJoinedCallback>>,
    pub id: u64,
}

impl HttpClient {
    pub fn new(has_joined: Box<str>, recv: Receiver<Task>) -> std::io::Result<Self> {
        let agent = Agent::new_with_config(
            Agent::config_builder()
                .tls_config(
                    TlsConfig::builder()
                        .provider(TlsProvider::Rustls)
                        .unversioned_rustls_crypto_provider(Arc::new(rustls_rustcrypto::provider()))
                        .root_certs(ureq::tls::RootCerts::WebPki)
                        .build(),
                )
                .timeout_global(Some(Duration::from_secs(10)))
                .build(),
        );
        Ok(Self {
            ring: IoUring::builder().build(16)?,
            agent,
            has_joined,
            recv,
            backlog: VecDeque::new(),
        })
    }

    pub fn run(mut self) {
        while running() {
            let task = match self.recv.recv_timeout(Duration::from_millis(50)) {
                Ok(t) => t,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if !running() {
                return;
            }
            match task {
                Task::HasJoined(t) => self.has_joined(t),
            }
            let (sub, mut sq, mut cq) = self.ring.split();
            sq.sync();
            let mut push = false;
            while self
                .backlog
                .pop_front_if(|x| unsafe { sq.push(x).is_ok() })
                .is_some()
            {
                push = true;
            }
            if push {
                sq.sync();
            }
            match sub.submit() {
                Ok(_) => {}
                Err(ref e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::ResourceBusy
                            | std::io::ErrorKind::Interrupted
                            | std::io::ErrorKind::WouldBlock
                    ) => {}
                Err(e) => {
                    error!("msg_ring submit: {e}");
                    return;
                }
            }
            sq.sync();
            cq.sync();
            for cqe in &mut cq {
                if cqe.result() < 0 {
                    // if cqe.result() == -libc::EOVERFLOW {
                    //
                    // }

                    error!("{}", oserr(cqe.result()));
                }
            }
        }
    }

    fn has_joined(
        &mut self,
        HasJoined {
            username,
            server_id,
            fd,
            user_data,
            cb,
            id,
        }: HasJoined,
    ) {
        let res = if cb.upgrade().is_some() {
            let query = vec![("username", &*username), ("serverId", &*server_id)];
            let x = self
                .agent
                .get(&*self.has_joined)
                .query_pairs(query)
                .version(ureq::http::Version::HTTP_11)
                .header(http::header::ACCEPT_CHARSET, "UTF-8")
                .header(http::header::USER_AGENT, "polyanthum/0.0.0")
                .header(http::header::ACCEPT, "application/json")
                .call();
            match on_has_joined(x) {
                Ok(s) => (Some(s), 0),
                Err(e) => (None, e),
            }
        } else {
            (None, libc::ECANCELED)
        };

        let (resp, result1) = match res {
            (Some(x), _) => match has_joined::decode(&x) {
                Ok(resp) => (Some(resp), 0),
                Err(_) => {
                    error!("failed to parse profile {x}");
                    (None, -libc::EINVAL)
                }
            },
            (None, e) => (None, -e),
        };
        let result = match cb.upgrade() {
            Some(arc) => match arc.set(HasJoinedCallback { resp, id }) {
                Ok(_) => result1,
                Err(_) => {
                    error!("already init");
                    -libc::ECANCELED
                }
            },
            None => {
                error!("cancelled");
                -libc::ECANCELED
            }
        };
        unsafe {
            op(
                opcode::MsgRingData::new(fd, result, user_data, None)
                    .build()
                    .flags(Flags::SKIP_SUCCESS),
                0,
                &mut self.ring.submission(),
                &mut self.backlog,
            )
        };
    }
}

fn on_has_joined(res: Result<http::Response<ureq::Body>, ureq::Error>) -> Result<String, i32> {
    let (p, mut b) = match res {
        Ok(x) => x.into_parts(),
        Err(e) => {
            error!("{e}");
            return Err(libc::EIO);
        }
    };
    let has_joined = match b.read_to_string() {
        Ok(x) => x,
        Err(e) => {
            error!("{e}");
            return Err(libc::EIO);
        }
    };
    if p.status != http::StatusCode::OK {
        error!("{} {}", p.status, has_joined);
        return Err(libc::EIO);
    }
    Ok(has_joined)
}
