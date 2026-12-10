use crate::http::{HasJoined, Task};
use crate::net::{Connection, EXT, ExtOp, LoginState, NetworkState, PacketSender, ext};
use crate::rng::WyRand;
use alloc::sync::Arc;
use haya_collection::List;
use haya_nbt::StringTag;
use haya_protocol::ComponentJson;
use haya_protocol::clientbound::login::{Hello, LoginCompression, LoginDisconnect, LoginFinished};
use haya_protocol::profile::{
    GameProfile, GameProfileRef, PlayerSkinPatch, PropertyMap, PropertyMapRef,
};
use haya_protocol::serverbound::{LoginHandler, cookie, login};
use haya_str::HayaStr;
use io_uring::types::Fd;
use md5::Digest;
use mser::{ByteArray, Utf8};
use sha1::Sha1;
use slab::Slab;
use std::sync::{OnceLock, mpsc};
use uuid::Uuid;

pub struct Handler<'a> {
    pub conn: &'a mut Connection,
    pub rng: &'a mut WyRand,
    pub der: &'a [u8],
    pub key: &'a rsa::PrivateKey,
    pub secret_key: &'a mut Option<[u8; 16]>,
    pub enable_compress: &'a mut bool,
    pub http: &'a mpsc::Sender<Task>,
    pub online_mode: bool,
    pub threshold: i32,
    pub fd: Fd,
    pub ext: &'a mut Slab<(u64, ExtOp)>,
    pub user_data: u64,
    pub w: PacketSender<'a>,
}

#[must_use]
fn validate_name(n: &str) -> bool {
    (3_usize..=16).contains(&n.len())
        && n.as_bytes()
            .iter()
            .all(|&x| x.is_ascii_alphanumeric() || x == b'_')
}

fn offline_uuid(name: &str) -> Uuid {
    let p = "OfflinePlayer:";
    let mut s = HayaStr::new();
    if s.try_extend(p).is_ok() && s.try_extend(name).is_ok() {
        let b = <md5::Md5 as md5::Digest>::digest(s.as_bytes());
        return uuid::Builder::from_md5_bytes(b.into()).into_uuid();
    }
    let mut buf = String::with_capacity(p.len() + name.len());
    buf.push_str(p);
    buf.push_str(name);
    let b = <md5::Md5 as md5::Digest>::digest(buf.as_bytes());
    uuid::Builder::from_md5_bytes(b.into()).into_uuid()
}

impl LoginHandler for Handler<'_> {
    fn hello(
        &mut self,
        login::Hello {
            name,
            profile_id: _,
        }: login::Hello<'_>,
    ) {
        if self.conn.state != NetworkState::Login(LoginState::Hello) {
            self.w.write(&LoginDisconnect {
                reason: ComponentJson(Utf8("{\"text\":\"invalid state\"}")),
            });
            self.conn.state = NetworkState::Disconnect;
            return;
        }
        let name1 = name.0;
        if !validate_name(name1) {
            debug!("invalid name {name1}");
            self.w.write(&LoginDisconnect {
                reason: ComponentJson(Utf8(
                    "{\"translate\":\"multiplayer.disconnect.illegal_characters\"}",
                )),
            });
            self.conn.state = NetworkState::Disconnect;
            return;
        }

        if !self.online_mode {
            let profile = GameProfile {
                name: StringTag::from_utf8(name1),
                id: offline_uuid(name1),
                properties: PropertyMap(Vec::new()),
                patch: PlayerSkinPatch {
                    texture: None,
                    cape: None,
                    elytra: None,
                    model: None,
                },
            };
            self.conn.state = NetworkState::Login(LoginState::Switch);
            if self.threshold >= 0 {
                self.w.write(&LoginCompression {
                    compression_threshold: self.threshold as u32,
                });
                self.w.w.enable_compress(self.threshold);
                *self.enable_compress = true;
            }
            self.w.write(&LoginFinished {
                game_profile: GameProfileRef {
                    id: profile.id,
                    name: Utf8(name1),
                    properties: PropertyMapRef(List::Borrowed(&[])),
                },
                session_id: profile.id,
            });
            self.conn.profile = Some(profile);
            return;
        }

        // replaced by the authenticated profile once the session server
        // responds
        self.conn.profile = Some(GameProfile {
            name: StringTag::from_utf8(name1),
            id: Uuid::nil(),
            properties: PropertyMap(Vec::new()),
            patch: PlayerSkinPatch {
                texture: None,
                cape: None,
                elytra: None,
                model: None,
            },
        });
        self.conn.state = NetworkState::Login(LoginState::Key);
        self.conn.challenge = (self.rng.next() as u32).to_be_bytes();
        self.w.write(&Hello {
            server_id: Utf8(""),
            public_key: ByteArray(self.der),
            challenge: ByteArray(&self.conn.challenge),
            should_authenticate: true,
        });
    }

    fn key(
        &mut self,
        login::Key {
            key_bytes,
            encrypted_challenge,
        }: login::Key<'_>,
    ) {
        if !matches!(self.conn.state, NetworkState::Login(LoginState::Key)) {
            self.w.write(&LoginDisconnect {
                reason: ComponentJson(Utf8("{\"text\":\"invalid state\"}")),
            });
            self.conn.state = NetworkState::Disconnect;
            return;
        }
        let name = match self.conn.profile.as_ref() {
            Some(x) => &*x.name,
            None => {
                self.conn.state = NetworkState::Disconnect;
                return;
            }
        };
        let mut rng = rand::rng();
        let key = match self.key.pkcs1v15_decrypt_with_rng(&mut rng, key_bytes.0) {
            Ok(x) => x,
            Err(_) => {
                self.conn.state = NetworkState::Disconnect;
                return;
            }
        };
        let challenge = match self
            .key
            .pkcs1v15_decrypt_with_rng(&mut rng, encrypted_challenge.0)
        {
            Ok(x) => x,
            Err(_) => {
                self.conn.state = NetworkState::Disconnect;
                return;
            }
        };
        if !challenge.as_slice().eq(&self.conn.challenge) {
            self.conn.state = NetworkState::Disconnect;
            return;
        }
        let secret_key = match key.as_array::<16>() {
            Some(x) => *x,
            None => {
                self.conn.state = NetworkState::Disconnect;
                return;
            }
        };
        *self.secret_key = Some(secret_key);
        let mut h = Sha1::new();
        h.update(secret_key.as_slice());
        h.update(self.der);
        let hash = h.finalize();
        let mut buf = [0u8; 41];
        let dig =
            unsafe { core::str::from_utf8_unchecked(auth_digest(&mut hash.into(), &mut buf)) };
        let user_data = self.user_data;
        let cb = Arc::new(OnceLock::new());
        let op = ext(ExtOp::HasJoined, self.ext, user_data);
        let x = self.http.send(Task::HasJoined(HasJoined {
            username: name.to_owned().into_boxed_str(),
            server_id: dig.to_owned().into_boxed_str(),
            fd: self.fd,
            user_data: op,
            cb: Arc::downgrade(&cb),
            id: self.conn.unique_id,
        }));
        self.conn.state = match x {
            Ok(_) => {
                self.conn.has_joined = Some(cb);
                NetworkState::Login(LoginState::Auth)
            }
            Err(e) => {
                error!("{e}");
                let _ = self.ext.try_remove((op & !EXT) as usize);
                NetworkState::Disconnect
            }
        };
    }

    fn custom_query_answer(&mut self, _: login::CustomQueryAnswer<'_>) {
        debug!("unexpected custom_query_answer");
        self.w.write(&LoginDisconnect {
            reason: ComponentJson(Utf8("{\"text\":\"not yet implemented\"}")),
        });
        self.conn.state = NetworkState::Disconnect;
    }

    fn login_acknowledged(&mut self, _: login::LoginAcknowledged) {
        if !matches!(self.conn.state, NetworkState::Login(LoginState::Switch)) {
            self.w.write(&LoginDisconnect {
                reason: ComponentJson(Utf8("{\"text\":\"invalid state\"}")),
            });
            self.conn.state = NetworkState::Disconnect;
            return;
        }
        self.conn.state = NetworkState::Configuration;
    }

    fn cookie_response(&mut self, _: cookie::LoginCookieResponse<'_>) {
        debug!("unexpected cookie_response");
        self.w.write(&LoginDisconnect {
            reason: ComponentJson(Utf8("{\"text\":\"not yet implemented\"}")),
        });
        self.conn.state = NetworkState::Disconnect;
    }
}

fn auth_digest<'a>(bytes: &mut [u8; 20], b: &'a mut [u8; 41]) -> &'a [u8] {
    if bytes.is_empty() {
        b[0] = b'0';
        return &b[0..1];
    }
    let mut i = 0;
    if (bytes[0] & 0x80) != 0 {
        let mut carry = true;
        for b in bytes.iter_mut().rev() {
            let (v, c) = (!*b).overflowing_add(carry as u8);
            *b = v;
            carry = c;
        }
        unsafe {
            *b.get_unchecked_mut(i) = b'-';
        }
        i += 1;
    }
    let s = i;
    for (c1, c2) in bytes.iter().map(|x| haya_str::u8_to_hex(*x)) {
        if !(s == i && c1 == b'0') {
            unsafe { *b.get_unchecked_mut(i) = c1 }
            i += 1;
        }
        if !(s == i && c2 == b'0') {
            unsafe { *b.get_unchecked_mut(i) = c2 }
            i += 1;
        }
    }
    if s == i {
        unsafe {
            *b.get_unchecked_mut(i) = b'0';
        }
        i += 1;
    }
    unsafe { b.get_unchecked(0..i) }
}
