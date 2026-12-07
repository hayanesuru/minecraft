use crate::net::{Connection, ExtOp, NetworkWorker, OpData, ext, fd, op, oserr};
use alloc::collections::VecDeque;
use io_uring::{opcode, squeue};
use slab::Slab;
use std::os::fd::IntoRawFd;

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

    conn.recv_op = OpData::NONE;
    if conn.send_op.is_none() && conn.close_op.is_none() {
        let n = ext(ExtOp::Close, &mut nw.ext, user_data);
        unsafe {
            op(
                opcode::Close::new(fd(&conn.so)).build(),
                n,
                sq,
                &mut nw.backlog,
            );
        }
        conn.close_op = OpData::new(n);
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
    conn.send_op = OpData::NONE;
    if conn.recv_op.is_none() && conn.close_op.is_none() {
        unsafe {
            let n = ext(ExtOp::Close, &mut nw.ext, user_data);
            op(
                opcode::Close::new(fd(&conn.so)).build(),
                n,
                sq,
                &mut nw.backlog,
            );
            conn.close_op = OpData::new(n);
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
    if conn.recv_op.is_none() && conn.send_op.is_none() && conn.close_op.is_none() {
        let n = ext(ExtOp::Close, e, user_data);
        unsafe {
            op(opcode::Close::new(fd(&conn.so)).build(), n, sq, backlog);
        }
        conn.close_op = OpData::new(n);
    }
}

pub fn handle_close(nw: &mut NetworkWorker, user_data: u64, result: i32) {
    let conn = match nw.connections.try_remove(user_data as usize) {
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
        let _fd = conn.conn.so.into_raw_fd();
    }
}
