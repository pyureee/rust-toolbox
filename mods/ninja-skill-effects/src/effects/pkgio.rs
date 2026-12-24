//! Compressed UE3 (TERA x64) sub-packages: a port of cute-ninja 17.0.0's `lib/gpk.js` (LZO1X
//! decompression) and `lib/pkgio.js` (summary, image, the LZO1X writer and repack). Every function
//! gives byte-for-byte the original's output; the original's assertion failures are errors here.
use anyhow::{ensure, Context, Result};
use std::{collections::HashMap, ops::Range};

const MAGIC: u32 = 0x9e2a_83c1;

fn int(bytes: &[u8], at: usize) -> Result<i32> {
    bytes
        .get(at..at.checked_add(4).context("Truncated package")?)
        .map(|word| i32::from_le_bytes(word.try_into().unwrap()))
        .context("Truncated package")
}

fn index(bytes: &[u8], at: usize) -> Result<usize> {
    usize::try_from(int(bytes, at)?).context("Invalid package field")
}

/// `lzo(b, size)`: decompresses one LZO1X block of `size` bytes.
pub fn lzo(b: &[u8], size: usize) -> Result<Vec<u8>> {
    fn at(b: &[u8], i: usize) -> Result<usize> {
        b.get(i).map(|v| usize::from(*v)).context("match")
    }
    fn lit(b: &[u8], o: &mut [u8], i: &mut usize, j: &mut usize, n: usize) -> Result<()> {
        let from = b.get(*i..*i + n).context("match")?;
        o.get_mut(*j..*j + n).context("match")?.copy_from_slice(from);
        *i += n;
        *j += n;
        Ok(())
    }
    fn ext(b: &[u8], i: &mut usize, n: usize) -> Result<usize> {
        let mut a = 0;
        while at(b, *i)? == 0 {
            *i += 1;
            a += 255;
        }
        let last = at(b, *i)?;
        *i += 1;
        Ok(a + n + last)
    }
    let mut o = vec![0; size];
    let (mut i, mut j, mut state) = (0usize, 0usize, 0usize);
    if b.first().is_some_and(|first| *first > 17) {
        let n = usize::from(b[0]) - 17;
        i = 1;
        lit(b, &mut o, &mut i, &mut j, n)?;
        state = if n < 4 { n } else { 4 };
    }
    while i < b.len() {
        let t = at(b, i)?;
        i += 1;
        if t < 16 && state == 0 {
            let n = (if t == 0 { ext(b, &mut i, 15)? } else { t }) + 3;
            lit(b, &mut o, &mut i, &mut j, n)?;
            state = 4;
            continue;
        }
        let (n, d);
        if t >= 64 {
            n = (t >> 5) + 1;
            d = 1 + ((t >> 2) & 7) + (at(b, i)? << 3);
            i += 1;
        } else if t >= 16 {
            n = (if t >= 32 {
                if t & 31 == 0 { ext(b, &mut i, 31)? } else { t & 31 }
            } else if t & 7 == 0 {
                ext(b, &mut i, 7)?
            } else {
                t & 7
            }) + 2;
            let word = at(b, i)? | at(b, i + 1)? << 8;
            d = (if t >= 32 { 1 } else { 16384 + ((t & 8) << 11) }) + (word >> 2);
            i += 2;
            if t < 32 && d == 16384 {
                break;
            }
        } else {
            d = (if state == 4 { 2049 } else { 1 }) + (t >> 2) + (at(b, i)? << 2);
            i += 1;
            n = if state == 4 { 3 } else { 2 };
        }
        ensure!(d <= j && n + j <= size, "match");
        for _ in 0..n {
            o[j] = o[j - d];
            j += 1;
        }
        state = at(b, i - 2)? & 3;
        lit(b, &mut o, &mut i, &mut j, state)?;
    }
    ensure!(j == size, "size");
    Ok(o)
}

/// One compressed block of a chunk: where its bytes go in the image and where they are in the file.
#[derive(Clone, Debug)]
pub struct Block {
    pub uoff: usize,
    pub us: usize,
    pub raw: Range<usize>,
}

/// One compressed chunk; `entry` is the place of its row in the package summary.
#[derive(Clone, Debug)]
pub struct Chunk {
    pub entry: usize,
    pub uoff: usize,
    pub usize: usize,
    pub coff: usize,
    pub bs: usize,
    pub blocks: Vec<Block>,
}

/// `summary(file).chunks`: the chunk table of an LZO-compressed package.
pub fn summary(file: &[u8]) -> Result<Vec<Chunk>> {
    ensure!(int(file, 0)? as u32 == MAGIC, "Not a package");
    let folder = index(file, 12)?;
    let gen_count = 16 + folder + 64;
    let generations = index(file, gen_count)?;
    let after = gen_count + 4 + 12 * generations;
    let (comp_flags, chunk_count, table) = (after + 8, after + 12, after + 16);
    let mut chunks = vec![];
    for i in 0..index(file, chunk_count)? {
        let entry = table + 16 * i;
        let (uoff, usize, coff, csize) = (
            index(file, entry)?,
            index(file, entry + 4)?,
            index(file, entry + 8)?,
            index(file, entry + 12)?,
        );
        let bs = index(file, coff + 4)?;
        ensure!(bs > 0, "Invalid block size");
        let n = usize.div_ceil(bs);
        ensure!(int(file, coff)? as u32 == MAGIC, "Invalid chunk");
        ensure!(index(file, coff + 12)? == usize, "Invalid chunk size");
        let (mut pos, mut u) = (coff + 16 + 8 * n, uoff);
        let mut blocks = vec![];
        for j in 0..n {
            let cs = index(file, coff + 16 + 8 * j)?;
            let us = index(file, coff + 20 + 8 * j)?;
            ensure!(pos + cs <= file.len(), "Truncated package");
            blocks.push(Block { uoff: u, us, raw: pos..pos + cs });
            pos += cs;
            u += us;
        }
        ensure!(pos == coff + csize, "Invalid chunk length");
        chunks.push(Chunk { entry, uoff, usize, coff, bs, blocks });
    }
    ensure!(int(file, comp_flags)? == 2, "LZO only");
    ensure!(!chunks.is_empty(), "Package has no chunks");
    Ok(chunks)
}

fn decompress(file: &[u8], chunks: &[Chunk]) -> Result<Vec<u8>> {
    let first = chunks[0].uoff;
    let mut image = file.get(..first).context("Truncated package")?.to_vec();
    let mut at = first;
    for chunk in chunks {
        ensure!(chunk.uoff == at, "contiguous chunks");
        for block in &chunk.blocks {
            image.extend(lzo(&file[block.raw.clone()], block.us)?);
        }
        at += chunk.usize;
    }
    Ok(image)
}

/// `image(file)`: the summary followed by every chunk decompressed.
pub fn image(file: &[u8]) -> Result<Vec<u8>> {
    decompress(file, &summary(file)?)
}

/// `pack(d)`: the original's LZO1X writer (literal runs, M3 matches and the M4 end marker).
pub fn pack(d: &[u8]) -> Vec<u8> {
    fn length(out: &mut Vec<u8>, mut n: usize) {
        while n > 255 {
            out.push(0);
            n -= 255;
        }
        out.push(n as u8);
    }
    fn literal(out: &mut Vec<u8>, d: &[u8], start: usize, i: usize) {
        let n = i - start;
        if n == 0 {
            return;
        }
        if n < 4 {
            // Only after a match: the count goes into its first distance byte.
            let at = out.len() - 2;
            out[at] |= n as u8;
        } else if n <= 18 {
            out.push((n - 3) as u8);
        } else {
            out.push(0);
            length(out, n - 18);
        }
        out.extend_from_slice(&d[start..i]);
    }
    let mut out = Vec::with_capacity(d.len() / 2 + 16);
    let mut last: HashMap<u32, usize> = HashMap::new();
    let (mut start, mut i) = (0, 4);
    while i + 4 <= d.len() {
        let key = u32::from_le_bytes(d[i..i + 4].try_into().unwrap());
        let Some(j) = last.insert(key, i).filter(|j| i - j <= 16384) else {
            i += 1;
            continue;
        };
        let mut n = 4;
        while i + n < d.len() && d[i + n] == d[j + n] {
            n += 1;
        }
        literal(&mut out, d, start, i);
        if n <= 33 {
            out.push((32 + n - 2) as u8);
        } else {
            out.push(32);
            length(&mut out, n - 33);
        }
        let dist = (i - j - 1) * 4;
        out.push((dist & 255) as u8);
        out.push((dist >> 8) as u8);
        i += n;
        start = i;
    }
    literal(&mut out, d, start, d.len());
    out.extend_from_slice(&[17, 0, 0]);
    out
}

fn put(bytes: &mut [u8], at: usize, value: usize) -> Result<()> {
    let value = i32::try_from(value).context("Package too large")?;
    bytes
        .get_mut(at..at + 4)
        .context("Truncated package")?
        .copy_from_slice(&value.to_le_bytes());
    Ok(())
}

/// `repack(file, img)`: rebuilds `file` around a new image. Chunk boundaries are kept, the last chunk
/// absorbs growth, and unchanged blocks keep their original compressed bytes.
pub fn repack(file: &[u8], img: &[u8]) -> Result<Vec<u8>> {
    let chunks = summary(file)?;
    let old = decompress(file, &chunks)?;
    let first = &chunks[0];
    let mut head = file.get(..first.coff).context("Truncated package")?.to_vec();
    // The updated summary fields.
    let copied = first.uoff.min(head.len()).min(img.len());
    head[..copied].copy_from_slice(&img[..copied]);
    let mut body = vec![];
    let mut pos = head.len();
    for (ci, chunk) in chunks.iter().enumerate() {
        let uoff = chunk.uoff;
        let usize = if ci == chunks.len() - 1 {
            img.len().checked_sub(uoff).context("Image too short")?
        } else {
            chunk.usize
        };
        let n = usize.div_ceil(chunk.bs);
        let mut hdr = vec![0; 16 + 8 * n];
        hdr[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        put(&mut hdr, 4, chunk.bs)?;
        put(&mut hdr, 12, usize)?;
        let mut blocks = vec![];
        let mut csum = 0;
        for j in 0..n {
            let a = uoff + j * chunk.bs;
            let us = chunk.bs.min(usize - j * chunk.bs);
            let cur = img.get(a..a + us).context("Image too short")?;
            let reuse = chunk.blocks.get(j).filter(|block| {
                block.uoff == a && block.us == us && old.get(a..a + us) == Some(cur)
            });
            let raw = match reuse {
                Some(block) => file[block.raw.clone()].to_vec(),
                None => pack(cur),
            };
            ensure!(lzo(&raw, us)? == cur, "block round trip");
            put(&mut hdr, 16 + 8 * j, raw.len())?;
            put(&mut hdr, 20 + 8 * j, us)?;
            csum += raw.len();
            blocks.push(raw);
        }
        put(&mut hdr, 8, csum)?;
        put(&mut head, chunk.entry, uoff)?;
        put(&mut head, chunk.entry + 4, usize)?;
        put(&mut head, chunk.entry + 8, pos)?;
        put(&mut head, chunk.entry + 12, hdr.len() + csum)?;
        pos += hdr.len() + csum;
        body.extend(hdr);
        for block in blocks {
            body.extend(block);
        }
    }
    head.extend(body);
    let start = first.uoff;
    let check = image(&head)?;
    ensure!(
        check.len() == img.len() && check.get(start..) == img.get(start..),
        "image round trip"
    );
    Ok(head)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_round_trips_and_ends_like_the_original() {
        let mut data = vec![];
        for i in 0..70_000u32 {
            data.extend_from_slice(&(i % 97).to_le_bytes());
            if i % 7 == 0 {
                data.push((i % 251) as u8);
            }
        }
        for slice in [&data[..], &data[..5], &data[..300], &vec![7; 40_000][..]] {
            let packed = pack(slice);
            assert_eq!(&packed[packed.len() - 3..], &[17, 0, 0]);
            assert_eq!(lzo(&packed, slice.len()).unwrap(), slice);
        }
        assert!(lzo(&pack(&data), data.len() - 1).is_err());
    }
}
