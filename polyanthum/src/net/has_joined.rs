use crate::net::cancel::on_close;
use crate::net::op_data::OpData;
use crate::net::{ExtOp, LoginState, NetworkState, NetworkWorker, ext, fd, op, oserr};
use alloc::sync::Arc;
use haya_collection::List;
use haya_protocol::ComponentJson;
use haya_protocol::clientbound::login::{LoginCompression, LoginDisconnect, LoginFinished};
use haya_protocol::profile::{
    GameProfile, GameProfileRef, PlayerSkinPatch, PropertyMapRef, PropertyRef,
};
use io_uring::{opcode, squeue};
use mser::Utf8;

pub fn handle_has_joined(
    nw: &mut NetworkWorker,
    sq: &mut squeue::SubmissionQueue,
    user_data: u64,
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

            if nw.c.network_compression_threshold >= 0 {
                conn2.send.write(
                    &LoginCompression {
                        compression_threshold: nw.c.network_compression_threshold as u32,
                    },
                    &mut nw.compressor,
                );
                conn2
                    .send
                    .enable_compress(nw.c.network_compression_threshold);
                conn2.recv.enable_compress();
            }

            conn2.send.write(
                &LoginFinished {
                    game_profile: GameProfileRef {
                        id: resp.id,
                        name: Utf8(&profile.name),
                        properties: PropertyMapRef(List::Borrowed(&properties)),
                    },
                    session_id: resp.id,
                },
                &mut nw.compressor,
            );
            conn.profile = Some(profile);

            conn.state = NetworkState::Login(LoginState::Switch);
        }
        _ => {
            debug!("authentication failed entity={user_data} {}", oserr(result));
            if conn.state == NetworkState::Login(LoginState::Auth) {
                conn2.send.write(
                    &LoginDisconnect {
                        reason: ComponentJson(Utf8(
                            "{\"translate\":\"multiplayer.disconnect.unverified_username\"}",
                        )),
                    },
                    &mut nw.compressor,
                );
            }
            conn.state = NetworkState::Disconnect;
        }
    }

    if let NetworkState::Disconnect = conn.state
        && conn2.send.is_empty()
        && conn.send_op.is_none()
    {
        conn.state = NetworkState::Close;
    }
    if let NetworkState::Close = conn.state {
        on_close(false, conn, &mut nw.ext, &mut nw.backlog, sq, user_data);
        return;
    }
    if !conn2.send.is_empty()
        && conn.send_op.is_none()
        && let Some(so) = conn.so.as_ref()
    {
        unsafe {
            let n = ext(ExtOp::Send, &mut nw.ext, user_data);
            let buf = conn2.send.flush();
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
