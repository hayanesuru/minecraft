use crate::net::op_data::OpData;
use crate::net::packet::{PacketReader, PacketWriter};
use crate::net::{
    Connection, ConnectionAndCodec, ExtOp, NetworkState, NetworkWorker, accept, ext, fd, op, oserr,
};
use core::net::{Ipv6Addr, SocketAddr};
use io_uring::{cqueue, opcode, squeue};
use std::net::TcpStream;
use std::os::fd::FromRawFd;

pub fn handle_accept(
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
        recv_op: OpData::NONE,
        send_op: OpData::NONE,
        challenge: [0; 4],
        unique_id: nw.next_id,
        has_joined: None,
    };
    nw.next_id += 1;
    let conn = ConnectionAndCodec {
        recv: PacketReader::new(Vec::new()),
        send: PacketWriter::new(Vec::new()),
        conn: c,
    };
    info!(
        "accept ip={}, port={}, entity={}",
        conn.conn.ip, conn.conn.port, k
    );
    entry.insert(conn);
}
