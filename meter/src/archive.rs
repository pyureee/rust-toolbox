//! Compact deflate-blocked binary archive for read-mostly Shinra Meter catalog tables
//! (HotDots, NPCs, Skills). Each block holds up to `BLOCK` length-prefixed rows so single
//! lookups only decompress one small block while keeping the entire catalog in ~1 MiB.
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

pub(crate) const BLOCK: usize = 64;

pub(crate) struct BlockArchive<K> {
    keys: Box<[K]>,
    /// `(end_offset_in_data, uncompressed_len)` for each compressed block.
    blocks: Box<[(u32, u32)]>,
    data: Box<[u8]>,
}

impl<K> Default for BlockArchive<K> {
    fn default() -> Self {
        Self {
            keys: Box::new([]),
            blocks: Box::new([]),
            data: Box::new([]),
        }
    }
}

impl<K: Ord> BlockArchive<K> {
    /// Builds an archive from `(key, value)` pairs already sorted by unique ascending `K`.
    pub(crate) fn from_sorted<V>(
        rows: &[(K, V)],
        mut encode: impl FnMut(&V, &mut Vec<u8>),
    ) -> Self
    where
        K: Copy,
    {
        if rows.is_empty() {
            return Self::default();
        }
        let keys: Box<[K]> = rows.iter().map(|(k, _)| *k).collect();
        let mut blocks: Vec<(u32, u32)> = Vec::with_capacity(rows.len().div_ceil(BLOCK));
        let mut data: Vec<u8> = Vec::new();
        let mut deflate = Compress::new(Compression::default(), false);
        let mut scratch = Vec::with_capacity(16 * 1024);
        let mut row_buf = Vec::with_capacity(512);

        for chunk in rows.chunks(BLOCK) {
            scratch.clear();
            for (_, value) in chunk {
                row_buf.clear();
                encode(value, &mut row_buf);
                let len = u32::try_from(row_buf.len()).expect("Meter archive row exceeds 4 GiB");
                scratch.extend_from_slice(&len.to_le_bytes());
                scratch.extend_from_slice(&row_buf);
            }
            deflate.reset();
            let mut consumed = 0usize;
            let mut reserve = (scratch.len() / 2).max(256);
            loop {
                data.reserve(reserve);
                let before_in = deflate.total_in();
                let status = deflate
                    .compress_vec(&scratch[consumed..], &mut data, FlushCompress::Finish)
                    .expect("Deflate compress failed");
                consumed += (deflate.total_in() - before_in) as usize;
                match status {
                    Status::StreamEnd => break,
                    Status::Ok | Status::BufError => {
                        reserve = (scratch.len() - consumed).max(256) + 64;
                    }
                }
            }
            blocks.push((
                u32::try_from(data.len()).expect("Meter archive exceeds 4 GiB"),
                u32::try_from(scratch.len()).expect("Meter archive block exceeds 4 GiB"),
            ));
        }

        Self {
            keys,
            blocks: blocks.into_boxed_slice(),
            data: data.into_boxed_slice(),
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.keys.len()
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    #[inline]
    pub(crate) fn keys(&self) -> &[K] {
        &self.keys
    }

    #[inline]
    pub(crate) fn find(&self, key: &K) -> Option<usize> {
        self.keys.binary_search(key).ok()
    }

    #[inline]
    pub(crate) fn partition_point(&self, pred: impl FnMut(&K) -> bool) -> usize {
        self.keys.partition_point(pred)
    }

    fn decompress_block(&self, block: usize, decomp: &mut Decompress, out: &mut Vec<u8>) -> bool {
        let start = block.checked_sub(1).map_or(0, |before| self.blocks[before].0) as usize;
        let (end, size) = self.blocks[block];
        out.clear();
        out.reserve(size as usize);
        decomp.reset(false);
        decomp
            .decompress_vec(
                &self.data[start..end as usize],
                out,
                FlushDecompress::Finish,
            )
            .is_ok()
    }

    pub(crate) fn get_at<V>(&self, index: usize, decode: impl Fn(&[u8]) -> Option<V>) -> Option<V> {
        if index >= self.keys.len() {
            return None;
        }
        let block = index / BLOCK;
        let slot = index % BLOCK;
        let mut decomp = Decompress::new(false);
        let mut buf = Vec::new();
        if !self.decompress_block(block, &mut decomp, &mut buf) {
            return None;
        }
        let slice = row_slice(&buf, slot)?;
        decode(slice)
    }

    pub(crate) fn get<V>(&self, key: &K, decode: impl Fn(&[u8]) -> Option<V>) -> Option<V> {
        let index = self.find(key)?;
        self.get_at(index, decode)
    }

    /// Streams rows in `[start, end)`, decompressing each spanned block at most once.
    pub(crate) fn for_range<V>(
        &self,
        start: usize,
        end: usize,
        decode: impl Fn(&[u8]) -> Option<V>,
        mut visit: impl FnMut(usize, &K, V),
    ) {
        let end = end.min(self.keys.len());
        if start >= end {
            return;
        }
        let first_block = start / BLOCK;
        let last_block = (end - 1) / BLOCK;
        let mut decomp = Decompress::new(false);
        let mut buf = Vec::new();
        for block in first_block..=last_block {
            if !self.decompress_block(block, &mut decomp, &mut buf) {
                continue;
            }
            let block_start = block * BLOCK;
            let block_end = (block_start + BLOCK).min(self.keys.len());
            let mut offset = 0usize;
            for idx in block_start..block_end {
                let Some((slice, next)) = next_row_slice(&buf, offset) else {
                    break;
                };
                offset = next;
                if idx >= start && idx < end {
                    if let Some(value) = decode(slice) {
                        visit(idx, &self.keys[idx], value);
                    }
                }
            }
        }
    }

    /// Streams every row whose index satisfies `want(idx)`, skipping blocks where no row matches.
    pub(crate) fn for_each_matching<V>(
        &self,
        mut want: impl FnMut(usize) -> bool,
        decode: impl Fn(&[u8]) -> Option<V>,
        mut visit: impl FnMut(usize, &K, V),
    ) {
        if self.keys.is_empty() {
            return;
        }
        let mut decomp = Decompress::new(false);
        let mut buf = Vec::new();
        let total_blocks = self.blocks.len();
        for block in 0..total_blocks {
            let block_start = block * BLOCK;
            let block_end = (block_start + BLOCK).min(self.keys.len());
            let mut any = false;
            let mut mask = 0u64;
            for idx in block_start..block_end {
                if want(idx) {
                    any = true;
                    mask |= 1u64 << (idx - block_start);
                }
            }
            if !any {
                continue;
            }
            if !self.decompress_block(block, &mut decomp, &mut buf) {
                continue;
            }
            let mut offset = 0usize;
            for idx in block_start..block_end {
                let Some((slice, next)) = next_row_slice(&buf, offset) else {
                    break;
                };
                offset = next;
                if (mask & (1u64 << (idx - block_start))) != 0 {
                    if let Some(value) = decode(slice) {
                        visit(idx, &self.keys[idx], value);
                    }
                }
            }
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.keys.len() * std::mem::size_of::<K>()
            + self.blocks.len() * std::mem::size_of::<(u32, u32)>()
            + self.data.len()
    }
}

#[inline]
fn next_row_slice(buf: &[u8], offset: usize) -> Option<(&[u8], usize)> {
    let header = buf.get(offset..offset + 4)?;
    let len = u32::from_le_bytes(header.try_into().ok()?) as usize;
    let start = offset + 4;
    let end = start.checked_add(len)?;
    Some((buf.get(start..end)?, end))
}

#[inline]
fn row_slice(buf: &[u8], slot: usize) -> Option<&[u8]> {
    let mut offset = 0usize;
    for i in 0..=slot {
        let (slice, next) = next_row_slice(buf, offset)?;
        if i == slot {
            return Some(slice);
        }
        offset = next;
    }
    None
}

// Compact little-endian binary encoding helpers for catalog rows.
pub(crate) fn write_u8(out: &mut Vec<u8>, v: u8) {
    out.push(v);
}
pub(crate) fn write_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub(crate) fn write_i32(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub(crate) fn write_i64(out: &mut Vec<u8>, v: i64) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub(crate) fn write_f64(out: &mut Vec<u8>, v: f64) {
    out.extend_from_slice(&v.to_bits().to_le_bytes());
}
pub(crate) fn write_str(out: &mut Vec<u8>, s: &str) {
    let len = u32::try_from(s.len()).expect("Meter archive string exceeds 4 GiB");
    write_u32(out, len);
    out.extend_from_slice(s.as_bytes());
}

pub(crate) struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self(data)
    }
    pub(crate) fn read_u8(&mut self) -> Option<u8> {
        let (&b, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(b)
    }
    pub(crate) fn read_u32(&mut self) -> Option<u32> {
        let (bytes, rest) = self.0.split_at_checked(4)?;
        self.0 = rest;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    }
    pub(crate) fn read_i32(&mut self) -> Option<i32> {
        let (bytes, rest) = self.0.split_at_checked(4)?;
        self.0 = rest;
        Some(i32::from_le_bytes(bytes.try_into().ok()?))
    }
    pub(crate) fn read_i64(&mut self) -> Option<i64> {
        let (bytes, rest) = self.0.split_at_checked(8)?;
        self.0 = rest;
        Some(i64::from_le_bytes(bytes.try_into().ok()?))
    }
    pub(crate) fn read_f64(&mut self) -> Option<f64> {
        let (bytes, rest) = self.0.split_at_checked(8)?;
        self.0 = rest;
        Some(f64::from_bits(u64::from_le_bytes(bytes.try_into().ok()?)))
    }
    pub(crate) fn read_str(&mut self) -> Option<&'a str> {
        let len = self.read_u32()? as usize;
        let (bytes, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        std::str::from_utf8(bytes).ok()
    }
}
