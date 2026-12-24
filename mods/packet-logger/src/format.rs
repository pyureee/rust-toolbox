//! Bounded FlatBuffers reader/writer for the original PacketLog schema. Files
//! remain interoperable without a JS/FlatBuffers runtime or generated helpers.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Packet {
    pub code: u16,
    pub name: String,
    pub version: u32,
    pub fake: bool,
    pub data: Vec<u8>,
    pub timestamp: u64,
}
const MAX_FILE: usize = 256 * 1024 * 1024;
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn bytes(&self, at: usize, len: usize) -> Result<&'a [u8]> {
        let end = at.checked_add(len).context("Log offset overflow")?;
        self.0.get(at..end).context("Truncated packet log")
    }
    fn u16(&self, at: usize) -> Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(at, 2)?.try_into()?))
    }
    fn u32(&self, at: usize) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(at, 4)?.try_into()?))
    }
    fn u64(&self, at: usize) -> Result<u64> {
        Ok(u64::from_le_bytes(self.bytes(at, 8)?.try_into()?))
    }
    fn offset(&self, at: usize) -> Result<usize> {
        let offset = self.u32(at)? as usize;
        ensure!(offset >= 4, "Invalid forward log offset");
        let target = at.checked_add(offset).context("Log offset overflow")?;
        self.bytes(target, 4)?;
        Ok(target)
    }
    fn field(&self, table: usize, slot: usize, size: usize) -> Result<Option<usize>> {
        self.bytes(table, 4)?;
        let back = self.u32(table)? as i32;
        let vtable =
            usize::try_from(table as i64 - i64::from(back)).context("Invalid log vtable offset")?;
        let length = usize::from(self.u16(vtable)?);
        let object = usize::from(self.u16(vtable + 2)?);
        ensure!(
            length >= 4 && length % 2 == 0 && object >= 4,
            "Invalid log table"
        );
        self.bytes(vtable, length)?;
        self.bytes(table, object)?;
        let location = 4 + 2 * slot;
        if location + 2 > length {
            return Ok(None);
        }
        let offset = usize::from(self.u16(vtable + location)?);
        if offset == 0 {
            return Ok(None);
        }
        ensure!(
            offset >= 4 && offset.checked_add(size).is_some_and(|end| end <= object),
            "Log field escapes its table"
        );
        Ok(Some(table + offset))
    }
    fn vector(&self, at: usize, width: usize) -> Result<(usize, usize)> {
        let vector = self.offset(at)?;
        let count = self.u32(vector)? as usize;
        let length = count.checked_mul(width).context("Log vector overflow")?;
        self.bytes(vector + 4, length)?;
        Ok((vector + 4, count))
    }
    fn string(&self, at: usize) -> Result<String> {
        let (start, length) = self.vector(at, 1)?;
        ensure!(
            self.bytes(start + length, 1)?[0] == 0,
            "Unterminated log string"
        );
        Ok(std::str::from_utf8(self.bytes(start, length)?)?.to_owned())
    }
}
pub fn decode(bytes: &[u8]) -> Result<Vec<Packet>> {
    ensure!(bytes.len() <= MAX_FILE, "Packet log exceeds the file limit");
    let reader = Reader(bytes);
    let root = reader.offset(0)?;
    let Some(field) = reader.field(root, 0, 4)? else {
        return Ok(vec![]);
    };
    let (vector, count) = reader.vector(field, 4)?;
    let mut expanded = count
        .checked_mul(std::mem::size_of::<Packet>())
        .context("Log expansion overflow")?;
    ensure!(expanded <= MAX_FILE, "Too many packets in log");
    let mut packets = Vec::with_capacity(count.min(4096));
    for index in 0..count {
        let table = reader.offset(vector + index * 4)?;
        let code = reader
            .field(table, 0, 2)?
            .map(|at| reader.u16(at))
            .transpose()?
            .unwrap_or(0);
        let name = reader
            .field(table, 1, 4)?
            .map(|at| reader.string(at))
            .transpose()?
            .unwrap_or_default();
        let version = reader
            .field(table, 2, 2)?
            .map(|at| reader.u16(at))
            .transpose()?
            .unwrap_or(0);
        let fake = reader
            .field(table, 3, 1)?
            .map(|at| reader.bytes(at, 1).map(|v| v[0] != 0))
            .transpose()?
            .unwrap_or(false);
        let data = if let Some(field) = reader.field(table, 4, 4)? {
            let (at, len) = reader.vector(field, 1)?;
            expanded = expanded
                .checked_add(len)
                .context("Log expansion overflow")?;
            ensure!(expanded <= MAX_FILE, "Decoded log exceeds the memory limit");
            reader.bytes(at, len)?.to_vec()
        } else {
            vec![]
        };
        expanded = expanded
            .checked_add(name.len())
            .context("Log expansion overflow")?;
        ensure!(expanded <= MAX_FILE, "Decoded log exceeds the memory limit");
        let timestamp = reader
            .field(table, 5, 8)?
            .map(|at| reader.u64(at))
            .transpose()?
            .unwrap_or(0);
        packets.push(Packet {
            code,
            name,
            version: u32::from(version),
            fake,
            data,
            timestamp,
        });
    }
    Ok(packets)
}
struct Writer(Vec<u8>);
impl Writer {
    fn reserve(&mut self, len: usize) -> Result<usize> {
        let at = self.0.len();
        let length = at.checked_add(len).context("Log size overflow")?;
        ensure!(length <= MAX_FILE, "Packet log exceeds the file limit");
        self.0.resize(length, 0);
        Ok(at)
    }
    fn align(&mut self, width: usize) -> Result<()> {
        let padding = (width - self.0.len() % width) % width;
        self.reserve(padding)?;
        Ok(())
    }
    fn u16(&mut self, at: usize, value: u16) {
        self.0[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }
    fn u32(&mut self, at: usize, value: u32) {
        self.0[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn offset(&mut self, at: usize, target: usize) -> Result<()> {
        self.u32(
            at,
            u32::try_from(
                target
                    .checked_sub(at)
                    .context("Invalid log builder offset")?,
            )?,
        );
        Ok(())
    }
    fn vector(&mut self, bytes: &[u8], string: bool) -> Result<usize> {
        self.align(4)?;
        let at = self.reserve(4 + bytes.len() + usize::from(string))?;
        self.u32(at, u32::try_from(bytes.len())?);
        self.0[at + 4..at + 4 + bytes.len()].copy_from_slice(bytes);
        Ok(at)
    }
}
pub fn encode(packets: &[Packet]) -> Result<Vec<u8>> {
    let mut writer = Writer(vec![0; 4]);
    let vtable = writer.reserve(6)?;
    writer.u16(vtable, 6);
    writer.u16(vtable + 2, 8);
    writer.u16(vtable + 4, 4);
    writer.align(4)?;
    let root = writer.reserve(8)?;
    writer.u32(root, u32::try_from(root - vtable)?);
    writer.offset(0, root)?;
    writer.align(4)?;
    let vector = writer.reserve(
        4 + packets
            .len()
            .checked_mul(4)
            .context("Too many log packets")?,
    )?;
    writer.u32(vector, u32::try_from(packets.len())?);
    writer.offset(root + 4, vector)?;
    for (index, packet) in packets.iter().enumerate() {
        writer.align(2)?;
        let vtable = writer.reserve(16)?;
        writer.u16(vtable, 16);
        writer.u16(vtable + 2, 32);
        for (slot, offset) in [4, 8, 6, 24, 12, 16].into_iter().enumerate() {
            writer.u16(vtable + 4 + slot * 2, offset);
        }
        writer.align(8)?;
        let table = writer.reserve(32)?;
        writer.u32(table, u32::try_from(table - vtable)?);
        writer.offset(vector + 4 + index * 4, table)?;
        writer.u16(table + 4, packet.code);
        writer.u16(table + 6, packet.version as u16);
        writer.0[table + 16..table + 24].copy_from_slice(&packet.timestamp.to_le_bytes());
        writer.0[table + 24] = u8::from(packet.fake);
        let name = writer.vector(packet.name.as_bytes(), true)?;
        writer.offset(table + 8, name)?;
        let data = writer.vector(&packet.data, false)?;
        writer.offset(table + 12, data)?;
    }
    Ok(writer.0)
}
