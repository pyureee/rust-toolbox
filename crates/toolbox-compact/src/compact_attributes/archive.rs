use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use serde_json::{Map, Value};

/// Rows of one compressed block. More save little, and make the first look at a row slower.
pub const BLOCK: usize = 32;

/// Rows that hardly anyone asks for, as compressed JSON. Only the IDs can be read without unpacking.
#[derive(Default)]
pub struct Archive {
    ids: Vec<u32>,
    /// Where each block ends in `data`, and its size when unpacked.
    blocks: Vec<(u32, u32)>,
    data: Vec<u8>,
}
impl Archive {
    /// The IDs must be sorted. None if there are IDs that don't fit.
    pub fn new(ids: &[u64]) -> Option<Self> {
        let ids: Vec<u32> = ids.iter().map(|&id| u32::try_from(id).ok()).collect::<Option<_>>()?;
        Some(Self::from_sorted_u32(ids))
    }
    /// The IDs must already be sorted in ascending order.
    pub fn from_sorted_u32(mut ids: Vec<u32>) -> Self {
        ids.shrink_to_fit();
        let blocks = Vec::with_capacity(ids.len().div_ceil(BLOCK));
        Self { ids, blocks, data: Vec::new() }
    }
    /// Compresses a pre-formatted newline-delimited block of `BLOCK` JSON rows directly
    /// from a reusable scratch buffer, avoiding per-row `Map<String, Value>` allocations.
    pub fn push_block(&mut self, text: &[u8], deflate: &mut Compress) -> anyhow::Result<()> {
        deflate.reset();
        let mut consumed = 0usize;
        let mut reserve = (text.len() / 2).max(256);
        loop {
            self.data.reserve(reserve);
            let before_in = deflate.total_in();
            let status = deflate.compress_vec(&text[consumed..], &mut self.data, FlushCompress::Finish)?;
            consumed += (deflate.total_in() - before_in) as usize;
            match status {
                Status::StreamEnd => break,
                Status::Ok | Status::BufError => {
                    reserve = (text.len() - consumed).max(256) + 64;
                }
            }
        }
        self.blocks.push((u32::try_from(self.data.len())?, u32::try_from(text.len())?));
        Ok(())
    }
    pub fn deflate() -> Compress {
        Compress::new(Compression::default(), false)
    }
    pub fn finish(&mut self) {
        self.blocks.shrink_to_fit();
        self.data.shrink_to_fit();
    }
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
    fn decompress_block(&self, block: usize) -> Option<Vec<u8>> {
        let start = block.checked_sub(1).map_or(0, |before| self.blocks[before].0);
        let (end, size) = self.blocks[block];
        let mut text = Vec::with_capacity(size as usize);
        Decompress::new(false)
            .decompress_vec(&self.data[start as usize..end as usize], &mut text, FlushDecompress::Finish)
            .ok()?;
        Some(text)
    }
    pub fn get(&self, id: u64) -> Option<Map<String, Value>> {
        let index = self.ids.binary_search(&u32::try_from(id).ok()?).ok()?;
        let text = self.decompress_block(index / BLOCK)?;
        let row = text.split(|&byte| byte == b'\n').nth(index % BLOCK)?;
        serde_json::from_slice(row).ok()?
    }
    pub fn get_value(&self, id: u64) -> Option<Value> {
        let index = self.ids.binary_search(&u32::try_from(id).ok()?).ok()?;
        let text = self.decompress_block(index / BLOCK)?;
        let row = text.split(|&byte| byte == b'\n').nth(index % BLOCK)?;
        serde_json::from_slice(row).ok()
    }
    /// Unpacks every archived row in ascending ID order. Intended for snapshots/tests only.
    pub fn all_entries(&self) -> Vec<(u32, Value)> {
        let mut out = Vec::with_capacity(self.ids.len());
        let mut decomp = Decompress::new(false);
        let mut buf = Vec::new();
        for (block, chunk) in self.ids.chunks(BLOCK).enumerate() {
            let start = block.checked_sub(1).map_or(0, |before| self.blocks[before].0);
            let (end, size) = self.blocks[block];
            buf.clear();
            buf.reserve(size as usize);
            decomp.reset(false);
            if decomp
                .decompress_vec(&self.data[start as usize..end as usize], &mut buf, FlushDecompress::Finish)
                .is_err()
            {
                continue;
            }
            for (&id, row) in chunk.iter().zip(buf.split(|&byte| byte == b'\n')) {
                if let Ok(value) = serde_json::from_slice::<Value>(row) {
                    out.push((id, value));
                }
            }
        }
        out
    }
    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.ids.iter().map(|&id| u64::from(id))
    }
    #[cfg(feature = "memory-profile")]
    pub fn heap(&self) -> usize {
        self.ids.capacity() * 4 + self.blocks.capacity() * 8 + self.data.capacity()
    }
}
