use anyhow::{bail, ensure, Context, Result};
use encoding_rs::{GB18030, SHIFT_JIS, UTF_16BE, UTF_16LE};
use std::{
    fs,
    path::{Path, PathBuf},
};
pub fn text(bytes: &[u8], code: i32, jp: bool) -> Result<String> {
    if bytes.starts_with(&[255, 254]) || bytes.starts_with(&[254, 255]) {
        let enc = if bytes[0] == 255 { UTF_16LE } else { UTF_16BE };
        return Ok(enc
            .decode_without_bom_handling_and_without_replacement(&bytes[2..])
            .context("无效 UTF-16")?
            .into_owned());
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Ok(s.trim_start_matches('\u{feff}').to_string());
    }
    ensure!(code != 65001, "无效 UTF-8");
    let enc = if code == 932 || (jp && code == 0) {
        SHIFT_JIS
    } else {
        GB18030
    };
    Ok(enc
        .decode_without_bom_handling_and_without_replacement(bytes)
        .context("请更改标签编码")?
        .into_owned())
}
#[derive(Default)]
pub struct Entry {
    pub file: PathBuf,
    pub title: String,
    pub artist: String,
    pub number: i32,
    pub start: i64,
    pub end: i64,
}
#[derive(Default)]
pub struct Sheet {
    pub album: String,
    pub artist: String,
    pub entries: Vec<Entry>,
}
fn resolve(dir: &Path, name: &str) -> Result<PathBuf> {
    let path = std::path::absolute(dir.join(name))?;
    if path.is_file() {
        return Ok(path);
    }
    let mut found = fs::read_dir(path.parent().context("CUE 路径错误")?)?
        .flatten()
        .map(|x| x.path())
        .filter(|p| p.file_stem() == path.file_stem() && crate::library::audio(p));
    let file = found.next().context("找不到整轨音频")?;
    ensure!(found.next().is_none(), "存在多个同名音频");
    Ok(file)
}
fn parse(path: &Path, s: &str) -> Result<Sheet> {
    let mut sheet = Sheet::default();
    let mut file = None;
    let mut current = None;
    let mut last = 0;
    for line in s.lines() {
        let Some((key, val)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let val = val.trim();
        let arg = val.trim_matches('"').to_string();
        match key.to_ascii_uppercase().as_str() {
            "FILE" => {
                let name = if let Some(q) = val.strip_prefix('"') {
                    q.rsplit_once('"').context("FILE 引号缺失")?.0
                } else {
                    val.rsplit_once(char::is_whitespace)
                        .context("FILE 格式错误")?
                        .0
                };
                file = Some(resolve(path.parent().unwrap_or(Path::new(".")), name)?);
                current = None;
            }
            "TRACK" => {
                let mut iter = val.split_whitespace();
                let n = iter.next().context("缺少轨号")?.parse::<i32>()?;
                ensure!(
                    n > last && iter.next().is_some_and(|v| v.eq_ignore_ascii_case("AUDIO")),
                    "仅支持递增的 AUDIO 轨道"
                );
                last = n;
                current = Some(sheet.entries.len());
                sheet.entries.push(Entry {
                    file: file.clone().context("缺少 FILE")?,
                    number: n,
                    start: -1,
                    end: -1,
                    ..Default::default()
                })
            }
            "TITLE" | "PERFORMER" => {
                let title = key.eq_ignore_ascii_case("TITLE");
                let dest = if let Some(i) = current {
                    let e = &mut sheet.entries[i];
                    if title {
                        &mut e.title
                    } else {
                        &mut e.artist
                    }
                } else if title {
                    &mut sheet.album
                } else {
                    &mut sheet.artist
                };
                *dest = arg
            }
            "INDEX" => {
                let mut iter = val.split_whitespace();
                if iter.next() != Some("01") {
                    continue;
                }
                let i = current.context("缺少 TRACK")?;
                let time = iter
                    .next()
                    .context("缺少 INDEX 时间")?
                    .split(':')
                    .map(str::parse::<u32>)
                    .collect::<Result<Vec<_>, _>>()?;
                ensure!(
                    time.len() == 3 && time[1] < 60 && time[2] < 75 && sheet.entries[i].start < 0,
                    "无效 INDEX 01"
                );
                let frame = (time[0] as i64 * 60 + time[1] as i64) * 75 + time[2] as i64;
                sheet.entries[i].start = frame;
                if i > 0 && sheet.entries[i - 1].file == sheet.entries[i].file {
                    ensure!(sheet.entries[i - 1].start < frame, "分轨时间必须递增");
                    sheet.entries[i - 1].end = frame
                }
            }
            _ => {}
        }
    }
    ensure!(
        !sheet.entries.is_empty() && sheet.entries.iter().all(|t| t.start >= 0),
        "缺少音轨或 INDEX 01"
    );
    Ok(sheet)
}
pub fn read(path: &Path, code: i32) -> Result<Sheet> {
    ensure!(path.metadata()?.len() <= 4194304, "CUE 超过 4 MiB");
    let bytes = fs::read(path)?;
    let jp = path
        .to_string_lossy()
        .chars()
        .any(|c| ('\u{3040}'..='\u{30ff}').contains(&c));
    let mut err = String::new();
    for cp in [code, 932, 54936] {
        match text(&bytes, cp, jp).and_then(|s| parse(path, &s)) {
            Ok(s) => return Ok(s),
            Err(e) => err = e.to_string(),
        }
        if code != 0 || std::str::from_utf8(&bytes).is_ok() {
            break;
        }
    }
    bail!("{err}")
}
