use crate::net::packet::PacketWriter;
use haya_protocol::clientbound::ping::{PongResponse, StatusPongResponse};
use haya_protocol::clientbound::status::StatusResponse;
use haya_protocol::serverbound::{StatusHandler, ping, status};
use mser::Utf8;

pub struct Handler<'a, 'b> {
    pub w: &'a mut PacketWriter,
    pub status: &'b str,
}

impl StatusHandler for Handler<'_, '_> {
    fn status_request(&mut self, _: status::StatusRequest) {
        self.w.write(&StatusResponse {
            status: Utf8(self.status),
        });
    }

    fn ping_request(&mut self, packet: ping::StatusPingRequest) {
        self.w.write(&StatusPongResponse(PongResponse {
            time: packet.0.time,
        }));
    }
}

pub fn create_status(
    s: &mut String,
    max_players: u32,
    online: u32,
    motd: &str,
    enforces_secure_chat: bool,
) {
    let mut i = itoa::Buffer::new();
    s.clear();
    *s += "{\"version\":{\"name\":\"";
    *s += minecraft_data::NAME_VERSION;
    *s += "\",\"protocol\":";
    *s += i.format(minecraft_data::PROTOCOL_VERSION);
    *s += "},\"players\":{\"max\":";
    *s += i.format(max_players);
    *s += ",\"online\":";
    *s += i.format(online);
    *s += ",\"sample\":";
    *s += "[]";
    *s += "},\"description\":";
    *s += motd;
    *s += ",\"enforcesSecureChat\":";
    *s += if enforces_secure_chat {
        "true}"
    } else {
        "false}"
    };
}
