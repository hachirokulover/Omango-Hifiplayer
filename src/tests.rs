use crate::{audio::*, decoder::*, library::*, order::Order};
use anyhow::Result;
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

fn wave(p: &Path) -> Result<()> {
    let mut v = b"RIFF".to_vec();
    let frames = 96000u32;
    v.extend((36 + frames * 4).to_le_bytes());
    v.extend(b"WAVEfmt ");
    v.extend(16u32.to_le_bytes());
    for x in [1u16, 2] {
        v.extend(x.to_le_bytes())
    }
    v.extend(48000u32.to_le_bytes());
    v.extend(192000u32.to_le_bytes());
    for x in [4u16, 16] {
        v.extend(x.to_le_bytes())
    }
    v.extend(b"data");
    v.extend((frames * 4).to_le_bytes());
    for i in 0..frames {
        let sample = ((i % 128) as i16 - 64) * 10;
        v.extend(sample.to_le_bytes());
        v.extend((-sample).to_le_bytes());
    }
    fs::write(p, v)?;
    Ok(())
}
fn decode(path: &Path, start: i64, end: i64, seek: f64) -> Result<Vec<f32>> {
    let mut d = Decoder::open(path)?;
    d.range(start, end, seek)?;
    let mut out = vec![];
    loop {
        let v = d.read()?;
        if v.is_empty() {
            break;
        }
        out.extend(v)
    }
    Ok(out)
}
#[test]
fn accurate_boundaries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("测试.wav");
    wave(&file)?;
    let full = decode(&file, 0, -1, 0.)?;
    assert_eq!(full.len(), 192000);
    assert_eq!(decode(&file, 37, 112, 0.)?, &full[47360..143360]);
    assert_eq!(decode(&file, 37, 112, 0.5)?, &full[95360..143360]);
    assert!(decode(&file, 37, 151, 0.).is_err());
    Ok(())
}
#[test]
fn upgrade_and_scan() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let path = root.join("old.db");
    let db = rusqlite::Connection::open(&path)?;
    db.execute_batch(include_str!("schema.sql"))?;
    db.execute_batch("INSERT INTO roots VALUES(1,'dummy');INSERT INTO tracks(id,root_id,path,title,artist,album,codec,favorite) VALUES(1,1,'a.wav','test','a','b','WAV',1);PRAGMA user_version=1;")?;
    save(&db, "playback_mode", "3")?;
    drop(db);
    let db = init(&path)?;
    assert_eq!(setting(&db, "playback_mode"), "3");
    assert_eq!(
        query(
            &db,
            &Query {
                filter: 1,
                ..Default::default()
            }
        )?
        .ids,
        vec![1]
    );
    db.execute_batch("DELETE FROM tracks;DELETE FROM roots;")?;
    let f = root.join("音源.wav");
    wave(&f)?;
    add(&db, root)?;
    let scan = || crate::library::scan(&path, Arc::default(), |_| {});
    scan()?;
    assert_eq!(query(&db, &Query::default())?.ids.len(), 1);
    let c = root.join("整理.cue");
    let contents="TITLE \"青い空\"\nPERFORMER \"夜空\"\nFILE \"音源.wav\" WAVE\nTRACK 01 AUDIO\nTITLE \"Zulu\"\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nTITLE \"Alpha%_\"\nINDEX 00 00:00:74\nINDEX 01 00:01:00\n";
    fs::write(&c, contents)?;
    add(&db, &c)?;
    scan()?;
    let ids = query(&db, &Query::default())?.ids;
    assert_eq!(ids.len(), 2);
    let t = get(&db, ids[1])?;
    assert_eq!(t.number, 1);
    assert_eq!(neighbor(&db, &t, true)?, Some(ids[0]));
    assert_eq!(
        query(
            &db,
            &Query {
                text: "%_".into(),
                ..Default::default()
            }
        )?
        .ids,
        vec![ids[0]]
    );
    assert_eq!(
        query(
            &db,
            &Query {
                filter: 3,
                group: Some("青い空".into()),
                ..Default::default()
            }
        )?
        .ids,
        ids
    );
    db.execute("UPDATE tracks SET favorite=1 WHERE id=?", [t.id])?;
    assert!(scan()?.contains("更新 0"));
    fs::write(&c, contents.replace("Zulu", "曲目一"))?;
    scan()?;
    assert!(get(&db, t.id)?.fav);
    assert_eq!(get(&db, t.id)?.title, "曲目一");
    fs::write(&c, contents.replace("00:01:00", "00:01:80"))?;
    assert!(scan()?.contains("未能读取"));
    assert_eq!(query(&db, &Query::default())?.ids, ids);
    fs::remove_file(c)?;
    scan()?;
    let now = query(&db, &Query::default())?.ids;
    assert_eq!(now.len(), 1);
    assert_eq!(get(&db, now[0])?.number, 0);
    Ok(())
}
#[test]
fn playback_order() {
    let mut q = Order::default();
    q.reset((1..=20).collect());
    assert_eq!(q.step(20, 0, true, true), None);
    assert_eq!(q.step(20, 1, true, true), Some(1));
    assert_eq!(q.step(1, 1, false, false), Some(20));
    assert_eq!(q.step(3, 2, true, true), Some(3));
    assert_eq!(q.step(3, 2, true, false), Some(4));
    let mut id = 1;
    for round in 0..35 {
        let mut seen = std::collections::HashSet::new();
        if round == 0 {
            seen.insert(id);
        }
        for _ in seen.len()..20 {
            let next = q.step(id, 3, true, true).unwrap();
            assert_ne!(id, next);
            assert!(seen.insert(next));
            id = next;
        }
    }
    let last = q.step(id, 3, false, false).unwrap();
    assert_eq!(q.step(last, 3, true, false), Some(id));
    q.reset(vec![42]);
    assert_eq!(q.step(42, 3, true, true), Some(42));
    q.reset(vec![]);
    assert_eq!(q.step(42, 3, true, true), None);
}
#[test]
fn legacy_encodings() -> Result<()> {
    for (codec, cp, value) in [
        (encoding_rs::GB18030, 54936, "星空与夜曲"),
        (encoding_rs::SHIFT_JIS, 932, "青い空"),
    ] {
        assert_eq!(crate::cue::text(&codec.encode(value).0, cp, false)?, value)
    }
    Ok(())
}
#[test]
#[ignore = "Set OMANGO_FIXTURES to a directory with reference-24bit-96k.wav and .flac"]
fn lossless() -> Result<()> {
    let p = std::env::var("OMANGO_FIXTURES")?;
    let mut reference = vec![];
    for ext in ["wav", "flac"] {
        let f = Path::new(&p).join(format!("reference-24bit-96k.{ext}"));
        let full = decode(&f, 0, -1, 0.)?;
        assert_eq!(full.len(), 576000);
        let part = decode(&f, 37, 112, 0.25)?;
        assert_eq!(part.len(), 144000);
        assert!(part == full[142720..286720]);
        if !reference.is_empty() {
            assert!(reference == full)
        }
        reference = full;
    }
    Ok(())
}
#[test]
#[ignore = "Uses real device with 1% software volume"]
fn output() -> Result<()> {
    let _rt = Runtime::new()?;
    let list = devices();
    let name = std::env::var("OMANGO_OUTPUT").unwrap_or_else(|_| list[0].name.clone());
    let dev = list
        .iter()
        .find(|x| x.name == name)
        .expect("device not installed");
    let engine = Engine::new(dev.key.clone(), 0);
    let dir = tempfile::tempdir()?;
    let f = if std::env::var_os("OMANGO_TEST_DSD").is_some() {
        let f = dir.path().join("song.dsf");
        fs::write(&f, dsf(2822400, &dsd_signal(2822400, 110)))?;
        f
    } else {
        let f = dir.path().join("audio.wav");
        wave(&f)?;
        f
    };
    let wait = |pred: fn(&State) -> bool| {
        let now = Instant::now();
        loop {
            let s = engine.state.lock().unwrap().clone();
            assert!(s.error.is_empty(), "{s:?}");
            if pred(&s) {
                return s;
            }
            assert!(now.elapsed().as_secs() < 6, "{s:?}");
            std::thread::sleep(Duration::from_millis(8));
        }
    };
    engine.send(Cmd::Gain(0.01));
    engine.send(Cmd::Play(
        Song {
            path: f,
            start: 25,
            end: 100,
        },
        42,
    ));
    let s = wait(|s| s.playing && s.position > 0.05);
    println!("{name} {}", s.info);
    assert_eq!(s.duration, 1.);
    engine.send(Cmd::Pause);
    wait(|s| s.paused);
    engine.send(Cmd::Seek(0.5));
    wait(|s| s.position >= 0.5 && s.paused);
    engine.send(Cmd::Pause);
    wait(|s| s.ended && s.serial == 42);
    engine.send(Cmd::Stop);
    wait(|s| !s.ended && !s.playing);
    Ok(())
}
#[test]
#[ignore = "synthetic database performance run"]
fn large_library() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = init(&dir.path().join("perf.db"))?;
    db.execute_batch("WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<100000) INSERT INTO tracks(path,title,album,artist,codec) SELECT 'f'||i,'Track '||i,'Album '||(i%500),'artist','FLAC' FROM n")?;
    let now = Instant::now();
    assert_eq!(query(&db, &Query::default())?.ids.len(), 100000);
    println!("100k ids + album stats: {:?}", now.elapsed());
    let now = Instant::now();
    assert_eq!(
        query(
            &db,
            &Query {
                text: "Track 999".into(),
                ..Default::default()
            }
        )?
        .ids
        .len(),
        111
    );
    println!("Search + stats: {:?}", now.elapsed());
    Ok(())
}
#[test]
#[ignore = "Set OMANGO_ISO to the scarletbook synthetic images folder"]
fn sacd_images() -> Result<()> {
    let samples = std::env::var("OMANGO_ISO")?;
    let dir = tempfile::tempdir()?;
    let dbpath = dir.path().join("index.sqlite3");
    let db = init(&dbpath)?;
    for (file, ch) in [
        ("full-text", 2),
        ("dsd-stereo-mch-2048", 2),
        ("dst-features-2ch-6ch", 2),
        ("dsd-5ch-only", 5),
        ("dst-stereo-5ch-2064", 2),
    ] {
        let p = Path::new(&samples).join(format!("{file}.iso"));
        let disc = crate::sacd::Sacd::open(fs::File::open(&p)?)?;
        let tracks = disc.tracks(&p)?;
        println!(
            "{file}: {} channels, {} tracks",
            disc.channels,
            tracks.len()
        );
        assert_eq!(disc.channels, ch);
        if file == "full-text" {
            assert_eq!(tracks.len(), 3);
            assert_eq!(tracks[0].title, "Title 1");
            assert_eq!(tracks[0].album, "Album title");
            add(&db, &p)?;
        }
        let all = decode(&p, 0, -1, 0.)?;
        assert_eq!(all.len(), disc.frames as usize * 1176 * ch);
        assert!(all.iter().any(|x| x.abs() > 1e-6));
        for t in tracks {
            let v = decode(&p, t.start, t.end, 0.)?;
            assert!(v == all[t.start as usize * 1176 * ch..t.end as usize * 1176 * ch]);
            let mid = v.len() / ch / 2;
            let tail = decode(&p, t.start, t.end, mid as f64 / 88200.)?;
            assert!(tail == v[mid * ch..]);
        }
    }
    scan(&dbpath, Arc::default(), |_| {})?;
    let ids = query(&db, &Query::default())?.ids;
    assert_eq!(ids.len(), 3);
    let t = get(&db, ids[0])?;
    assert_eq!(t.codec, "ISO");
    assert_eq!(t.rate, 2822400);
    let bad = dir.path().join("ordinary.iso");
    fs::write(&bad, b"Not a SACD")?;
    assert!(Decoder::open(&bad).is_err());
    add(&db, dir.path())?;
    assert!(scan(&dbpath, Arc::default(), |_| {})?.contains("更新 0"));
    add(&db, &bad)?;
    assert!(scan(&dbpath, Arc::default(), |_| {})?.contains("未能读取"));
    assert_eq!(query(&db, &Query::default())?.ids, ids);
    Ok(())
}
fn dsd_signal(rate: u32, frames: usize) -> Vec<u8> {
    let mut out = vec![];
    let mut err = 0.;
    for i in 0..frames * 4704 * rate as usize / 2822400 {
        let mut x = 0u8;
        for j in 0..8 {
            let t = (i * 8 + j) as f64 / rate as f64;
            err += 0.4 * (t * std::f64::consts::TAU * 1200.).sin();
            x = (x << 1) | u8::from(err >= 0.);
            err -= if err >= 0. { 1. } else { -1. };
        }
        out.extend([x, !x]);
    }
    out
}
fn dsf(rate: u32, data: &[u8]) -> Vec<u8> {
    let mut v = vec![0; 92];
    v[..4].copy_from_slice(b"DSD ");
    v[28..32].copy_from_slice(b"fmt ");
    v[80..84].copy_from_slice(b"data");
    for (i, n) in [
        (4, 28u32),
        (32, 52),
        (40, 1),
        (48, 2),
        (52, 2),
        (56, rate),
        (60, 1),
        (72, 4096),
    ] {
        v[i..i + 4].copy_from_slice(&n.to_le_bytes())
    }
    v[64..72].copy_from_slice(&(data.len() as u64 * 4).to_le_bytes());
    for block in data.chunks(8192) {
        for c in 0..2 {
            let offset = v.len();
            v.resize(offset + 4096, 0);
            for (i, pair) in block.as_chunks::<2>().0.iter().enumerate() {
                v[offset + i] = pair[c].reverse_bits()
            }
        }
    }
    let n = v.len() as u64;
    v[84..92].copy_from_slice(&(n - 80).to_le_bytes());
    v[20..28].copy_from_slice(&n.to_le_bytes());
    v.extend(b"ID3\x03\0\0\0\0\0\x0fTIT2\0\0\0\x05\0\0\x03Test");
    let n = v.len() as u64;
    v[12..20].copy_from_slice(&n.to_le_bytes());
    v
}
fn dff(rate: u32, data: &[u8], compressed: bool) -> Vec<u8> {
    fn chunk(id: &[u8], b: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend((b.len() as u64).to_be_bytes());
        v.extend(b);
        if !b.len().is_multiple_of(2) {
            v.push(0)
        }
        v
    }
    let mut p = b"SND ".to_vec();
    p.extend(chunk(b"FS  ", &rate.to_be_bytes()));
    p.extend(chunk(b"CHNL", b"\0\x02SLFTSRGT"));
    p.extend(chunk(
        b"CMPR",
        if compressed { b"DST \0" } else { b"DSD \0" },
    ));
    let mut main = b"DSD ".to_vec();
    main.extend(chunk(b"PROP", &p));
    if compressed {
        let mut frames = ((data.len() / 9408) as u32).to_be_bytes().to_vec();
        frames.extend(75u16.to_be_bytes());
        let mut body = chunk(b"FRTE", &frames);
        for frame in data.chunks(9408) {
            let mut coded = vec![0];
            coded.extend(frame);
            body.extend(chunk(b"DSTF", &coded))
        }
        main.extend(chunk(b"DST ", &body))
    } else {
        main.extend(chunk(b"DSD ", data))
    }
    chunk(b"FRM8", &main)
}
#[test]
fn dsd_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let a = dir.path().join("sample.dsf");
    let b = dir.path().join("sample.dff");
    for factor in [1, 2, 4, 8] {
        let rate = 2822400 * factor;
        let data = dsd_signal(rate, 8);
        fs::write(&a, dsf(rate, &data))?;
        fs::write(&b, dff(rate, &data, false))?;
        let t = inspect(&a, 0)?;
        assert_eq!(t.title, "Test");
        assert_eq!(t.rate, rate);
        assert_eq!(t.bits, 1);
        let full = decode(&a, 0, -1, 0.)?;
        assert_eq!(full.len(), 8 * 1176 * 2);
        assert!(full == decode(&b, 0, -1, 0.)?);
        let mut msb = dsf(rate, &data);
        msb[60] = 8;
        let end = u64::from_le_bytes(msb[20..28].try_into()?) as usize;
        for x in &mut msb[92..end] {
            *x = x.reverse_bits();
        }
        fs::write(&a, msb)?;
        assert!(full == decode(&a, 0, -1, 0.)?);
        assert!(decode(&a, 1, 6, 1. / 75.)? == full[4704..14112]);
        let mut mse = 0.;
        for i in 40..9000 {
            let expected = 0.4 * (i as f64 * std::f64::consts::TAU * 1200. / 88200.).sin();
            mse += (full[i * 2] as f64 - expected).powi(2);
            assert!((full[i * 2] + full[i * 2 + 1]).abs() < 1e-5);
        }
        assert!((mse / 8960.).sqrt() < 0.012);
        if factor == 1 {
            let mut compressed = dff(rate, &data, true);
            let id3 = &dsf(rate, &data)[end..];
            compressed.extend(b"ID3 ");
            compressed.extend((id3.len() as u64).to_be_bytes());
            compressed.extend(id3);
            compressed.push(0);
            let size = (compressed.len() - 12) as u64;
            compressed[4..12].copy_from_slice(&size.to_be_bytes());
            fs::write(&b, compressed)?;
            assert_eq!(inspect(&b, 0)?.title, "Test");
            assert!(full == decode(&b, 0, -1, 0.)?);
        }
    }
    fs::write(&a, b"DSD ")?;
    assert!(Decoder::open(&a).is_err());
    fs::write(&b, b"FRM8")?;
    assert!(Decoder::open(&b).is_err());
    Ok(())
}
