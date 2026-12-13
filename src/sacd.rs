//! Local, readable SACD images. The timeline uses the same 75 Hz units as CUE.
use anyhow::{ensure, Context, Result};
use scarletbook::{Disc, FrameStatus, SeekPolicy, Slot, SpeculativeOptions, TrackAudioCursor};
use std::{fs::File, io::BufReader, path::Path};
pub const BYTES: usize = 4704;
pub struct Track {
    pub number: i32,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub start: i64,
    pub end: i64,
}
pub struct Sacd {
    disc: Disc<BufReader<File>>,
    slot: Slot,
    pub channels: usize,
    pub frames: u32,
    cursor: Option<TrackAudioCursor>,
    next: u32,
}
impl Sacd {
    pub fn open(file: File) -> Result<Self> {
        let mut disc = Disc::open(BufReader::with_capacity(128 * 1024, file))
            .context("无法读取 SACD 目录，请确认是未加密的 SACD ISO")?;
        let area = disc
            .toc()
            .areas
            .iter()
            .filter(|a| {
                !a.tracks.is_empty()
                    && a.playtime_frames() > 0
                    && (1..=6).contains(&a.channel_count)
            })
            .min_by_key(|a| a.slot != Slot::TwoChannel)
            .context("SACD 没有可用音轨")?;
        let (slot, channels, frames) = (
            area.slot,
            area.channel_count as usize,
            area.playtime_frames(),
        );
        let mut options = SpeculativeOptions::default();
        options.exact_when_suspect = true;
        disc.set_seek_policy(slot, SeekPolicy::Speculative(options))?;
        Ok(Self {
            disc,
            slot,
            channels,
            frames,
            cursor: None,
            next: 0,
        })
    }
    pub fn tracks(&self, path: &Path) -> Result<Vec<Track>> {
        let toc = self.disc.toc();
        let meta = &toc.master.text;
        let album = meta
            .album_title
            .clone()
            .or_else(|| meta.disc_title.clone())
            .unwrap_or_else(|| {
                path.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
        let area = toc.area(self.slot).context("SACD 区域不可用")?;
        area.tracks
            .iter()
            .map(|t| {
                self.disc.check_track(self.slot, t.number.into())?;
                ensure!(
                    t.duration_frames > 0 && t.end_frame() <= self.frames,
                    "SACD 音轨时间越界"
                );
                Ok(Track {
                    number: t.number.into(),
                    title: t
                        .text
                        .title
                        .clone()
                        .unwrap_or_else(|| format!("曲目 {:02}", t.number)),
                    artist: t
                        .text
                        .performer
                        .clone()
                        .or_else(|| meta.album_artist.clone())
                        .or_else(|| meta.disc_artist.clone())
                        .unwrap_or_default(),
                    album: album.clone(),
                    start: t.start_frame.into(),
                    end: t.end_frame().into(),
                })
            })
            .collect()
    }
    pub fn block(&mut self, n: u32, dst: &mut [u8]) -> Result<()> {
        if self.cursor.is_none() || self.next != n {
            self.cursor = Some(
                self.disc
                    .range_audio(self.slot, n, self.frames)?
                    .into_cursor(),
            )
        }
        let frame = self
            .cursor
            .as_mut()
            .unwrap()
            .next_frame(self.disc.image_mut())
            .context("SACD 音频提前结束")??;
        ensure!(
            frame.number == n && frame.data.len() == dst.len(),
            "SACD 音频帧长度或位置异常"
        );
        ensure!(
            matches!(
                frame.status,
                FrameStatus::Dsd | FrameStatus::Decoded | FrameStatus::Missing
            ),
            "无法解码 SACD 帧 {n}，请检查镜像是否完整且未加密"
        );
        dst.copy_from_slice(&frame.data);
        self.next = n + 1;
        Ok(())
    }
}
