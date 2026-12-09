mod buf;
mod cancel;
mod configuration;
mod handshake;
mod login;
mod packet;
mod status;

use crate::config::Config;
use crate::http::Task;
use crate::http::has_joined::HasJoinedCallback;
use crate::net::buf::Buf;
use crate::net::cancel::{handle_cancel_recv, handle_cancel_send, handle_close, on_close};
use crate::net::packet::{PacketReader, PacketWriter};
use crate::rng::WyRand;
use crate::signal::{running, stop};
use alloc::collections::VecDeque;
use alloc::sync::Arc;
use core::net::{Ipv6Addr, SocketAddr};
use core::time::Duration;
use haya_collection::List;
use haya_protocol::ComponentJson;
use haya_protocol::clientbound::login::{LoginDisconnect, LoginFinished};
use haya_protocol::profile::{
    GameProfile, GameProfileRef, PlayerSkinPatch, PropertyMapRef, PropertyRef,
};
use io_uring::types::{Fd, TimeoutFlags, Timespec};
use io_uring::{IoUring, Submitter, cqueue, opcode, squeue};
use mser::Utf8;
use slab::Slab;
use std::io::{Error, Result};
use std::net::{TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd};
use std::sync::{OnceLock, mpsc};
use std::time::SystemTime;

const LISTENER: u64 = u64::MAX;
const TICK: u64 = u64::MAX - 2;
const EXT: u64 = 1 << (u64::BITS - 1);

pub struct NetworkHandler {
    ring: IoUring<squeue::Entry, cqueue::Entry>,
    nw: NetworkWorker,
}

pub struct NetworkWorker {
    listener: TcpListener,
    accept_retry: bool,
    recv_retry: Vec<(u64, u64)>,
    backlog: VecDeque<squeue::Entry>,
    connections: Slab<ConnectionAndRecv>,
    buf: Buf,
    ext: Slab<(u64, ExtOp)>,
    max_players: u32,
    online_mode: bool,
    allow_transfer: bool,
    motd: Box<str>,
    status: String,
    key: rsa::PrivateKey,
    der: Vec<u8>,
    rng: WyRand,
    http: mpsc::Sender<Task>,
    fd: Fd,
    next_id: u64,
}

#[derive(Clone, Copy)]
enum ExtOp {
    Send,
    Close,
    CancelRecv,
    CancelSend,
    SetSockOpt,
    /// `unique_id` of the connection that sent the request
    HasJoined(u64),
}

struct ConnectionAndRecv {
    recv: PacketReader,
    conn: Connection,
}

struct Connection {
    so: Option<TcpStream>,
    ip: Ipv6Addr,
    port: u16,
    state: NetworkState,
    profile: Option<GameProfile>,
    challenge: [u8; 4],
    send: PacketWriter,
    recv_op: OpData,
    send_op: OpData,
    unique_id: u64,
    has_joined: Option<Arc<OnceLock<HasJoinedCallback>>>,
}

#[derive(Clone, Copy)]
struct OpData {
    n: u64,
    w: bool,
}

impl OpData {
    pub const NONE: Self = OpData {
        n: u64::MAX,
        w: false,
    };

    pub const fn new(n: u64) -> Self {
        Self { n, w: true }
    }

    pub const fn cancel(&mut self) {
        self.n = u64::MAX;
    }

    pub const fn start(&mut self) {
        self.w = true;
    }

    pub const fn stop(&mut self) {
        self.w = false;
    }

    pub const fn running(&self) -> bool {
        self.w
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> Option<u64> {
        match self.n {
            u64::MAX => None,
            x => Some(x),
        }
    }

    #[inline]
    #[must_use]
    pub const fn is_none(self) -> bool {
        self.n == u64::MAX
    }

    #[inline]
    #[must_use]
    pub const fn is_some(self) -> bool {
        self.n != u64::MAX
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NetworkState {
    Handshake,
    Status,
    Login(LoginState),
    Configuration,
    Play,
    Disconnect,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LoginState {
    Hello,
    Key,
    Auth,
    Switch,
}

fn fd(s: &TcpStream) -> Fd {
    Fd(s.as_raw_fd())
}

fn oserr(e: i32) -> Error {
    Error::from_raw_os_error(-e)
}

#[inline]
fn ext(op: ExtOp, ext: &mut Slab<(u64, ExtOp)>, user_data: u64) -> u64 {
    let e = ext.vacant_entry();
    let ext = (e.key() as u64) | EXT;
    e.insert((user_data, op));
    ext
}

unsafe fn op(
    mut e: squeue::Entry,
    user_data: u64,
    sq: &mut squeue::SubmissionQueue,
    backlog: &mut VecDeque<squeue::Entry>,
) {
    e.set_user_data(user_data);
    if !backlog.is_empty() || unsafe { sq.push(&e).is_err() } {
        backlog.push_back(e);
    }
}

impl NetworkHandler {
    pub fn new(c: Config, http: mpsc::Sender<Task>) -> Result<Self> {
        let listener = TcpListener::bind(c.addr)?;
        let ring = IoUring::builder()
            .setup_cqsize(8192)
            .setup_coop_taskrun()
            .setup_defer_taskrun()
            .setup_single_issuer()
            .dontfork()
            .build(4096)?;
        let buf = Buf::new(1024)?;
        let backlog = VecDeque::with_capacity(4096);
        unsafe {
            ring.submitter().register_buf_ring_with_flags(
                buf.ring() as u64,
                buf.len(),
                buf.group(),
                0,
            )?;
        }
        match listener.local_addr() {
            Ok(x) => info!("listening on {x}"),
            Err(e) => warn!("failed getsockname {e}"),
        }
        let mut r: chacha20::ChaCha20Rng = rand::make_rng();
        let key = match rsa::PrivateKey::new(&mut r, 1024) {
            Ok(x) => x,
            Err(e) => {
                error!("{e}");
                return Err(Error::other("rsa"));
            }
        };
        let pk = rsa::PrivateKey::to_public_key(&key);
        let der = match rsa::pkcs8::EncodePublicKey::to_public_key_der(&pk) {
            Ok(x) => x.to_vec(),
            Err(e) => {
                error!("{e}");
                return Err(Error::other("rsa der"));
            }
        };
        let mut nw = NetworkWorker {
            listener,
            accept_retry: true,
            recv_retry: Vec::new(),
            backlog,
            connections: Slab::with_capacity(4096),
            buf,
            ext: Slab::with_capacity(4096),
            status: String::with_capacity(128),
            max_players: c.max_players,
            motd: c.motd,
            online_mode: c.online_mode,
            allow_transfer: c.allow_transfer,
            key,
            der,
            rng: WyRand::new(rand::Rng::next_u64(&mut r)),
            http,
            fd: Fd(ring.as_raw_fd()),
            next_id: 0,
        };
        status::create_status(&mut nw.status, nw.max_players, 0, &nw.motd, false);
        Ok(Self { ring, nw })
    }

    pub fn run(mut self) {
        let mut prev = SystemTime::now();
        let tick_per = Duration::from_millis(50);
        let (mut s, mut sq, mut cq) = self.ring.split();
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
                Ok(_) => (),
                Err(e) => {
                    if e.duration() >= tick_per.saturating_mul(5) {
                        next = now;
                    }
                }
            }
            prev = next;
            let timeout = match next.duration_since(SystemTime::UNIX_EPOCH) {
                Ok(x) => x,
                Err(e) => {
                    error!("time before unix epoch: {e}");
                    stop();
                    return;
                }
            };
            self.nw.tick(timeout, &mut s, &mut sq, &mut cq);
        }
    }
}

impl NetworkWorker {
    fn tick(
        &mut self,
        timeout: Duration,
        sub: &mut Submitter,
        sq: &mut squeue::SubmissionQueue,
        cq: &mut cqueue::CompletionQueue,
    ) {
        let timespec = Timespec::new()
            .sec(timeout.as_secs())
            .nsec(timeout.subsec_nanos());
        unsafe {
            op(
                opcode::Timeout::new(&timespec)
                    .flags(TimeoutFlags::REALTIME | TimeoutFlags::ABS)
                    .build(),
                TICK,
                sq,
                &mut self.backlog,
            )
        }
        if self.accept_retry {
            self.accept_retry = false;
            accept(self, sq);
        }
        // re-arm receives that ran out of buffers on a previous tick
        while let Some((user_data, unique_id)) = self.recv_retry.pop() {
            recv_multi(self, sq, user_data, unique_id);
        }

        let mut ready = false;
        loop {
            // drain deferred ops in order before waiting, including those
            // left by the previous tick, so none wait behind unrelated I/O
            loop {
                sq.sync();
                while self
                    .backlog
                    .pop_front_if(|x| unsafe { sq.push(x).is_ok() })
                    .is_some()
                {}
                sq.sync();
                if self.backlog.is_empty() {
                    break;
                }
                // queue full, let the kernel consume it to make room
                match sub.submit() {
                    Ok(n) if n > 0 => (),
                    _ => break,
                }
            }
            // get events require 1
            match sub.submit_and_wait(1) {
                Ok(0) => (),
                Ok(_) => (),
                Err(ref e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::ResourceBusy
                            | std::io::ErrorKind::Interrupted
                            | std::io::ErrorKind::WouldBlock
                    ) => {}
                Err(e) => {
                    error!("enter failed {e}");
                    stop();
                    return;
                }
            }
            cq.sync();
            for entry in &mut *cq {
                let id = entry.user_data();
                let result = entry.result();
                let flags = entry.flags();
                if (id & EXT) == 0 {
                    handle_read(self, sq, id, flags, result);
                } else if id == LISTENER {
                    handle_accept(self, sq, result, flags);
                } else if id == TICK {
                    ready = true;
                    if result == -libc::ETIME {
                    } else if result < 0 {
                        warn!("tick timeout failed {}", oserr(result));
                    }
                } else if let Some(&(entity, e)) = self.ext.get((id & !EXT) as usize) {
                    match e {
                        ExtOp::Send => handle_send(self, sq, entity, result),
                        ExtOp::Close => handle_close(self, entity, result),
                        ExtOp::CancelRecv => handle_cancel_recv(self, sq, entity, result),
                        ExtOp::CancelSend => handle_cancel_send(self, sq, entity, result),
                        ExtOp::SetSockOpt => handle_setsockopt(self, sq, entity, result),
                        ExtOp::HasJoined(unique_id) => {
                            handle_has_joined(self, sq, entity, unique_id, result)
                        }
                    }
                    if !cqueue::more(flags) {
                        let _ = self.ext.try_remove((id & !EXT) as usize);
                    }
                } else {
                    debug!("invalid key {}", id & !EXT);
                }
            }
            if ready {
                cq.sync();
                if cqueue::CompletionQueue::is_empty(cq) {
                    for (_, conn2) in &mut self.connections {
                        let conn = &mut conn2.conn;
                        match conn.state {
                            NetworkState::Handshake => {}
                            NetworkState::Status => {}
                            NetworkState::Login(..) => {}
                            NetworkState::Configuration => {}
                            NetworkState::Play => {}
                            NetworkState::Disconnect => {}
                            NetworkState::Close => {}
                        }
                    }
                    return;
                }
            }
        }
    }
}

fn accept(nw: &mut NetworkWorker, sq: &mut squeue::SubmissionQueue) {
    unsafe {
        op(
            opcode::AcceptMulti::new(Fd(nw.listener.as_raw_fd())).build(),
            LISTENER,
            sq,
            &mut nw.backlog,
        )
    }
}

fn recv_multi(
    nw: &mut NetworkWorker,
    sq: &mut squeue::SubmissionQueue,
    user_data: u64,
    unique_id: u64,
) {
    let conn2 = match nw.connections.get_mut(user_data as usize) {
        Some(x) => x,
        None => {
            warn!("invalid key entity={user_data}");
            return;
        }
    };
    let conn = &mut conn2.conn;
    if conn.unique_id != unique_id
        || matches!(conn.state, NetworkState::Close | NetworkState::Disconnect)
        || conn.recv_op.is_some()
    {
        return;
    }
    let Some(so) = conn.so.as_ref() else {
        return;
    };
    debug!("retrying recv entity={user_data}");
    conn.recv_op = OpData::new(user_data);
    unsafe {
        op(
            opcode::RecvMulti::new(fd(so), nw.buf.group()).build(),
            user_data,
            sq,
            &mut nw.backlog,
        );
    }
}

fn handle_accept(
    nw: &mut NetworkWorker,
    sq: &mut squeue::SubmissionQueue,
    result: i32,
    flags: u32,
) {
    if !cqueue::more(flags) {
        if result >= 0 {
            accept(nw, sq);
        } else if matches!(
            -result,
            libc::EBUSY
                | libc::EMFILE
                | libc::ENFILE
                | libc::ECONNABORTED
                | libc::ENETDOWN
                | libc::EPROTO
                | libc::ENOPROTOOPT
                | libc::EHOSTDOWN
                | libc::ENONET
                | libc::EHOSTUNREACH
                | libc::EOPNOTSUPP
                | libc::ENETUNREACH
                | libc::ENOBUFS
                | libc::ENOMEM
        ) {
            nw.accept_retry = true;
        }
    }
    if result == -libc::EBUSY {
        return;
    }
    if result < 0 {
        error!("listener accept failed {}", oserr(result));
        return;
    }
    let so = unsafe { TcpStream::from_raw_fd(result) };
    let (ip, port) = match so.peer_addr() {
        Ok(x) => match x {
            SocketAddr::V6(y) => (*y.ip(), y.port()),
            SocketAddr::V4(y) => (y.ip().to_ipv6_mapped(), y.port()),
        },
        Err(e) => {
            warn!("failed to get peer addr {e}");
            (Ipv6Addr::LOCALHOST, 0)
        }
    };

    let entry = nw.connections.vacant_entry();
    let k = entry.key() as u64;
    unsafe {
        const VAL: libc::c_int = 1;
        op(
            opcode::SetSockOpt::new(
                fd(&so),
                libc::SOL_TCP as _,
                libc::TCP_NODELAY as _,
                &VAL as *const libc::c_int as *const libc::c_void,
                4,
            )
            .build(),
            ext(ExtOp::SetSockOpt, &mut nw.ext, k),
            sq,
            &mut nw.backlog,
        );
    }
    let c = Connection {
        so: Some(so),
        ip,
        port,
        profile: None,
        state: NetworkState::Handshake,
        send: PacketWriter::new(Vec::new()),
        recv_op: OpData::NONE,
        send_op: OpData::NONE,
        challenge: [0; 4],
        unique_id: nw.next_id,
        has_joined: None,
    };
    nw.next_id += 1;
    let conn = ConnectionAndRecv {
        recv: PacketReader::new(Vec::new()),
        conn: c,
    };
    info!(
        "accept ip={}, port={}, entity={}",
        conn.conn.ip, conn.conn.port, k
    );
    entry.insert(conn);
}

fn handle_read(
    nw: &mut NetworkWorker,
    sq: &mut squeue::SubmissionQueue,
    user_data: u64,
    flags: u32,
    result: i32,
) {
    let conn2 = match nw.connections.get_mut(user_data as usize) {
        Some(x) => x,
        None => {
            if let Some(group) = cqueue::buffer_select(flags) {
                unsafe {
                    nw.buf.add(group);
                    nw.buf.advance();
                }
            }
            warn!("invalid key entity={user_data}");
            return;
        }
    };
    let conn = &mut conn2.conn;
    if !cqueue::more(flags) {
        conn.recv_op = OpData::NONE;
    }

    let closing = NetworkState::Close == conn.state;
    if result == -libc::ECANCELED {
        debug!("recv canceled entity={user_data}");
        conn.state = NetworkState::Close;
    } else if result == -libc::ENOBUFS {
        debug!("no buffer space entity={user_data}");
    } else if result < 0 {
        debug!("recv failed entity={user_data} {}", oserr(result));
        conn.state = NetworkState::Close;
    } else if result == 0 {
        debug!("read closed entity={user_data}");
        conn.state = NetworkState::Close;
    }

    if let Some(group) = cqueue::buffer_select(flags)
        && result >= 0
    {
        let mut s = unsafe { nw.buf.get(group as usize, result as usize) };
        loop {
            let prev = conn.state;
            match conn.state {
                NetworkState::Handshake => {
                    let h = handshake::Handler {
                        state: &mut conn.state,
                        allow_transfer: nw.allow_transfer,
                    };
                    match conn2.recv.read(s, h) {
                        Ok(_) => {}
                        Err(_) => {
                            debug!("protocol error");
                            conn.state = NetworkState::Close;
                        }
                    };
                }
                NetworkState::Status => {
                    let h = status::Handler {
                        w: &mut conn.send,
                        status: &nw.status,
                    };
                    match conn2.recv.read(s, h) {
                        Ok(_) => {}
                        Err(_) => {
                            debug!("protocol error");
                            conn.state = NetworkState::Close
                        }
                    };
                }
                NetworkState::Login(..) => {
                    let mut secret_key = None;
                    let h = login::Handler {
                        conn,
                        rng: &mut nw.rng,
                        der: &nw.der,
                        key: &nw.key,
                        secret_key: &mut secret_key,
                        http: &nw.http,
                        online_mode: nw.online_mode,
                        fd: nw.fd,
                        ext: &mut nw.ext,
                        user_data,
                    };
                    match conn2.recv.read(s, h) {
                        Ok(_) => {}
                        Err(_) => {
                            debug!("protocol error");
                            conn.state = NetworkState::Close
                        }
                    };
                    if let Some(k) = secret_key {
                        conn2.recv.enable_encryption(k);
                        conn.send.enable_encryption(k);
                    }
                }
                NetworkState::Configuration => {
                    conn.state = NetworkState::Close;
                }
                NetworkState::Play => {}
                NetworkState::Disconnect => {}
                NetworkState::Close => {}
            }
            if prev != conn.state {
                s = &mut [];
                continue;
            } else {
                break;
            }
        }
        unsafe {
            nw.buf.add(group);
            nw.buf.advance();
        }
    } else if result > 0 {
        debug!("no buffer group entity={user_data}");
    }
    if let NetworkState::Disconnect = conn.state
        && conn.send.is_empty()
        && conn.send_op.is_none()
    {
        conn.state = NetworkState::Close;
    }
    if let NetworkState::Close = conn.state {
        on_close(closing, conn, &mut nw.ext, &mut nw.backlog, sq, user_data);
        return;
    }
    if !conn.send.is_empty()
        && conn.send_op.is_none()
        && let Some(so) = conn.so.as_ref()
    {
        unsafe {
            let n = ext(ExtOp::Send, &mut nw.ext, user_data);
            let buf = conn.send.flush();
            op(
                opcode::Send::new(fd(so), buf.as_ptr(), buf.len() as u32).build(),
                n,
                sq,
                &mut nw.backlog,
            );
            conn.send_op = OpData::new(n);
        }
    }
    if !matches!(conn.state, NetworkState::Close | NetworkState::Disconnect)
        && !cqueue::more(flags)
    {
        let unique_id = conn.unique_id;
        if result == -libc::ENOBUFS {
            // retry on a later tick so the worker can return buffers first
            nw.recv_retry.push((user_data, unique_id));
        } else {
            recv_multi(nw, sq, user_data, unique_id);
        }
    }
}

fn handle_setsockopt(
    nw: &mut NetworkWorker,
    sq: &mut squeue::SubmissionQueue,
    user_data: u64,
    result: i32,
) {
    if result < 0 {
        debug!("failed to set tcp_nodelay=1 {}", oserr(result));
    }
    let conn2 = match nw.connections.get_mut(user_data as usize) {
        Some(x) => x,
        None => {
            warn!("invalid key entity={user_data}");
            return;
        }
    };
    let Some(so) = conn2.conn.so.as_ref() else {
        return;
    };

    unsafe {
        op(
            opcode::RecvMulti::new(fd(so), nw.buf.group()).build(),
            user_data,
            sq,
            &mut nw.backlog,
        );
        conn2.conn.recv_op = OpData::new(user_data);
    }
}

fn handle_send(
    nw: &mut NetworkWorker,
    sq: &mut squeue::SubmissionQueue,
    user_data: u64,
    result: i32,
) {
    let conn2 = match nw.connections.get_mut(user_data as usize) {
        Some(x) => x,
        None => {
            warn!("invalid key entity={user_data}");
            return;
        }
    };
    let conn = &mut conn2.conn;
    conn.send_op = OpData::NONE;
    let closing = NetworkState::Close == conn.state;
    if result == -libc::ECANCELED {
        debug!("send canceled entity={user_data}");
        conn.state = NetworkState::Close;
    } else if result < 0 {
        error!("send data failed entity={user_data} {}", oserr(result));
        conn.state = NetworkState::Close;
    } else if result == 0 {
        debug!("write closed entity={user_data}");
        conn.state = NetworkState::Close;
    } else if !closing && let Some(so) = conn.so.as_ref() {
        conn.send.on_write(result as usize);
        debug!("sent {result}");
        if !conn.send.is_empty() {
            debug!("retrying send entity={user_data}");
            let buf = conn.send.flush();
            let n = ext(ExtOp::Send, &mut nw.ext, user_data);
            unsafe {
                op(
                    opcode::Send::new(fd(so), buf.as_ptr(), buf.len() as u32).build(),
                    n,
                    sq,
                    &mut nw.backlog,
                );
            }
            conn.send_op = OpData::new(n);
        } else if let NetworkState::Disconnect = conn.state {
            conn.state = NetworkState::Close;
        }
    }

    if let NetworkState::Close = conn.state {
        on_close(closing, conn, &mut nw.ext, &mut nw.backlog, sq, user_data);
    }
}

fn handle_has_joined(
    nw: &mut NetworkWorker,
    sq: &mut squeue::SubmissionQueue,
    user_data: u64,
    unique_id: u64,
    result: i32,
) {
    info!("handle_has_joined");
    let conn2 = match nw.connections.get_mut(user_data as usize) {
        Some(x) => x,
        None => {
            warn!("invalid key entity={user_data}");
            return;
        }
    };
    let conn = &mut conn2.conn;
    // the slot may have been reused by another connection since the request
    if conn.unique_id != unique_id {
        debug!("stale authentication entity={user_data}");
        return;
    }
    let cb = match conn.has_joined.as_ref() {
        Some(x) => match x.get() {
            Some(c) => c,
            None => return,
        },
        None => return,
    };
    if conn.state == NetworkState::Close || conn.unique_id != cb.id {
        return;
    }

    let callback = match conn.has_joined.take() {
        Some(take) => match Arc::into_inner(take) {
            Some(mut x) => match x.take() {
                Some(y) => y,
                None => return,
            },
            None => return,
        },
        None => return,
    };

    match callback.resp {
        Some(resp) if result >= 0 && conn.state == NetworkState::Login(LoginState::Auth) => {
            debug!("{} {:?}", resp.id, resp.name);
            let profile = GameProfile {
                name: resp.name,
                id: resp.id,
                properties: resp.properties,
                patch: PlayerSkinPatch {
                    texture: None,
                    cape: None,
                    elytra: None,
                    model: None,
                },
            };
            let properties = profile
                .properties
                .0
                .iter()
                .map(|x| PropertyRef {
                    name: Utf8(&x.name),
                    value: Utf8(&x.value),
                    signature: x.signature.as_deref().map(Utf8),
                })
                .collect::<Vec<_>>();
            conn.send.write(&LoginFinished {
                game_profile: GameProfileRef {
                    id: resp.id,
                    name: Utf8(&profile.name),
                    properties: PropertyMapRef(List::Borrowed(&properties)),
                },
                session_id: resp.id,
            });
            conn.profile = Some(profile);
            conn.state = NetworkState::Login(LoginState::Switch);
        }
        _ => {
            debug!("authentication failed entity={user_data} {}", oserr(result));
            if conn.state == NetworkState::Login(LoginState::Auth) {
                conn.send.write(&LoginDisconnect {
                    reason: ComponentJson(Utf8(
                        "{\"translate\":\"multiplayer.disconnect.unverified_username\"}",
                    )),
                });
            }
            conn.state = NetworkState::Disconnect;
        }
    }

    if let NetworkState::Disconnect = conn.state
        && conn.send.is_empty()
        && conn.send_op.is_none()
    {
        conn.state = NetworkState::Close;
    }
    if let NetworkState::Close = conn.state {
        on_close(false, conn, &mut nw.ext, &mut nw.backlog, sq, user_data);
        return;
    }
    if !conn.send.is_empty()
        && conn.send_op.is_none()
        && let Some(so) = conn.so.as_ref()
    {
        unsafe {
            let n = ext(ExtOp::Send, &mut nw.ext, user_data);
            let buf = conn.send.flush();
            op(
                opcode::Send::new(fd(so), buf.as_ptr(), buf.len() as u32).build(),
                n,
                sq,
                &mut nw.backlog,
            );
            conn.send_op = OpData::new(n);
        }
    }
}

trait H {
    fn handle(&mut self, packet: &[u8]) -> core::result::Result<(), mser::Error>;
    fn can_read(&self) -> bool;
}

impl H for handshake::Handler<'_> {
    fn handle(&mut self, packet: &[u8]) -> core::result::Result<(), mser::Error> {
        <Self as haya_protocol::serverbound::HandshakeHandler>::handle(
            self,
            mser::Reader::new(packet),
        )
    }

    fn can_read(&self) -> bool {
        matches!(*self.state, NetworkState::Handshake)
    }
}

impl H for status::Handler<'_, '_> {
    fn handle(&mut self, packet: &[u8]) -> core::result::Result<(), mser::Error> {
        <Self as haya_protocol::serverbound::StatusHandler>::handle(self, mser::Reader::new(packet))
    }

    fn can_read(&self) -> bool {
        true
    }
}

impl H for login::Handler<'_> {
    fn handle(&mut self, packet: &[u8]) -> core::result::Result<(), mser::Error> {
        <Self as haya_protocol::serverbound::LoginHandler>::handle(self, mser::Reader::new(packet))
    }

    fn can_read(&self) -> bool {
        matches!(self.conn.state, NetworkState::Login(..))
    }
}
