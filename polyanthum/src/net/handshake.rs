use crate::net::{LoginState, NetworkState};
use haya_protocol::serverbound::{HandshakeHandler, handshake};

pub struct Handler<'a> {
    pub state: &'a mut NetworkState,
    pub allow_transfer: bool,
}

impl HandshakeHandler for Handler<'_> {
    fn intention(&mut self, packet: handshake::Intention<'_>) {
        debug!(
            "{} {:?} {} {}",
            packet.host_name.0, packet.intention, packet.port, packet.protocol_version.0
        );
        *self.state = match packet.intention {
            handshake::ClientIntent::Status => NetworkState::Status,
            handshake::ClientIntent::Login => NetworkState::Login(LoginState::Hello),
            handshake::ClientIntent::Transfer => {
                if self.allow_transfer {
                    NetworkState::Login(LoginState::Hello)
                } else {
                    NetworkState::Disconnect
                }
            }
        }
    }
}
