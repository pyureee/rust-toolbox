use anyhow::{bail, Context, Result};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

/// SHA-0 implementation matching `tera-network-proxy/lib/connection/encryption/sha0.js` byte-for-byte.
#[derive(Debug, Clone)]
pub struct Sha0 {
    digest: [u32; 5],
    block: [u8; 64],
    block_index: usize,
    length_high: u32,
    length_low: u32,
    computed: bool,
}

impl Default for Sha0 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha0 {
    pub fn new() -> Self {
        Self {
            digest: [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0],
            block: [0u8; 64],
            block_index: 0,
            length_high: 0,
            length_low: 0,
            computed: false,
        }
    }

    pub fn update(&mut self, buffer: &[u8]) {
        for &b in buffer {
            self.block[self.block_index] = b;
            self.block_index += 1;
            self.length_low = self.length_low.wrapping_add(8);
            if self.length_low == 0 {
                self.length_high = self.length_high.wrapping_add(1);
            }
            if self.block_index == 64 {
                self.process_message_block();
            }
        }
    }

    fn process_message_block(&mut self) {
        let mut w = [0u32; 80];
        for t in 0..16 {
            let off = t * 4;
            w[t] = u32::from_be_bytes([
                self.block[off],
                self.block[off + 1],
                self.block[off + 2],
                self.block[off + 3],
            ]);
        }
        for t in 16..80 {
            w[t] = w[t - 3] ^ w[t - 8] ^ w[t - 14] ^ w[t - 16];
        }

        let [mut a, mut b, mut c, mut d, mut e] = self.digest;
        for (t, &wt) in w.iter().enumerate() {
            let mut temp = a.rotate_left(5).wrapping_add(e).wrapping_add(wt);
            if t < 20 {
                temp = temp
                    .wrapping_add((b & c) | ((!b) & d))
                    .wrapping_add(0x5A827999);
            } else if t < 40 {
                temp = temp.wrapping_add(b ^ c ^ d).wrapping_add(0x6ED9EBA1);
            } else if t < 60 {
                temp = temp
                    .wrapping_add((b & c) | (b & d) | (c & d))
                    .wrapping_add(0x8F1BBCDC);
            } else {
                temp = temp.wrapping_add(b ^ c ^ d).wrapping_add(0xCA62C1D6);
            }
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        self.digest[0] = self.digest[0].wrapping_add(a);
        self.digest[1] = self.digest[1].wrapping_add(b);
        self.digest[2] = self.digest[2].wrapping_add(c);
        self.digest[3] = self.digest[3].wrapping_add(d);
        self.digest[4] = self.digest[4].wrapping_add(e);
        self.block_index = 0;
    }

    fn pad_message(&mut self) {
        self.block[self.block_index] = 0x80;
        self.block_index += 1;

        if self.block_index > 56 {
            self.block[self.block_index..64].fill(0);
            self.process_message_block();
        }
        if self.block_index < 56 {
            self.block[self.block_index..56].fill(0);
        }

        self.block[56..60].copy_from_slice(&self.length_high.to_be_bytes());
        self.block[60..64].copy_from_slice(&self.length_low.to_be_bytes());
        self.process_message_block();
    }

    pub fn hash(&mut self) -> [u8; 20] {
        if !self.computed {
            self.pad_message();
            self.computed = true;
        }
        let mut out = [0u8; 20];
        for (t, &word) in self.digest.iter().enumerate() {
            out[t * 4..t * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    pub fn digest_words(&mut self) -> [u32; 5] {
        if !self.computed {
            self.pad_message();
            self.computed = true;
        }
        self.digest
    }
}

#[derive(Debug, Clone)]
struct CryptoSubKey {
    pos1: usize,
    pos2: usize,
    carry: u32,
    sum: u32,
    buf: [u32; 58],
}

/// Pure-Rust implementation of `tera-network-crypto` (`tera_network_crypto_99.node`),
/// verified byte-for-byte against the native C++ module across aligned and unaligned buffers.
#[derive(Debug, Clone)]
pub struct TeraCrypto {
    keys: [CryptoSubKey; 3],
    change_data: u32,
    remain: usize,
}

impl TeraCrypto {
    pub fn new(key: &[u8]) -> Result<Self> {
        if key.len() != 680 {
            bail!("Key length must be 680 bytes long (got {})", key.len());
        }

        let specs = [(55usize, 31usize), (57usize, 50usize), (58usize, 39usize)];
        let mut offset = 0usize;
        let keys = specs.map(|(size, lag)| {
            let mut buf = [0u32; 58];
            for slot in &mut buf[..size] {
                *slot = u32::from_le_bytes([
                    key[offset],
                    key[offset + 1],
                    key[offset + 2],
                    key[offset + 3],
                ]);
                offset += 4;
            }
            CryptoSubKey {
                pos1: 0,
                pos2: lag,
                carry: 0,
                sum: 0,
                buf,
            }
        });
        Ok(Self {
            keys,
            change_data: 0,
            remain: 0,
        })
    }

    #[inline(always)]
    fn step(&mut self) {
        let c0 = self.keys[0].carry;
        let c1 = self.keys[1].carry;
        let c2 = self.keys[2].carry;
        let result = ((c0 | c1) & c2) | (c0 & c1);

        fn advance<const SIZE: usize>(k: &mut CryptoSubKey, result: u32) {
            if k.carry == result {
                let a = k.buf[k.pos1] as u64;
                let b = k.buf[k.pos2] as u64;
                let t = a + b;
                k.sum = t as u32;
                k.carry = (t >> 32) as u32;
                k.pos1 += 1;
                if k.pos1 == SIZE {
                    k.pos1 = 0;
                }
                k.pos2 += 1;
                if k.pos2 == SIZE {
                    k.pos2 = 0;
                }
            }
        }

        advance::<55>(&mut self.keys[0], result);
        advance::<57>(&mut self.keys[1], result);
        advance::<58>(&mut self.keys[2], result);
        self.change_data = self.keys[0].sum ^ self.keys[1].sum ^ self.keys[2].sum;
    }

    pub fn apply(&mut self, buf: &mut [u8]) {
        let mut rest = buf;
        if self.remain != 0 {
            let n = rest.len().min(4 - self.remain);
            let (prefix, tail) = rest.split_at_mut(n);
            for (byte, key) in prefix.iter_mut().zip(&self.change_data.to_le_bytes()[self.remain..]) {
                *byte ^= key;
            }
            self.remain = (self.remain + n) & 3;
            rest = tail;
        }
        let mut words = rest.chunks_exact_mut(4);
        let (mut p1_0, mut p2_0, mut c0, mut s0) = (
            self.keys[0].pos1 % 55,
            self.keys[0].pos2 % 55,
            self.keys[0].carry,
            self.keys[0].sum,
        );
        let (mut p1_1, mut p2_1, mut c1, mut s1) = (
            self.keys[1].pos1 % 57,
            self.keys[1].pos2 % 57,
            self.keys[1].carry,
            self.keys[1].sum,
        );
        let (mut p1_2, mut p2_2, mut c2, mut s2) = (
            self.keys[2].pos1 % 58,
            self.keys[2].pos2 % 58,
            self.keys[2].carry,
            self.keys[2].sum,
        );
        let mut change_data = self.change_data;
        {
            let b0: &[u32; 55] = self.keys[0].buf[..55].try_into().unwrap();
            let b1: &[u32; 57] = self.keys[1].buf[..57].try_into().unwrap();
            let b2: &[u32; 58] = &self.keys[2].buf;
            for chunk in &mut words {
                let result = ((c0 | c1) & c2) | (c0 & c1);
                if c0 == result {
                    let t = (b0[p1_0] as u64) + (b0[p2_0] as u64);
                    s0 = t as u32;
                    c0 = (t >> 32) as u32;
                    p1_0 += 1;
                    if p1_0 == 55 {
                        p1_0 = 0;
                    }
                    p2_0 += 1;
                    if p2_0 == 55 {
                        p2_0 = 0;
                    }
                }
                if c1 == result {
                    let t = (b1[p1_1] as u64) + (b1[p2_1] as u64);
                    s1 = t as u32;
                    c1 = (t >> 32) as u32;
                    p1_1 += 1;
                    if p1_1 == 57 {
                        p1_1 = 0;
                    }
                    p2_1 += 1;
                    if p2_1 == 57 {
                        p2_1 = 0;
                    }
                }
                if c2 == result {
                    let t = (b2[p1_2] as u64) + (b2[p2_2] as u64);
                    s2 = t as u32;
                    c2 = (t >> 32) as u32;
                    p1_2 += 1;
                    if p1_2 == 58 {
                        p1_2 = 0;
                    }
                    p2_2 += 1;
                    if p2_2 == 58 {
                        p2_2 = 0;
                    }
                }
                change_data = s0 ^ s1 ^ s2;
                let word = u32::from_le_bytes(chunk.try_into().unwrap()) ^ change_data;
                chunk.copy_from_slice(&word.to_le_bytes());
            }
        }
        self.keys[0].pos1 = p1_0;
        self.keys[0].pos2 = p2_0;
        self.keys[0].carry = c0;
        self.keys[0].sum = s0;
        self.keys[1].pos1 = p1_1;
        self.keys[1].pos2 = p2_1;
        self.keys[1].carry = c1;
        self.keys[1].sum = s1;
        self.keys[2].pos1 = p1_2;
        self.keys[2].pos2 = p2_2;
        self.keys[2].carry = c2;
        self.keys[2].sum = s2;
        self.change_data = change_data;
        let tail = words.into_remainder();
        if !tail.is_empty() {
            self.step();
            for (byte, key) in tail.iter_mut().zip(self.change_data.to_le_bytes()) {
                *byte ^= key;
            }
            self.remain = tail.len();
        }
    }
}

pub fn get_crypto(key: &[u8; 128]) -> TeraCrypto {
    let mut data = [0u8; 680];
    data[0] = 128;
    for i in 1..680 {
        data[i] = key[i % 128];
    }
    for i in (0..680).step_by(20) {
        let mut sha0 = Sha0::new();
        sha0.update(&data);
        let words = sha0.digest_words();
        for (j, &word) in words.iter().enumerate() {
            let pos = i + j * 4;
            data[pos..pos + 4].copy_from_slice(&word.to_le_bytes());
        }
    }
    TeraCrypto::new(&data).expect("680-byte key is always valid")
}

pub fn shift_key(tgt: &mut [u8; 128], src: &[u8; 128], n: isize) {
    let len = 128usize;
    if n > 0 {
        let shift = n as usize;
        tgt[..len - shift].copy_from_slice(&src[shift..]);
        tgt[len - shift..].copy_from_slice(&src[..shift]);
    } else {
        let shift = (-n) as usize;
        tgt[..shift].copy_from_slice(&src[len - shift..]);
        tgt[shift..].copy_from_slice(&src[..len - shift]);
    }
}

pub fn xor_key(tgt: &mut [u8; 128], key1: &[u8; 128], key2: &[u8; 128]) {
    for i in 0..128 {
        tgt[i] = key1[i] ^ key2[i];
    }
}

/// TERA session encryption/decryption state matching `tera-network-proxy/lib/connection/encryption/index.js`.
#[derive(Debug, Clone)]
pub struct Session {
    pub protocol_version: u32,
    pub major_patch_version: u32,
    pub use_old_constants: bool,
    pub client_keys: [[u8; 128]; 2],
    pub server_keys: [[u8; 128]; 2],
    encryptor: Option<TeraCrypto>,
    decryptor: Option<TeraCrypto>,
}

impl Session {
    pub fn new(protocol_version: u32, major_patch_version: u32) -> Self {
        Self {
            protocol_version,
            major_patch_version,
            use_old_constants: major_patch_version < 45,
            client_keys: [[0u8; 128]; 2],
            server_keys: [[0u8; 128]; 2],
            encryptor: None,
            decryptor: None,
        }
    }

    pub fn init(&mut self) {
        let c1 = &self.client_keys[0];
        let c2 = &self.client_keys[1];
        let s1 = &self.server_keys[0];
        let s2 = &self.server_keys[1];

        let mut t1 = [0u8; 128];
        let mut t2 = [0u8; 128];

        shift_key(&mut t1, s1, if self.use_old_constants { -31 } else { -67 });
        xor_key(&mut t2, &t1, c1);
        shift_key(&mut t1, c2, if self.use_old_constants { 17 } else { 29 });
        let prev_t2 = t2;
        xor_key(&mut t2, &t1, &prev_t2);

        let mut decryptor = get_crypto(&t2);
        shift_key(&mut t1, s2, if self.use_old_constants { -79 } else { -41 });
        decryptor.apply(&mut t1);
        let encryptor = get_crypto(&t1);

        self.decryptor = Some(decryptor);
        self.encryptor = Some(encryptor);
    }

    pub fn apply_from_client(&mut self, data: &mut [u8]) {
        if let Some(dec) = &mut self.decryptor {
            dec.apply(data);
        }
    }

    pub fn apply_to_client(&mut self, data: &mut [u8]) {
        if let Some(enc) = &mut self.encryptor {
            enc.apply(data);
        }
    }

    pub fn apply_from_server(&mut self, data: &mut [u8]) {
        if let Some(enc) = &mut self.encryptor {
            enc.apply(data);
        }
    }

    pub fn apply_to_server(&mut self, data: &mut [u8]) {
        if let Some(dec) = &mut self.decryptor {
            dec.apply(data);
        }
    }

    pub fn clone_keys(&self) -> Self {
        let mut session = Self::new(self.protocol_version, self.major_patch_version);
        session.client_keys = self.client_keys;
        session.server_keys = self.server_keys;
        session.init();
        session
    }
}

/// Stream packet framer matching `tera-network-proxy/lib/packetBuffer.js`.
#[derive(Default)]
pub struct PacketBuffer {
    first_header_byte: Option<u8>,
    partial: Option<(usize, Vec<u8>)>,
    out_queue: std::collections::VecDeque<Vec<u8>>,
}

impl PacketBuffer {
    // Reserve ordinary packets up front. Defer a large frame's allocation
    // only while the actual data received is still small.
    const EAGER_BYTES: usize = 4096;

    fn partial_capacity(size: usize, received: usize) -> usize {
        if size <= Self::EAGER_BYTES || received >= Self::EAGER_BYTES { size } else { received }
    }

    pub fn new() -> Self {
        Self::default()
    }

    pub fn write(&mut self, mut data: &[u8]) -> Result<()> {
        while !data.is_empty() {
            if let Some((size, buf)) = &mut self.partial {
                let count = (*size - buf.len()).min(data.len());
                let wanted = buf.len() + count;
                if wanted > buf.capacity() {
                    let growth = buf.capacity().saturating_mul(2).max(wanted).min(*size);
                    let capacity = Self::partial_capacity(*size, growth);
                    buf.reserve_exact(capacity - buf.len());
                }
                buf.extend_from_slice(&data[..count]);
                data = &data[count..];
                if buf.len() == *size {
                    self.out_queue.push_back(self.partial.take().unwrap().1);
                }
                continue;
            }

            if let Some(low) = self.first_header_byte {
                let size = usize::from(u16::from_le_bytes([low, data[0]]));
                anyhow::ensure!(size >= 4, "Invalid packet size {size}");
                let count = data.len().min(size - 1);
                let mut buf = Vec::with_capacity(Self::partial_capacity(size, count + 1));
                buf.push(low);
                buf.extend_from_slice(&data[..count]);
                self.first_header_byte = None;
                data = &data[count..];
                if buf.len() == size {
                    self.out_queue.push_back(buf);
                } else {
                    self.partial = Some((size, buf));
                }
                continue;
            }

            if data.len() < 2 {
                self.first_header_byte = Some(data[0]);
                break;
            }
            let size = usize::from(u16::from_le_bytes([data[0], data[1]]));
            anyhow::ensure!(size >= 4, "Invalid packet size {size}");
            if size > data.len() {
                let mut buf = Vec::with_capacity(Self::partial_capacity(size, data.len()));
                buf.extend_from_slice(data);
                self.partial = Some((size, buf));
                break;
            }
            self.out_queue.push_back(data[..size].to_vec());
            data = &data[size..];
        }
        Ok(())
    }

    pub fn read(&mut self) -> Option<Vec<u8>> {
        self.out_queue.pop_front()
    }

    pub fn is_empty(&self) -> bool {
        self.first_header_byte.is_none() && self.partial.is_none() && self.out_queue.is_empty()
    }
}

#[cfg(test)]
mod packet_buffer_performance_tests {
    use super::*;
    #[test]
    fn partial_frame_retains_only_received_bytes_until_completed() {
        let size = 60_000u16;
        let mut bytes = vec![7u8; size as usize];
        bytes[..2].copy_from_slice(&size.to_le_bytes());
        let mut buffer = PacketBuffer::new();
        buffer.write(&bytes[..1]).unwrap();
        assert!(buffer.partial.is_none());
        assert!(!buffer.is_empty());
        buffer.write(&bytes[1..32]).unwrap();
        let capacity = buffer.partial.as_ref().unwrap().1.capacity();
        assert_eq!(capacity, 32);
        println!("Reserved packet bytes after 32 bytes of a 60000-byte frame: 60000 -> {capacity}");
        assert!(buffer.read().is_none());
        for part in bytes[32..].chunks(997) {
            buffer.write(part).unwrap();
        }
        assert_eq!(buffer.read().unwrap(), bytes);
        assert!(buffer.is_empty());
    }

    #[test]
    fn framing_preserves_order_across_split_and_coalesced_input() {
        let expected = [vec![4,0,1,0],vec![7,0,2,0,11,12,13],vec![4,0,3,0]];
        let stream = expected.concat();
        for size in 1..=stream.len() {
            let mut buffer = PacketBuffer::new();
            for part in stream.chunks(size) {
                buffer.write(part).unwrap();
            }
            let actual: Vec<_> = std::iter::from_fn(|| buffer.read()).collect();
            assert_eq!(actual, expected);
            assert!(buffer.is_empty());
        }
    }
}


/// Client packet padding and checksum calculator/validator matching `packetIntegrity.js`.
pub struct PacketIntegrity {
    seed: Option<i64>,
    counters: HashMap<u16, u32, crate::dispatch::FastU16BuildHasher>,
}

impl PacketIntegrity {
    pub fn new(seed: Option<u32>) -> Self {
        Self {
            seed: seed.map(i64::from),
            counters: HashMap::with_hasher(Default::default()),
        }
    }

    pub fn new_signed(seed: Option<i32>) -> Self {
        Self {
            seed: seed.map(i64::from),
            counters: HashMap::with_hasher(Default::default()),
        }
    }

    pub fn calc(&self, packet: &[u8], opcode: u16, count: u32) -> u32 {
        let Some(iv) = self.seed else { return 0 };
        let base = i64::from(opcode) + i64::from(count);
        let mut result = 0u32;
        let mut acc = iv;
        let mut residue = iv.rem_euclid(5) as u8;
        let mut step = 0u8;
        let mut shift = 0u8;
        for (i, &byte) in packet.iter().enumerate() {
            if !(8..12).contains(&i) {
                acc += i as i64;
                residue += step;
                if residue >= 5 { residue -= 5; }
                // A negative non-multiple of five matches no case in the JS switch.
                if acc >= 0 || residue == 0 {
                    let i = i as i64;
                    let byte = i32::from(byte);
                    let term = match residue {
                        0 => (-iv + base + i) as i32 ^ (byte << shift),
                        1 => (iv + base + i) as i32 & (byte << (i & 3)),
                        2 => (-2 * iv + base + i) as i32 | (byte << (i & 1)),
                        3 => (2 * iv - i64::from(opcode) + i64::from(count) + i) as i32 ^ (byte << shift),
                        _ => (iv + base) as i32 ^ (byte << shift),
                    };
                    result = result.wrapping_add(term as u32);
                }
            }
            step = if step == 4 { 0 } else { step + 1 };
            shift = if shift == 2 { 0 } else { shift + 1 };
        }
        result
    }

    pub fn validate(&self, packet: &[u8]) -> bool {
        if packet.len() < 12 {
            return false;
        }
        let header_count = u32::from_le_bytes([packet[4], packet[5], packet[6], packet[7]]);
        let expected_hash = u32::from_le_bytes([packet[8], packet[9], packet[10], packet[11]]);
        let opcode = u16::from_le_bytes([packet[2], packet[3]]);
        let calculated = self.calc(packet, opcode, header_count);
        expected_hash == calculated
    }

    pub fn apply(&mut self, packet: &mut [u8], opcode: u16) {
        if packet.len() < 12 {
            return;
        }
        let entry = self.counters.entry(opcode).or_insert(0);
        *entry = entry.wrapping_add(1);
        let count = *entry;
        packet[4..8].copy_from_slice(&count.to_le_bytes());
        let hash = self.calc(packet, opcode, count);
        packet[8..12].copy_from_slice(&hash.to_le_bytes());
    }
}

/// Padding lookup table loaded from `node_modules/tera-network-proxy/data/padding.json`.
#[derive(Debug, Clone, Default)]
pub struct PaddingTable {
    versions: HashMap<u32, HashSet<String>>,
}

impl PaddingTable {
    #[cfg(feature="memory-profile")]
    pub fn estimated_heap_bytes(&self)->usize{
        fn table<K,V>(capacity:usize)->usize{if capacity==0{return 0;}let buckets=((capacity*8+6)/7).next_power_of_two().max(4);buckets*(std::mem::size_of::<(K,V)>()+1)+16}
        table::<u32,HashSet<String>>(self.versions.capacity())+self.versions.values().map(|names|table::<String,()>(names.capacity())+names.iter().map(String::capacity).sum::<usize>()).sum::<usize>()
    }
    pub fn retain_protocol_version(&mut self, protocol_version: u32) {
        self.versions.retain(|&ver, _| ver == protocol_version);
        for set in self.versions.values_mut() {
            set.shrink_to_fit();
        }
        self.versions.shrink_to_fit();
    }
    pub fn load_from_file(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("Failed to read padding table at {}", path.display()))?;
        Self::from_json_str(&raw)
    }

    pub fn from_json_str(raw: &str) -> Result<Self> {
        let parsed: HashMap<String, Vec<String>> =
            serde_json::from_str(raw).context("Invalid padding.json format")?;
        let mut versions = HashMap::with_capacity(parsed.len());
        for (ver_str, names) in parsed {
            if let Ok(ver) = ver_str.parse::<u32>() {
                versions.insert(ver, names.into_iter().collect());
            }
        }
        Ok(Self { versions })
    }

    pub fn has_padding(&self, protocol_version: u32, name: &str) -> bool {
        self.versions
            .get(&protocol_version)
            .map(|set| set.contains(name))
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod hot_path_tests {
    use super::*;
    #[test]
    fn integrity_matches_signed_remainder_formula() {
        fn reference(seed: Option<i64>, packet: &[u8], opcode: u16, count: u32) -> u32 {
        let Some(iv) = seed else { return 0 };
        let mut result = 0u32;
        let mut acc = iv;
        for (i, byte) in packet.iter().copied().enumerate() {
            if (8..12).contains(&i) {
                continue;
            }
            let i = i as i64;
            acc += i;
            let base = opcode as i64 + count as i64;
            let byte = byte as i32;
            let term = match acc % 5 {
                0 => (-iv + base + i) as i32 ^ (byte << (i % 3)),
                1 => (iv + base + i) as i32 & (byte << (i & 3)),
                2 => (-2 * iv + base + i) as i32 | (byte << (i & 1)),
                3 => (2 * iv - opcode as i64 + count as i64 + i) as i32 ^ (byte << (i % 3)),
                4 => (iv + base) as i32 ^ (byte << (i % 3)),
                _ => 0, // JS switch has no matching case for a negative remainder.
            };
            result = result.wrapping_add(term as u32);
        }
        result
    }
        let bytes: Vec<_> = (0..128).map(|i| (i * 41) as u8).collect();
        for instance in [PacketIntegrity::new(None),PacketIntegrity::new(Some(u32::MAX)),
                         PacketIntegrity::new_signed(Some(i32::MIN)),PacketIntegrity::new_signed(Some(-37))] {
            for n in 0..=128 {
                assert_eq!(instance.calc(&bytes[..n],527,u32::MAX),reference(instance.seed,&bytes[..n],527,u32::MAX));
            }
        }
    }
    #[test]
    fn arbitrary_crypto_splits_preserve_stream() {
        let key = std::array::from_fn::<_,680,_>(|i| (i*43) as u8);
        let input:Vec<u8>=(0..65536).map(|i|i as u8).collect();
        let mut reference=input.clone();
        let mut cipher=TeraCrypto::new(&key).unwrap();
        for chunk in reference.chunks_mut(1) { cipher.apply(chunk); }
        for n in [1,2,3,5,7,13,64,513] {
            let mut data=input.clone();
            let mut cipher=TeraCrypto::new(&key).unwrap();
            for chunk in data.chunks_mut(n) {cipher.apply(chunk);}
            assert_eq!(data,reference);
        }
    }
}
