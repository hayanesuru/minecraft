use crate::net::op_data::OpData;
use crate::net::{Connection, ExtOp, NetworkWorker, ext, op, oserr};
use alloc::collections::VecDeque;
use io_uring::types::Fd;
use io_uring::{opcode, squeue};
use slab::Slab;
use std::os::fd::IntoRawFd;

pub fn want_close(r: OpData, w: OpData) -> bool {
    r.is_none() && !r.running() && w.is_none() && !w.running()
}

pub fn handle_cancel_recv(
    nw: &mut NetworkWorker,
    sq: &mut squeue::SubmissionQueue,
    user_data: u64,
    result: i32,
) {
    if result < 0 {
        error!("cancel recv failed entity={user_data} {}", oserr(result));
    }
    let conn2 = match nw.connections.get_mut(user_data as usize) {
        Some(x) => x,
        None => {
            warn!("invalid key entity={user_data}");
            return;
        }
    };
    let conn = &mut conn2.conn;

    conn.recv_op.cancel();
    if want_close(conn.recv_op, conn.send_op)
        && let Some(so) = conn.so.take()
    {
        let n = ext(ExtOp::Close, &mut nw.ext, user_data);
        unsafe {
            op(
                opcode::Close::new(Fd(so.into_raw_fd())).build(),
                n,
                sq,
                &mut nw.backlog,
            );
        }
    }
}

pub fn handle_cancel_send(
    nw: &mut NetworkWorker,
    sq: &mut squeue::SubmissionQueue,
    user_data: u64,
    result: i32,
) {
    if result < 0 {
        error!("cancel send {}", oserr(result));
    }
    let conn2 = match nw.connections.get_mut(user_data as usize) {
        Some(x) => x,
        None => {
            warn!("invalid key entity={user_data}");
            return;
        }
    };
    let conn = &mut conn2.conn;
    conn.send_op.cancel();
    if want_close(conn.recv_op, conn.send_op)
        && let Some(so) = conn.so.take()
    {
        unsafe {
            let n = ext(ExtOp::Close, &mut nw.ext, user_data);
            op(
                opcode::Close::new(Fd(so.into_raw_fd())).build(),
                n,
                sq,
                &mut nw.backlog,
            );
        }
    }
}

pub fn on_close(
    closing: bool,
    conn: &mut Connection,
    e: &mut Slab<(u64, ExtOp)>,
    backlog: &mut VecDeque<squeue::Entry>,
    sq: &mut squeue::SubmissionQueue,
    user_data: u64,
) {
    if !closing && let Some(recv) = conn.recv_op.get() {
        unsafe {
            op(
                opcode::AsyncCancel::new(recv).build(),
                ext(ExtOp::CancelRecv, e, user_data),
                sq,
                backlog,
            );
        }
    }
    if !closing && let Some(send) = conn.send_op.get() {
        unsafe {
            op(
                opcode::AsyncCancel::new(send).build(),
                ext(ExtOp::CancelSend, e, user_data),
                sq,
                backlog,
            );
        }
    }
    if want_close(conn.recv_op, conn.send_op)
        && let Some(so) = conn.so.take()
    {
        let n = ext(ExtOp::Close, e, user_data);
        unsafe {
            op(
                opcode::Close::new(Fd(so.into_raw_fd())).build(),
                n,
                sq,
                backlog,
            );
        }
    }
}

pub fn handle_close(nw: &mut NetworkWorker, user_data: u64, result: i32) {
    match nw.connections.try_remove(user_data as usize) {
        Some(x) => x,
        None => {
            warn!("invalid key entity={user_data}");
            return;
        }
    };
    if result < 0 {
        warn!("close failed entity={user_data} {}", oserr(result));
    } else {
        info!("remove connection entity={user_data}");
    }
}
