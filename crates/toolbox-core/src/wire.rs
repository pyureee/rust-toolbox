use crate::crypto::{PacketBuffer, Session};
use anyhow::{bail, ensure, Result};
use std::collections::VecDeque;

/// An unencrypted handshake chunk or a complete decoded packet.
pub struct WireAction {
    pub incoming: bool,
    pub handshake: bool,
    pub data: Vec<u8>,
}

/// Connection stream state shared by the Rust runtime and the Node compatibility adapter.
/// Callback execution stays outside this object so synchronous mod sends may re-enter it.
pub struct WireSession {
    phase: i32,
    client_keys: usize,
    session: Session,
    client_session: Option<Session>,
    pending_server: VecDeque<u8>,
    pending_client: VecDeque<u8>,
    server_packets: PacketBuffer,
    client_packets: PacketBuffer,
    failed: bool,
}

impl WireSession {
    pub fn new(protocol_version: u32, major_patch_version: u32) -> Self {
        Self {
            phase: -1,
            client_keys: 0,
            session: Session::new(protocol_version, major_patch_version),
            client_session: None,
            pending_server: VecDeque::new(),
            pending_client: VecDeque::new(),
            server_packets: PacketBuffer::new(),
            client_packets: PacketBuffer::new(),
            failed: false,
        }
    }

    pub fn state(&self) -> i32 {
        if self.failed {
            3
        } else {
            self.phase
        }
    }

    pub fn feed_server(&mut self, data: &[u8]) -> Result<Vec<WireAction>> {
        let mut actions = Vec::new();
        self.feed_into(true, data, &mut actions)?;
        Ok(actions)
    }

    pub fn feed_client(&mut self, data: &[u8]) -> Result<Vec<WireAction>> {
        let mut actions = Vec::new();
        self.feed_into(false, data, &mut actions)?;
        Ok(actions)
    }

    pub fn feed_server_owned(&mut self, data: Vec<u8>) -> Result<Vec<WireAction>> {
        let mut actions = Vec::new();
        self.feed_owned_into(true, data, &mut actions)?;
        Ok(actions)
    }

    pub fn feed_client_owned(&mut self, data: Vec<u8>) -> Result<Vec<WireAction>> {
        let mut actions = Vec::new();
        self.feed_owned_into(false, data, &mut actions)?;
        Ok(actions)
    }

    pub fn feed_into(
        &mut self,
        incoming: bool,
        data: &[u8],
        actions: &mut Vec<WireAction>,
    ) -> Result<()> {
        ensure!(!self.failed, "Connection stream has failed");
        if self.phase == 2 {
            if let Err(error) = self.decode(incoming, data.to_vec(), actions) {
                self.failed = true;
                return Err(error);
            }
            return Ok(());
        }
        let pending = if incoming {
            &mut self.pending_server
        } else {
            &mut self.pending_client
        };
        pending.extend(data);
        let result = self.drain_into(actions);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    pub fn feed_owned_into(
        &mut self,
        incoming: bool,
        data: Vec<u8>,
        actions: &mut Vec<WireAction>,
    ) -> Result<()> {
        ensure!(!self.failed, "Connection stream has failed");
        if self.phase == 2 {
            if let Err(error) = self.decode(incoming, data, actions) {
                self.failed = true;
                return Err(error);
            }
            return Ok(());
        }
        self.feed_into(incoming, &data, actions)
    }

    /// Processes a caller-owned buffer in place, leaving it reusable when framing
    /// copies or buffers its contents instead of taking ownership of a single packet.
    pub fn feed_in_place_into(
        &mut self,
        incoming: bool,
        data: &mut Vec<u8>,
        actions: &mut Vec<WireAction>,
    ) -> Result<()> {
        ensure!(!self.failed, "Connection stream has failed");
        if self.phase == 2 {
            let result = (|| -> Result<()> {
                let buffer = if incoming {
                    self.session.apply_from_server(data);
                    &mut self.server_packets
                } else {
                    self.client_session
                        .as_mut()
                        .unwrap()
                        .apply_from_client(data);
                    &mut self.client_packets
                };
                if buffer.is_empty()
                    && data.len() >= 4
                    && usize::from(u16::from_le_bytes([data[0], data[1]])) == data.len()
                {
                    actions.push(WireAction {
                        incoming,
                        handshake: false,
                        data: std::mem::take(data),
                    });
                    return Ok(());
                }
                buffer.write(data)?;
                while let Some(packet) = buffer.read() {
                    actions.push(WireAction {
                        incoming,
                        handshake: false,
                        data: packet,
                    });
                }
                Ok(())
            })();
            if result.is_err() {
                self.failed = true;
            }
            return result;
        }
        self.feed_into(incoming, data, actions)
    }

    fn drain_into(&mut self, actions: &mut Vec<WireAction>) -> Result<()> {
        loop {
            match self.phase {
                -1 if self.pending_server.len() >= 4 => {
                    let data: Vec<_> = self.pending_server.drain(..4).collect();
                    ensure!(data == [1, 0, 0, 0], "Invalid server handshake marker");
                    actions.push(WireAction {
                        incoming: true,
                        handshake: true,
                        data,
                    });
                    self.phase = 0;
                }
                0 | 1 => {
                    let slot = self.phase as usize;
                    if self.client_keys == slot && self.pending_client.len() >= 128 {
                        let data: Vec<_> = self.pending_client.drain(..128).collect();
                        self.session.client_keys[slot].copy_from_slice(&data);
                        self.client_keys += 1;
                        actions.push(WireAction {
                            incoming: false,
                            handshake: true,
                            data,
                        });
                    } else if self.client_keys > slot && self.pending_server.len() >= 128 {
                        let data: Vec<_> = self.pending_server.drain(..128).collect();
                        self.session.server_keys[slot].copy_from_slice(&data);
                        actions.push(WireAction {
                            incoming: true,
                            handshake: true,
                            data,
                        });
                        self.phase += 1;
                        if self.phase == 2 {
                            self.session.init();
                            self.client_session = Some(self.session.clone_keys());
                        }
                    } else {
                        break;
                    }
                }
                2 => {
                    let server = self.pending_server.drain(..).collect();
                    self.decode(true, server, actions)?;
                    let client = self.pending_client.drain(..).collect();
                    self.decode(false, client, actions)?;
                    break;
                }
                _ => break,
            }
        }
        if self.phase < 2
            && (self.pending_server.len() > 0x10000 || self.pending_client.len() > 0x10000)
        {
            bail!("Handshake input exceeds maximum buffered size");
        }
        Ok(())
    }

    pub fn encode(&mut self, incoming: bool, data: &[u8]) -> Result<Vec<u8>> {
        let mut wire = data.to_vec();
        self.encode_in_place(incoming, &mut wire)?;
        Ok(wire)
    }

    pub fn encode_into(&mut self, incoming: bool, data: &[u8], out: &mut Vec<u8>) -> Result<()> {
        let start = out.len();
        out.extend_from_slice(data);
        if let Err(err) = self.encode_in_place(incoming, &mut out[start..]) {
            out.truncate(start);
            return Err(err);
        }
        Ok(())
    }

    fn decode(
        &mut self,
        incoming: bool,
        mut data: Vec<u8>,
        actions: &mut Vec<WireAction>,
    ) -> Result<()> {
        let buffer = if incoming {
            self.session.apply_from_server(&mut data);
            &mut self.server_packets
        } else {
            self.client_session
                .as_mut()
                .unwrap()
                .apply_from_client(&mut data);
            &mut self.client_packets
        };
        if buffer.is_empty()
            && data.len() >= 4
            && usize::from(u16::from_le_bytes([data[0], data[1]])) == data.len()
        {
            actions.push(WireAction {
                incoming,
                handshake: false,
                data,
            });
            return Ok(());
        }
        buffer.write(&data)?;
        while let Some(data) = buffer.read() {
            actions.push(WireAction {
                incoming,
                handshake: false,
                data,
            });
        }
        Ok(())
    }

    /// Decrypt an owned caller buffer and retain it when it is already a complete frame.
    /// Other input is accumulated by the framer and returned through take_packets.
    pub fn decode_in_place(&mut self, incoming: bool, data: &mut [u8]) -> Result<bool> {
        ensure!(
            !self.failed && self.phase == 2,
            "Connection handshake is incomplete"
        );
        let buffer = if incoming {
            self.session.apply_from_server(data);
            &mut self.server_packets
        } else {
            self.client_session
                .as_mut()
                .unwrap()
                .apply_from_client(data);
            &mut self.client_packets
        };
        if buffer.is_empty()
            && data.len() >= 4
            && usize::from(u16::from_le_bytes([data[0], data[1]])) == data.len()
        {
            return Ok(true);
        }
        if let Err(error) = buffer.write(data) {
            self.failed = true;
            return Err(error);
        }
        Ok(false)
    }

    pub fn take_packets(&mut self, incoming: bool) -> Vec<Vec<u8>> {
        let buffer = if incoming {
            &mut self.server_packets
        } else {
            &mut self.client_packets
        };
        let mut packets = Vec::new();
        while let Some(packet) = buffer.read() {
            packets.push(packet);
        }
        packets
    }

    pub fn encode_in_place(&mut self, incoming: bool, data: &mut [u8]) -> Result<()> {
        ensure!(
            !self.failed && self.phase == 2,
            "Connection handshake is incomplete"
        );
        ensure!(
            data.len() >= 4 && data.len() <= u16::MAX as usize,
            "Invalid outgoing packet size"
        );
        if incoming {
            self.client_session.as_mut().unwrap().apply_to_client(data);
        } else {
            self.session.apply_to_server(data);
        }
        Ok(())
    }
}
