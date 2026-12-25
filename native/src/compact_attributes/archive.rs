use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use serde_json::{Map, Value};

/// Rows of one compressed block. More save little, and make the first look at a row slower.
pub(crate) const BLOCK: usize = 32;

/// Rows that hardly anyone asks for, as compressed JSON. Only the IDs can be read without unpacking.
#[derive(Default)]
pub(crate) struct Archive {
    ids: Vec<u32>,
    /// Where each block ends in `data`, and its size when unpacked.
    blocks: Vec<(u32, u32)>,
    data: Vec<u8>,
}
impl Archive {
    /// The IDs must be sorted. None if there are IDs that don't fit.
    pub(crate) fn new(ids: &[u64]) -> Option<Self> {
        let ids = ids.iter().map(|&id| u32::try_from(id).ok()).collect::<Option<_>>()?;
        Some(Self { ids, ..Self::default() })
    }
    /// Adds the next `BLOCK` rows, in the order of the IDs. A missing row stays empty.
    pub(crate) fn push(&mut self, rows: &[Option<Map<String, Value>>], deflate: &mut Compress) -> anyhow::Result<()> {
        let mut text = Vec::new();
        for row in rows {
            serde_json::to_writer(&mut text, row)?;
            // JSON never has a line break of its own.
            text.push(b'\n');
        }
        deflate.reset();
        self.data.reserve(text.len() + 64);
        let status = deflate.compress_vec(&text, &mut self.data, FlushCompress::Finish)?;
        anyhow::ensure!(status == Status::StreamEnd, "Game data did not fit its block");
        self.blocks.push((u32::try_from(self.data.len())?, u32::try_from(text.len())?));
        Ok(())
    }
    pub(crate) fn deflate() -> Compress {
        Compress::new(Compression::default(), false)
    }
    pub(crate) fn finish(&mut self) {
        self.blocks.shrink_to_fit();
        self.data.shrink_to_fit();
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
    pub(crate) fn get(&self, id: u64) -> Option<Map<String, Value>> {
        let index = self.ids.binary_search(&u32::try_from(id).ok()?).ok()?;
        let block = index / BLOCK;
        let start = block.checked_sub(1).map_or(0, |before| self.blocks[before].0);
        let (end, size) = self.blocks[block];
        let mut text = Vec::with_capacity(size as usize);
        Decompress::new(false)
            .decompress_vec(&self.data[start as usize..end as usize], &mut text, FlushDecompress::Finish)
            .ok()?;
        let row = text.split(|&byte| byte == b'\n').nth(index % BLOCK)?;
        serde_json::from_slice(row).ok()?
    }
    #[cfg(feature = "memory-profile")]
    pub(crate) fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.ids.iter().map(|&id| u64::from(id))
    }
    #[cfg(feature = "memory-profile")]
    pub(crate) fn heap(&self) -> usize {
        self.ids.capacity() * 4 + self.blocks.capacity() * 8 + self.data.capacity()
    }
}
