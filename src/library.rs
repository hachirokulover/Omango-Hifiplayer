use crate::{
    cue,
    decoder::{Decoder, Runtime},
    ext,
};
use anyhow::{ensure, Context, Result};
use lofty::{prelude::*, probe::Probe};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default, Debug)]
pub struct Track {
    pub id: i64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub codec: String,
    pub rate: u32,
    pub bits: u32,
    pub duration: f64,
    pub fav: bool,
    pub cue: String,
    pub number: i32,
    pub start: i64,
    pub end: i64,
    channels: usize,
    size: i64,
    mtime: i64,
}
impl Track {
    pub fn display(&self) -> String {
        if self.number > 0 {
            format!("{:02} · {}", self.number, self.title)
        } else {
            self.title.clone()
        }
    }
    pub fn quality(&self) -> String {
        if self.bits == 1 {
            return format!("DSD{}", self.rate / 44100);
        }
        if self.bits > 0 {
            format!("{} / {} bit", self.codec, self.bits)
        } else {
            self.codec.clone()
        }
    }
}
pub fn open(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    db.execute_batch("PRAGMA journal_mode=WAL;PRAGMA synchronous=NORMAL;PRAGMA foreign_keys=ON;PRAGMA cache_size=-16384;PRAGMA temp_store=MEMORY;")?;
    Ok(db)
}
pub fn init(path: &Path) -> Result<Connection> {
    let mut db = open(path)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let version: i32 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(version <= 3, "曲库格式过新");
    tx.execute_batch(include_str!("schema.sql"))?;
    if version < 2 {
        tx.execute_batch("ALTER TABLE tracks ADD COLUMN folder TEXT NOT NULL DEFAULT '';ALTER TABLE tracks ADD COLUMN metadata_revision INTEGER NOT NULL DEFAULT 0;CREATE INDEX IF NOT EXISTS tracks_folder ON tracks(folder COLLATE NOCASE,id);")?;
        let mut stmt = tx.prepare("SELECT id,path FROM tracks")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
            let (id, p) = row?;
            tx.execute(
                "UPDATE tracks SET folder=? WHERE id=?",
                params![folder(Path::new(&p)), id],
            )?;
        }
    }
    if version < 3 {
        tx.execute_batch(include_str!("cue_schema.sql"))?
    }
    tx.commit()?;
    Ok(db)
}
pub fn setting(db: &Connection, k: &str) -> String {
    db.query_row("SELECT value FROM settings WHERE key=?", [k], |r| r.get(0))
        .unwrap_or_default()
}
pub fn save(db: &Connection, k: &str, v: &str) -> Result<()> {
    db.execute(
        "INSERT INTO settings VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [k, v],
    )?;
    Ok(())
}
pub fn add(db: &Connection, p: &Path) -> Result<()> {
    let p = std::path::absolute(p)?;
    let direct = matches!(ext(&p).as_str(), "cue" | "iso") && p.is_file();
    ensure!(p.is_dir() || direct, "请选择文件夹、CUE 或 SACD ISO");
    db.execute(
        "INSERT OR IGNORE INTO roots(path,kind) VALUES(?,?)",
        params![p.to_string_lossy(), direct],
    )?;
    Ok(())
}
#[derive(Clone, Default, PartialEq)]
pub struct Query {
    pub filter: usize,
    pub group: Option<String>,
    pub text: String,
    pub sort: usize,
    pub desc: bool,
}
pub struct View {
    pub ids: Vec<i64>,
    pub groups: Vec<(String, usize)>,
    pub albums: usize,
}
pub fn query(db: &Connection, q: &Query) -> Result<View> {
    let field = ["", "", "", "album", "artist", "folder"][q.filter];
    let mut groups = vec![];
    let mut sql = "SELECT id FROM tracks WHERE hidden=0".to_string();
    let mut args = vec![];
    if q.filter == 1 {
        sql += " AND favorite=1"
    } else if q.filter == 2 {
        sql += " AND (sample_rate>48000 OR bit_depth>16)"
    }
    if !field.is_empty() {
        let mut st=db.prepare(&format!("SELECT {field},count(*) FROM tracks WHERE hidden=0 GROUP BY {field} COLLATE NOCASE ORDER BY {field} COLLATE NOCASE"))?;
        groups = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        if let Some(key) = &q.group {
            sql += &format!(" AND {field}=? COLLATE NOCASE");
            args.push(key.clone())
        }
    }
    if !q.text.trim().is_empty() {
        let term = q.text.trim();
        let escape = if term.contains(['%', '_', '\\']) {
            " ESCAPE '\\'"
        } else {
            ""
        };
        let pattern = format!(
            "%{}%",
            term.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let parts = ["title", "artist", "album", "path"].map(|col| {
            args.push(pattern.clone());
            format!("{col} LIKE ?{escape}")
        });
        sql += &format!(
            " AND id IN (SELECT rowid FROM tracks_fts WHERE {})",
            parts.join(" OR ")
        );
    }
    let sort = [
        "title COLLATE NOCASE",
        "artist COLLATE NOCASE",
        "album COLLATE NOCASE",
        "sample_rate",
        "duration",
    ][q.sort];
    sql += &format!(
        " ORDER BY {sort} {},id",
        if q.desc { "DESC" } else { "ASC" }
    );
    let mut st = db.prepare(&sql)?;
    let ids = st
        .query_map(params_from_iter(args), |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let albums = db.query_row(
        "SELECT COUNT(DISTINCT album) FROM tracks WHERE hidden=0",
        [],
        |r| r.get(0),
    )?;
    Ok(View {
        ids,
        groups,
        albums,
    })
}
pub fn get(db: &Connection, id: i64) -> Result<Track> {
    let sql="SELECT title,artist,album,codec,sample_rate,bit_depth,duration,favorite,
        coalesce(nullif(source_path,''),path),cue_path,cue_track,cue_start75,cue_end75 FROM tracks WHERE id=?";
    Ok(db.prepare_cached(sql)?.query_row([id], |r| {
        Ok(Track {
            id,
            title: r.get(0)?,
            artist: r.get(1)?,
            album: r.get(2)?,
            codec: r.get(3)?,
            rate: r.get(4)?,
            bits: r.get(5)?,
            duration: r.get(6)?,
            fav: r.get(7)?,
            path: r.get(8)?,
            cue: r.get(9)?,
            number: r.get(10)?,
            start: r.get(11)?,
            end: r.get(12)?,
            ..Default::default()
        })
    })?)
}
pub fn neighbor(db: &Connection, t: &Track, next: bool) -> Result<Option<i64>> {
    let (op, ord) = if next { (">", "ASC") } else { ("<", "DESC") };
    Ok(db.query_row(&format!("SELECT id FROM tracks WHERE cue_path=? AND cue_track{op}? AND hidden=0 ORDER BY cue_track {ord} LIMIT 1"),params![t.cue,t.number],|r|r.get(0)).optional()?)
}
pub fn audio(p: &Path) -> bool {
    crate::dsd::is_dsd(p)
        || matches!(
            ext(p).as_str(),
            "flac" | "wav" | "mp3" | "aac" | "m4a" | "wma"
        )
}
fn folder(p: &Path) -> String {
    p.parent()
        .unwrap_or(Path::new(""))
        .to_string_lossy()
        .into_owned()
}
fn sig(p: &Path) -> Result<(i64, i64)> {
    let m = p.metadata()?;
    Ok((
        m.len() as i64,
        m.modified()?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as i64,
    ))
}
fn tag(s: &str, cp: i32) -> Option<String> {
    let mut v = s.trim_matches(['\0', ' ']).to_owned();
    if v.chars().any(|c| c as u32 >= 128) && v.chars().all(|c| c as u32 <= 255) {
        let b = v.chars().map(|c| c as u8).collect::<Vec<_>>();
        if let Ok(t) = cue::text(&b, cp, false) {
            if cp != 0 || std::str::from_utf8(&b).is_ok() {
                v = t
            }
        }
    }
    (!v.is_empty() && !v.contains("??") && !v.contains('\u{fffd}')).then_some(v)
}
// Windows supplies tag values for formats without a native Lofty tag reader, e.g. WMA.
fn shell_tags(p: &Path, t: &mut Track) {
    use windows::{
        core::HSTRING,
        Win32::{System::Com::CoTaskMemFree, UI::Shell::PropertiesSystem::*},
    };
    unsafe {
        let Ok(store) = SHGetPropertyStoreFromParsingName::<_, _, IPropertyStore>(
            &HSTRING::from(p.as_os_str()),
            None,
            GPS_DEFAULT,
        ) else {
            return;
        };
        for (name, field) in [
            ("System.Title", &mut t.title),
            ("System.Music.Artist", &mut t.artist),
            ("System.Music.AlbumTitle", &mut t.album),
        ] {
            let mut key = PROPERTYKEY::default();
            if PSGetPropertyKeyFromName(&HSTRING::from(name), &mut key).is_err() {
                continue;
            }
            let Ok(value) = store.GetValue(&key) else {
                continue;
            };
            if let Ok(raw) = PSFormatForDisplayAlloc(&key, &value, PDFF_DEFAULT) {
                let text = raw.to_string();
                CoTaskMemFree(Some(raw.0.cast()));
                if let Some(v) = text.ok().and_then(|v| tag(&v, 0)) {
                    *field = v;
                }
            }
        }
    }
}
fn tags(p: &Path) -> Option<lofty::file::TaggedFile> {
    if crate::dsd::is_dsd(p) {
        if ext(p) == "iso" {
            return None;
        }
        return crate::dsd::tags(p);
    }
    Probe::open(p).and_then(|v| v.read()).ok()
}
pub fn inspect(p: &Path, cp: i32) -> Result<Track> {
    let dec = Decoder::open(p)?;
    let f = dec.fmt;
    let (size, mtime) = sig(p)?;
    let mut t = Track {
        path: p.to_string_lossy().into_owned(),
        title: p
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        album: p
            .parent()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        codec: ext(p).to_uppercase(),
        rate: dec.dsd_rate().unwrap_or(f.rate),
        bits: f.bits,
        channels: f.channels,
        duration: f.duration(),
        end: -1,
        size,
        mtime,
        ..Default::default()
    };
    if let Some(file) = tags(p) {
        for a in file.tags().iter().chain(file.primary_tag()) {
            if let Some(s) = a.title().and_then(|s| tag(&s, cp)) {
                t.title = s
            }
            if let Some(s) = a.album().and_then(|s| tag(&s, cp)) {
                t.album = s
            }
            if let Some(s) = a.artist().and_then(|s| tag(&s, cp)) {
                t.artist = s
            }
        }
    }
    if ext(p) == "wma" || (t.artist.is_empty() && ext(p) == "m4a") {
        shell_tags(p, &mut t)
    }
    if ext(p) == "wav" {
        riff_tags(p, cp, &mut t)?
    }
    Ok(t)
}
fn riff_tags(p: &Path, cp: i32, t: &mut Track) -> Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(p)?;
    file.seek(SeekFrom::Start(12))?;
    let mut h = [0; 8];
    while file.read_exact(&mut h).is_ok() {
        let n = u32::from_le_bytes(h[4..].try_into()?) as i64;
        if &h[..4] != b"LIST" || !(4..=4_194_304).contains(&n) {
            file.seek(SeekFrom::Current(n + n % 2))?;
            continue;
        }
        let mut v = vec![0; n as usize];
        file.read_exact(&mut v)?;
        file.seek(SeekFrom::Current(n % 2))?;
        if &v[..4] != b"INFO" {
            continue;
        }
        let mut i = 4;
        while i + 8 <= v.len() {
            let len = u32::from_le_bytes(v[i + 4..i + 8].try_into()?) as usize;
            if i + 8 + len > v.len() {
                break;
            }
            let b = &v[i + 8..i + 8 + len];
            if let Ok(s) = cue::text(
                b,
                cp,
                t.path
                    .chars()
                    .any(|c| ('\u{3040}'..='\u{30ff}').contains(&c)),
            ) {
                if let Some(s) = tag(&s, 0) {
                    match &v[i..i + 4] {
                        b"INAM" => t.title = s,
                        b"IART" => t.artist = s,
                        b"IPRD" => t.album = s,
                        _ => {}
                    }
                }
            }
            i += 8 + len + len % 2;
        }
    }
    Ok(())
}
pub fn artwork(p: &Path) -> Option<Vec<u8>> {
    if let Some(file) = tags(p) {
        for tag in file.tags() {
            if let Some(pic) = tag.pictures().first() {
                if pic.data().len() < 32 * 1024 * 1024 {
                    return Some(pic.data().to_vec());
                }
            }
        }
    }
    for stem in [
        p.file_stem()?.to_str()?,
        "cover",
        "folder",
        "front",
        "album",
        "封面",
    ] {
        for ext in ["jpg", "jpeg", "png", "bmp"] {
            let f = p.with_file_name(format!("{stem}.{ext}"));
            if f.metadata().is_ok_and(|m| m.len() < 32 * 1024 * 1024) {
                return fs::read(f).ok();
            }
        }
    }
    None
}
struct Index<'a> {
    db: &'a Connection,
    stamp: i64,
    cp: i32,
}
impl Index<'_> {
    fn write(&self, t: &Track, root: i64, cs: (i64, i64)) -> Result<()> {
        let cue = t.number > 0;
        let key = if cue {
            format!("{}|track={}", t.cue, t.number)
        } else {
            t.path.clone()
        };
        let source = if cue { t.path.as_str() } else { "" };
        self.db
            .prepare_cached(include_str!("upsert.sql"))?
            .execute(params![
                root,
                key,
                t.title,
                t.artist,
                t.album,
                t.codec,
                t.rate,
                t.bits,
                t.channels,
                t.duration,
                t.size,
                t.mtime,
                self.stamp,
                folder(Path::new(&t.path)),
                100_000 + self.cp,
                source,
                t.cue,
                t.number,
                t.start,
                t.end,
                cs.0,
                cs.1,
                false
            ])?;
        Ok(())
    }
    fn index(&self, p: &Path, root: i64) -> Result<usize> {
        let key = p.to_string_lossy();
        let signature = sig(p)?;
        if ext(p) == "iso" {
            let cached:bool=self.db.query_row("SELECT EXISTS(SELECT 1 FROM tracks WHERE cue_path=? AND cue_size=? AND cue_mtime=? AND metadata_revision=?)",params![key,signature.0,signature.1,100_000+self.cp],|r|r.get(0))?;
            if cached {
                self.db.execute(
                    "UPDATE tracks SET seen=?,root_id=? WHERE cue_path=?",
                    params![self.stamp, root, key],
                )?;
                return Ok(0);
            }
            let disc = crate::sacd::Sacd::open(fs::File::open(p)?)?;
            let tracks = disc.tracks(p)?;
            let tx = self.db.unchecked_transaction()?;
            for tr in &tracks {
                let t = Track {
                    path: key.to_string(),
                    cue: key.to_string(),
                    title: tr.title.clone(),
                    artist: tr.artist.clone(),
                    album: tr.album.clone(),
                    codec: "ISO".into(),
                    number: tr.number,
                    start: tr.start,
                    end: tr.end,
                    channels: disc.channels,
                    rate: 2_822_400,
                    bits: 1,
                    size: signature.0,
                    mtime: signature.1,
                    duration: (tr.end - tr.start) as f64 / 75.,
                    ..Default::default()
                };
                self.write(&t, root, signature)?;
            }
            tx.execute(
                "DELETE FROM tracks WHERE cue_path=? AND seen<>?",
                params![key, self.stamp],
            )?;
            tx.commit()?;
            return Ok(tracks.len());
        }
        if ext(p) != "cue" {
            let sql = "UPDATE tracks SET seen=?1,root_id=?2
                WHERE path=?3 AND file_size=?4 AND mtime=?5 AND metadata_revision=?6";
            let count = self.db.prepare_cached(sql)?.execute(params![
                self.stamp,
                root,
                key,
                signature.0,
                signature.1,
                100_000 + self.cp
            ])?;
            if count > 0 {
                return Ok(0);
            }
            self.write(&inspect(p, self.cp)?, root, (0, 0))?;
            return Ok(1);
        }
        let sheet = cue::read(p, self.cp)?;
        let mut cached=self.db.prepare_cached("SELECT DISTINCT source_path,file_size,mtime FROM tracks WHERE cue_path=? AND cue_size=? AND cue_mtime=? AND metadata_revision=?")?;
        let old = cached
            .query_map(
                params![key, signature.0, signature.1, 100_000 + self.cp],
                |r| {
                    Ok((
                        PathBuf::from(r.get::<_, String>(0)?),
                        (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?),
                    ))
                },
            )?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        if !old.is_empty()
            && sheet.entries.iter().all(|e| {
                old.get(&e.file)
                    .is_some_and(|&s| sig(&e.file).ok() == Some(s))
            })
        {
            self.db.execute(
                "UPDATE tracks SET seen=?,root_id=? WHERE cue_path=?",
                params![self.stamp, root, key],
            )?;
            return Ok(0);
        }
        let mut sources = HashMap::new();
        let mut tracks = vec![];
        for e in sheet.entries {
            if !sources.contains_key(&e.file) {
                sources.insert(e.file.clone(), inspect(&e.file, self.cp)?);
            }
            let mut t = sources[&e.file].clone();
            let end = if e.end < 0 {
                t.duration
            } else {
                e.end as f64 / 75.
            };
            ensure!(
                end > e.start as f64 / 75. && end <= t.duration + 0.5 / t.rate as f64,
                "CUE 超出音频范围"
            );
            t.duration = end - e.start as f64 / 75.;
            t.start = e.start;
            t.end = e.end;
            t.number = e.number;
            t.cue = key.to_string();
            t.title = if e.title.is_empty() {
                format!("曲目 {}", e.number)
            } else {
                e.title
            };
            if !e.artist.is_empty() {
                t.artist = e.artist
            } else if !sheet.artist.is_empty() {
                t.artist = sheet.artist.clone()
            }
            if !sheet.album.is_empty() {
                t.album = sheet.album.clone()
            }
            tracks.push(t)
        }
        let tx = self.db.unchecked_transaction()?;
        for t in &tracks {
            self.write(t, root, signature)?
        }
        tx.execute(
            "DELETE FROM tracks WHERE cue_path=? AND seen<>?",
            params![key, self.stamp],
        )?;
        tx.execute("UPDATE tracks SET hidden=1 WHERE path IN (SELECT source_path FROM tracks WHERE cue_path=?)",params![key])?;
        tx.commit()?;
        Ok(tracks.len())
    }
}
pub fn scan(
    path: &Path,
    cancel: Arc<AtomicBool>,
    mut progress: impl FnMut(String),
) -> Result<String> {
    let _rt = Runtime::new()?;
    let db = open(path)?;
    let cp = setting(&db, "tag_codepage")
        .parse::<i32>()
        .unwrap_or_default()
        .clamp(0, 65001);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos() as i64;
    let idx = Index { db: &db, stamp, cp };
    let roots = db
        .prepare("SELECT id,path,kind FROM roots ORDER BY kind DESC,id")?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                PathBuf::from(r.get::<_, String>(1)?),
                r.get::<_, bool>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut files = vec![];
    let mut seen = HashSet::new();
    let mut ok = HashSet::new();
    let mut errors = vec![];
    for (id, p, direct) in roots {
        ok.insert(id);
        if direct && matches!(p.try_exists(), Ok(false)) && p.parent().is_some_and(Path::is_dir) {
            continue;
        }
        if (!direct && !p.is_dir()) || (direct && !p.is_file()) {
            ok.remove(&id);
            errors.push(format!("无法访问 {}", p.display()));
            continue;
        }
        for e in walkdir::WalkDir::new(p) {
            if cancel.load(Ordering::Relaxed) {
                return Ok("扫描已取消".into());
            }
            match e {
                Ok(e) if e.file_type().is_file() && (audio(e.path()) || ext(e.path()) == "cue") => {
                    let key = e.path().to_string_lossy().to_lowercase();
                    if seen.insert(key) {
                        files.push((id, e.into_path(), direct))
                    }
                }
                Err(e) => {
                    ok.remove(&id);
                    errors.push(e.to_string())
                }
                _ => {}
            }
        }
    }
    files.sort_by_key(|(_, p, _)| ext(p) != "cue");
    let mut updates = 0;
    for (i, (root, p, direct)) in files.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Ok("扫描已取消".into());
        }
        match idx.index(p, *root).with_context(|| p.display().to_string()) {
            Ok(n) => updates += n,
            // A music folder may also contain ordinary data images. A user
            // explicitly opening such a file should still get a clear error.
            Err(e)
                if !direct
                    && matches!(
                        e.downcast_ref::<scarletbook::Error>(),
                        Some(scarletbook::Error::NotScarletbook)
                    ) => {}
            Err(e) => {
                errors.push(format!("{e:#}"));
                ok.remove(root);
            }
        }
        if i % 64 == 0 {
            progress(format!("扫描中  {} / {}", i + 1, files.len()))
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Ok("扫描已取消".into());
    }
    let tx = db.unchecked_transaction()?;
    for id in ok {
        tx.execute(
            "DELETE FROM tracks WHERE root_id=? AND seen<>?",
            params![id, stamp],
        )?;
    }
    tx.execute_batch("UPDATE tracks SET hidden=1 WHERE hidden=0 AND cue_path='' AND path IN (SELECT source_path FROM tracks WHERE cue_path<>'');
 UPDATE tracks SET hidden=0 WHERE hidden=1 AND NOT EXISTS(SELECT 1 FROM tracks AS c WHERE c.source_path=tracks.path AND c.cue_path<>'');")?;
    tx.commit()?;
    Ok(if errors.is_empty() {
        format!("扫描完成 · 更新 {updates} 条记录")
    } else {
        format!("{} 项未能读取 · {}", errors.len(), errors[0])
    })
}
