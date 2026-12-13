//! Streaming DSF, DSDIFF and SACD ISO. No driver receives raw one-bit data.
use crate::decoder::Format;
use anyhow::{bail, ensure, Context, Result};
use std::{
    f64::consts::PI,
    fs::File,
    io::{Cursor, Read, Seek, SeekFrom},
    path::Path,
    sync::{Arc, LazyLock},
};
const RATE: u32 = 88200;
const BLOCK: usize = 4096;

pub fn is_dsd(p: &Path) -> bool {
    matches!(crate::ext(p).as_str(), "dsf" | "dff" | "dsdiff" | "iso")
}
struct Header {
    rate: u32,
    ch: usize,
    offset: u64,
    bits: u64,
    planar: bool,
    reverse: bool,
    tag: Option<(u64, u64)>,
    dst: Vec<(u64, usize)>,
}
fn bytes<const N: usize>(f: &mut File, at: u64) -> Result<[u8; N]> {
    f.seek(SeekFrom::Start(at))?;
    let mut buf = [0; N];
    f.read_exact(&mut buf)?;
    Ok(buf)
}
impl Header {
    fn read(f: &mut File, index_dst: bool) -> Result<Self> {
        let len = f.metadata()?.len();
        let h = match &bytes::<4>(f, 0)? {
            b"DSD " => {
                let b = bytes::<92>(f, 0)?;
                let le = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
                let wide = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
                ensure!(
                    wide(4) == 28
                        && &b[28..32] == b"fmt "
                        && wide(32) == 52
                        && le(44) == 0
                        && &b[80..84] == b"data",
                    "DSF 文件头错误或格式不支持"
                );
                ensure!(
                    le(72) == 4096 && matches!(le(60), 1 | 8),
                    "不支持的 DSF 块大小或位序"
                );
                let ch = le(52) as usize;
                let bits = wide(64);
                let size = wide(84);
                ensure!(
                    (1..=8).contains(&ch)
                        && size >= 12
                        && size <= len - 80
                        && bits.div_ceil(32768) <= (size - 12) / (4096 * ch as u64),
                    "DSF 音频数据不完整"
                );
                let tag = wide(20);
                Self {
                    rate: le(56),
                    ch,
                    offset: 92,
                    bits,
                    planar: true,
                    reverse: le(60) == 1,
                    dst: vec![],
                    tag: if tag >= 80 + size && tag < len {
                        Some((tag, len - tag))
                    } else {
                        None
                    },
                }
            }
            b"FRM8" => Self::dff(f, len, index_dst)?,
            _ => bail!("无法识别的 DSD 文件头"),
        };
        ensure!(
            matches!(h.rate, 2_822_400 | 5_644_800 | 11_289_600 | 22_579_200),
            "仅支持 DSD64 / 128 / 256 / 512"
        );
        ensure!(h.bits >= h.rate as u64 / RATE as u64, "DSD 音频为空");
        Ok(h)
    }
    fn dff(f: &mut File, len: u64, index_dst: bool) -> Result<Self> {
        let size = u64::from_be_bytes(bytes(f, 4)?);
        ensure!(
            size >= 4 && size <= len - 12 && &bytes::<4>(f, 12)? == b"DSD ",
            "无效 DSDIFF 文件"
        );
        let mut rate = 0;
        let mut ch = 0;
        let mut tag = None;
        let mut data = None;
        let mut dst = vec![];
        let mut dst_count = None;
        let mut compression = None;
        let mut at = 16;
        let mut limit = 12 + size;
        let mut outer = None;
        while at < limit || outer.is_some() {
            if at >= limit {
                at = outer.take().unwrap();
                limit = 12 + size;
                continue;
            }
            ensure!(limit - at >= 12, "DFF 块头不完整");
            let id = bytes::<4>(f, at)?;
            let n = u64::from_be_bytes(bytes(f, at + 4)?);
            let start = at + 12;
            ensure!(n <= limit - start, "DFF 块越界");
            at = start + n + n % 2;
            match (&id, outer.is_some()) {
                (b"PROP", false) if n >= 4 && &bytes::<4>(f, start)? == b"SND " => {
                    outer = Some(at);
                    at = start + 4;
                    limit = start + n;
                }
                (b"FS  ", true) if n == 4 => rate = u32::from_be_bytes(bytes(f, start)?),
                (b"CHNL", true) if n >= 2 => {
                    ch = u16::from_be_bytes(bytes(f, start)?) as usize;
                    ensure!(
                        (1..=8).contains(&ch) && n >= 2 + ch as u64 * 4,
                        "DFF 声道无效"
                    )
                }
                (b"CMPR", true) => {
                    ensure!(n >= 4, "DFF 压缩标志不完整");
                    compression = Some(bytes::<4>(f, start)?)
                }
                (b"DST ", false) => {
                    ensure!(
                        n >= 18
                            && &bytes::<4>(f, start)? == b"FRTE"
                            && u64::from_be_bytes(bytes(f, start + 4)?) == 6,
                        "DST 缺少帧表"
                    );
                    let count = u32::from_be_bytes(bytes(f, start + 12)?) as usize;
                    ensure!(
                        u16::from_be_bytes(bytes(f, start + 16)?) == 75
                            && count > 0
                            && count <= 2_000_000,
                        "DST 帧数或帧率无效"
                    );
                    ensure!(dst_count.is_none(), "重复的 DST 音频块");
                    dst_count = Some(count);
                    if !index_dst {
                        continue;
                    }
                    let mut off = start + 18;
                    while off < start + n {
                        ensure!(start + n - off >= 12, "DST 块不完整");
                        let chunk = bytes::<12>(f, off)?;
                        let kind = &chunk[..4];
                        let len = u64::from_be_bytes(chunk[4..].try_into().unwrap());
                        off += 12;
                        ensure!(len <= start + n - off, "DST 块越界");
                        if kind == b"DSTF" {
                            ensure!(
                                dst.len() < count && (1..=65536).contains(&len),
                                "DST 帧无效"
                            );
                            dst.push((off, len as usize));
                        }
                        off += len + len % 2;
                    }
                    ensure!(dst.len() == count, "DST 帧数不符");
                }
                (b"DSD ", false) => data = Some((start, n)),
                (b"ID3 ", _) => tag = Some((start, n)),
                _ => {}
            }
        }
        let (offset, n) = if let Some(count) = dst_count {
            ensure!(
                ch > 0
                    && ch <= 6
                    && rate == 2822400
                    && data.is_none()
                    && compression == Some(*b"DST "),
                "仅支持 DSD64 DST"
            );
            (0, count as u64 * crate::sacd::BYTES as u64 * ch as u64)
        } else {
            ensure!(
                compression.is_none_or(|c| c == *b"DSD "),
                "DFF 压缩类型不支持"
            );
            data.context("DFF 缺少 DSD 数据")?
        };
        ensure!(ch != 0 && n % ch as u64 == 0, "DFF 声道数据不完整");
        Ok(Self {
            rate,
            ch,
            offset,
            bits: n / ch as u64 * 8,
            planar: false,
            reverse: false,
            tag,
            dst,
        })
    }
}
pub fn tags(p: &Path) -> Option<lofty::file::TaggedFile> {
    use lofty::{config::ParseOptions, file::FileType, probe::Probe};
    let mut f = File::open(p).ok()?;
    // Skip the entire audio chunk, including any DST frame index. Listing
    // cover art must not walk hundreds of thousands of compressed frames.
    let (at, n) = Header::read(&mut f, false).ok()?.tag?;
    if !(10..=32 * 1024 * 1024).contains(&n) {
        return None;
    }
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut b = vec![0; n as usize];
    f.read_exact(&mut b).ok()?;
    if !b.starts_with(b"ID3") {
        return None;
    }
    // Lofty's ID3 reader can operate on a tag alone with audio properties disabled.
    // Allow the reader to check for legacy footer tags even for very short ID3 blocks.
    b.extend([0; 160]);
    Probe::with_file_type(Cursor::new(b), FileType::Mpeg)
        .options(ParseOptions::new().read_properties(false))
        .read()
        .ok()
}

// Linear-phase Blackman-Harris low-pass centered at 32 kHz. Store the dot
// products of every 8 taps with all possible bit patterns, shared across tracks.
type Table = Vec<[f64; 256]>;
fn kernel(step: usize) -> Table {
    let taps = step * 8 * 32;
    let cutoff = 32000. / (RATE as f64 * step as f64 * 8.);
    let mut h = Vec::with_capacity(taps);
    for i in 0..taps {
        let x = i as f64 - (taps - 1) as f64 / 2.;
        let a = 2. * PI * i as f64 / (taps - 1) as f64;
        let window =
            0.35875 - 0.48829 * a.cos() + 0.14128 * (2. * a).cos() - 0.01168 * (3. * a).cos();
        h.push(window * (2. * PI * cutoff * x).sin() / (PI * x))
    }
    let sum = h.iter().sum::<f64>();
    h.as_chunks::<8>()
        .0
        .iter()
        .map(|group| {
            std::array::from_fn(|byte| {
                group
                    .iter()
                    .enumerate()
                    .map(|(bit, &k)| if byte & (128 >> bit) != 0 { k } else { -k })
                    .sum::<f64>()
                    / sum
            })
        })
        .collect()
}
static FILTERS: LazyLock<[std::sync::OnceLock<Arc<Table>>; 4]> = LazyLock::new(Default::default);

pub struct Dsd {
    file: File,
    iso: Option<Box<crate::sacd::Sacd>>,
    block_size: usize,
    dst: Option<scarletbook::DstDecoder>,
    header: Header,
    step: usize,
    frame: u64,
    pcm_frames: u64,
    cache: Vec<u8>,
    cached: u64,
    previous: (u64, Vec<u8>),
    table: Option<Arc<Table>>,
}
impl Dsd {
    pub fn open(p: &Path) -> Result<(Self, Format)> {
        let mut file = File::open(p)?;
        let (header, iso, block_size) = if crate::ext(p) == "iso" {
            let disc = crate::sacd::Sacd::open(file.try_clone()?)?;
            (
                Header {
                    rate: 2822400,
                    ch: disc.channels,
                    offset: 0,
                    bits: disc.frames as u64 * crate::sacd::BYTES as u64 * 8,
                    planar: false,
                    reverse: false,
                    tag: None,
                    dst: vec![],
                },
                Some(Box::new(disc)),
                crate::sacd::BYTES,
            )
        } else {
            (Header::read(&mut file, true)?, None, BLOCK)
        };
        let dst = (!header.dst.is_empty()).then(scarletbook::DstDecoder::new);
        let block_size = if dst.is_some() {
            crate::sacd::BYTES
        } else {
            block_size
        };
        let step = (header.rate / RATE / 8) as usize;
        let pcm_frames = header.bits / (step * 8) as u64;
        let fmt = Format {
            rate: RATE,
            channels: header.ch,
            bits: 1,
            frames: pcm_frames,
        };
        let cache = vec![0; block_size * header.ch];
        Ok((
            Self {
                file,
                iso,
                block_size,
                dst,
                header,
                step,
                frame: 0,
                pcm_frames,
                cache,
                cached: u64::MAX,
                previous: (u64::MAX, vec![0; block_size * fmt.channels]),
                table: None,
            },
            fmt,
        ))
    }
    pub fn rate(&self) -> u32 {
        self.header.rate
    }
    pub fn seek(&mut self, pos: u64) {
        self.frame = pos
    }
    // Read into channel planes in chronological MSB-first order, including FIR context.
    fn planes(&mut self, start: i64, length: usize) -> Result<Vec<Vec<u8>>> {
        let width = self.block_size;
        let h = &self.header;
        let mut v = vec![vec![0x69; length]; h.ch];
        let mut pos = start.max(0) as u64;
        let stop = (start + length as i64).max(0) as u64;
        let end = h.bits / 8;
        while pos < stop.min(end) {
            let block = pos / width as u64;
            // The FIR window overlaps block boundaries. Retain both blocks so
            // sequential playback never re-seeks a DST stream for the overlap.
            if self.cached != block {
                std::mem::swap(&mut self.cached, &mut self.previous.0);
                std::mem::swap(&mut self.cache, &mut self.previous.1);
            }
            if self.cached != block {
                self.cached = u64::MAX;
                if let Some(iso) = &mut self.iso {
                    iso.block(block.try_into()?, &mut self.cache)?;
                } else if let Some(dst) = &mut self.dst {
                    let (offset, n) = h.dst[block as usize];
                    let mut data = vec![0; n];
                    self.file.seek(SeekFrom::Start(offset))?;
                    self.file.read_exact(&mut data)?;
                    dst.decode(&data, h.ch as u8, &mut self.cache)
                        .map_err(|e| anyhow::anyhow!("DST 解码失败 {e:?}"))?;
                } else {
                    let first = block * width as u64;
                    let n = if h.planar {
                        BLOCK
                    } else {
                        (end - first).min(BLOCK as u64) as usize
                    };
                    self.file
                        .seek(SeekFrom::Start(h.offset + first * h.ch as u64))?;
                    self.file.read_exact(&mut self.cache[..n * h.ch])?;
                    if h.reverse {
                        for b in &mut self.cache {
                            *b = b.reverse_bits()
                        }
                    }
                }
                self.cached = block;
            }
            let local = pos as usize % width;
            let size = (width - local).min((stop.min(end) - pos) as usize);
            let i = (pos as i64 - start) as usize;
            for (c, plane) in v.iter_mut().enumerate() {
                if h.planar {
                    let offset = c * BLOCK + local;
                    plane[i..i + size].copy_from_slice(&self.cache[offset..offset + size])
                } else {
                    for j in 0..size {
                        plane[i + j] = self.cache[(local + j) * h.ch + c]
                    }
                }
            }
            pos += size as u64;
        }
        Ok(v)
    }
    pub fn read(&mut self, end: u64) -> Result<Vec<f32>> {
        let count = (self.pcm_frames.min(end) - self.frame).min(4096) as usize;
        if count == 0 {
            return Ok(vec![]);
        }
        let step = self.step;
        let table = self
            .table
            .get_or_insert_with(|| {
                FILTERS[step.trailing_zeros() as usize - 2]
                    .get_or_init(|| Arc::new(kernel(step)))
                    .clone()
            })
            .clone();
        let start = (self.frame * step as u64) as i64 - (table.len() / 2) as i64;
        let planes = self.planes(start, count * step + table.len())?;
        let mut out = vec![0.; count * self.header.ch];
        for (c, plane) in planes.iter().enumerate() {
            for i in 0..count {
                let row = &plane[i * step..i * step + table.len()];
                let mut acc = [0.; 4];
                for (values, bytes) in table.as_chunks::<4>().0.iter().zip(row.as_chunks::<4>().0) {
                    for k in 0..4 {
                        acc[k] += values[k][bytes[k] as usize]
                    }
                }
                out[i * self.header.ch + c] = acc.iter().sum::<f64>() as f32;
            }
        }
        self.frame += count as u64;
        Ok(out)
    }
}
