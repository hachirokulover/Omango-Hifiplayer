use crate::{
    audio::{Cmd, Device, Engine, Song, State},
    library::{self, Query, Track, View},
    order::Order,
};
use eframe::egui::*;
use rusqlite::Connection;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::*,
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

enum Event {
    View(u64, anyhow::Result<View>),
    Status(String),
    Done(anyhow::Result<String>),
    Cover(u64, String, Option<ColorImage>),
}
fn load_cover(path: &str) -> Option<ColorImage> {
    let data = library::artwork(path.as_ref())?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let bmp = reader.decode().ok()?.thumbnail(360, 360).into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [bmp.width() as usize, bmp.height() as usize],
        bmp.as_raw(),
    ))
}
pub struct Player {
    pub db: Connection,
    path: PathBuf,
    engine: Engine,
    pub state: State,
    pub devices: Vec<Device>,
    pub device: usize,
    pub gain: f32,
    pub query: Query,
    pub order: Order,
    pub groups: Vec<(String, usize)>,
    pub albums: usize,
    pub mode: usize,
    pub code: i32,
    pub current: Option<Track>,
    pub selected: Option<Track>,
    pub status: String,
    pub scanning: bool,
    pub search_focus: bool,
    pub scroll: Option<usize>,
    pub generation: u64,
    pub loading: bool,
    pub search_at: Option<Instant>,
    pub keys: [bool; 4],
    pub hwnd: isize,
    pub spectrum: crate::spectrum::Spectrum,
    pub heat: Option<(u64, TextureHandle)>,
    serial: u64,
    active: bool,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    queries: Sender<(u64, Query)>,
    art: SyncSender<(u64, String)>,
    covers: HashMap<String, (Option<TextureHandle>, u64)>,
    requested: HashSet<String>,
    epoch: u64,
    clock: u64,
    rows: HashMap<i64, Track>,
    cancel: Arc<AtomicBool>,
    rescan: bool,
    worker: Option<thread::JoinHandle<()>>,
    resume: bool,
    #[cfg(feature = "preview")]
    pub frames: u32,
}
impl Drop for Player {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
impl Player {
    pub fn new(path: PathBuf, db: Connection, hwnd: isize) -> Self {
        let (tx, rx) = channel();
        let (queries, inbox) = channel::<(u64, Query)>();
        let (art, images) = sync_channel::<(u64, String)>(48);
        let send = tx.clone();
        let dbpath = path.clone();
        thread::spawn(move || {
            let mut db = None;
            while let Ok(mut req) = inbox.recv() {
                for new in inbox.try_iter() {
                    req = new
                }
                let result = (|| {
                    if db.is_none() {
                        db = Some(library::open(&dbpath)?)
                    }
                    library::query(db.as_ref().unwrap(), &req.1)
                })();
                if send.send(Event::View(req.0, result)).is_err() {
                    break;
                }
            }
        });
        let send = tx.clone();
        thread::spawn(move || {
            while let Ok((epoch, key)) = images.recv() {
                let img = load_cover(&key);
                if send.send(Event::Cover(epoch, key, img)).is_err() {
                    break;
                }
            }
        });
        let mode = library::setting(&db, "playback_mode")
            .parse()
            .ok()
            .filter(|n: &usize| *n < 4)
            .unwrap_or(0);
        let code = library::setting(&db, "tag_codepage")
            .parse()
            .unwrap_or_default();
        let devices = crate::audio::devices();
        let key = library::setting(&db, "device");
        let device = devices
            .iter()
            .position(|d| d.key == key)
            .unwrap_or_default();
        let engine = Engine::new(devices[device].key.clone(), hwnd);
        let fft_size = library::setting(&db, "fft_size").parse().unwrap_or(4096);
        let mut p = Self {
            spectrum: crate::spectrum::Spectrum::new(fft_size),
            heat: None,
            db,
            path,
            engine,
            state: State::default(),
            devices,
            device,
            gain: 1.,
            query: Default::default(),
            order: Default::default(),
            groups: vec![],
            albums: 0,
            mode,
            code,
            current: None,
            selected: None,
            status: String::new(),
            scanning: false,
            search_focus: false,
            scroll: None,
            generation: 0,
            loading: true,
            search_at: None,
            keys: [false; 4],
            hwnd,
            serial: 0,
            active: false,
            tx,
            rx,
            queries,
            art,
            covers: HashMap::new(),
            requested: HashSet::new(),
            epoch: 0,
            clock: 0,
            rows: HashMap::new(),
            cancel: Arc::default(),
            rescan: false,
            worker: None,
            resume: false,
            #[cfg(feature = "preview")]
            frames: 0,
        };
        p.refresh();
        if p.db
            .query_row("SELECT EXISTS(SELECT 1 FROM roots)", [], |r| r.get(0))
            .unwrap_or(false)
        {
            p.scan()
        }
        p
    }
    pub fn refresh(&mut self) {
        self.generation += 1;
        self.loading = true;
        self.search_at = None;
        let _ = self.queries.send((self.generation, self.query.clone()));
    }
    pub fn cover(&mut self, p: &str) -> Option<TextureId> {
        self.clock += 1;
        if let Some((img, t)) = self.covers.get_mut(p) {
            *t = self.clock;
            return img.as_ref().map(TextureHandle::id);
        }
        if !self.requested.contains(p) && self.art.try_send((self.epoch, p.into())).is_ok() {
            self.requested.insert(p.into());
        }
        None
    }
    pub fn row(&mut self, id: i64) -> Option<Track> {
        if let Some(t) = self.rows.get(&id) {
            return Some(t.clone());
        }
        if self.rows.len() > 1024 {
            self.rows.clear()
        }
        let t = library::get(&self.db, id).ok()?;
        self.rows.insert(id, t.clone());
        Some(t)
    }
    pub fn set(&mut self, key: &str, value: String) {
        if let Err(e) = library::save(&self.db, key, &value) {
            self.status = e.to_string()
        }
    }
    pub fn change_device(&mut self) {
        let key = self.devices[self.device].key.clone();
        self.engine.send(Cmd::Device(key.clone()));
        self.set("device", key);
    }
    pub fn switch(&mut self, m: usize) {
        self.mode = m;
        self.order.clear_shuffle();
        self.set("playback_mode", m.to_string())
    }
    pub fn import(&mut self, paths: Vec<PathBuf>) {
        let mut added = false;
        for p in paths {
            if p.is_file() && library::audio(&p) && crate::ext(&p) != "iso" {
                match library::inspect(&p, self.code) {
                    Ok(t) => self.play(t),
                    Err(e) => self.status = e.to_string(),
                }
                continue;
            }
            match library::add(&self.db, &p) {
                Ok(()) => added = true,
                Err(e) => self.status = e.to_string(),
            }
        }
        if added {
            self.scan()
        }
    }
    pub fn toggle_scan(&mut self) {
        if self.scanning {
            self.rescan = false;
            self.cancel.store(true, Ordering::Relaxed)
        } else {
            self.scan()
        }
    }
    pub fn scan(&mut self) {
        if self.scanning {
            self.rescan = true;
            self.cancel.store(true, Ordering::Relaxed);
            return;
        }
        self.scanning = true;
        self.status = "正在扫描…".into();
        self.cancel = Arc::default();
        let cancel = self.cancel.clone();
        let path = self.path.clone();
        let tx = self.tx.clone();
        self.worker = Some(thread::spawn(move || {
            let res = library::scan(&path, cancel, |s| {
                let _ = tx.send(Event::Status(s));
            });
            let _ = tx.send(Event::Done(res));
        }));
    }
    pub fn tick(&mut self, ctx: &Context) {
        if self
            .search_at
            .is_some_and(|t| t.elapsed() > Duration::from_millis(180))
        {
            self.refresh()
        }
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::View(n, v) if n == self.generation => {
                    self.loading = false;
                    match v {
                        Ok(v) => {
                            self.order.reset(v.ids);
                            self.rows.clear();
                            self.groups = v.groups;
                            self.albums = v.albums;
                            self.selected = None;
                            self.scroll = Some(0);
                            if self.resume {
                                self.resume = false;
                                self.step(true, true)
                            }
                        }
                        Err(e) => {
                            self.status = e.to_string();
                            self.resume = false
                        }
                    }
                }
                Event::Status(s) => self.status = s,
                Event::Done(r) => {
                    self.status = r.unwrap_or_else(|e| e.to_string());
                    self.scanning = false;
                    self.epoch += 1;
                    self.requested.clear();
                    self.covers.clear();
                    self.refresh();
                    if self.rescan {
                        self.rescan = false;
                        self.scan()
                    }
                }
                Event::Cover(epoch, key, img) if self.epoch == epoch => {
                    self.requested.remove(&key);
                    if self.covers.len() >= 64 {
                        if let Some(old) = self
                            .covers
                            .iter()
                            .min_by_key(|(_, (_, t))| *t)
                            .map(|(k, _)| k.clone())
                        {
                            self.covers.remove(&old);
                        }
                    }
                    self.covers.insert(
                        key,
                        (
                            img.map(|i| ctx.load_texture("cover", i, TextureOptions::LINEAR)),
                            self.clock,
                        ),
                    );
                }
                _ => {}
            }
        }
        self.state = self.engine.state.lock().unwrap().clone();
        self.spectrum.tick(&self.state);
        if self.active && self.state.serial == self.serial && self.state.ended {
            self.active = false;
            self.step(true, true)
        }
    }
    pub fn favorite(&mut self, t: &Track) {
        if t.id == 0 {
            return;
        }
        if let Err(e) = self.db.execute(
            "UPDATE tracks SET favorite=? WHERE id=?",
            rusqlite::params![!t.fav, t.id],
        ) {
            self.status = e.to_string();
            return;
        }
        for s in [&mut self.current, &mut self.selected]
            .into_iter()
            .flatten()
        {
            if s.id == t.id {
                s.fav = !t.fav
            }
        }
        self.rows.remove(&t.id);
        if self.query.filter == 1 {
            self.refresh()
        }
    }
    pub fn play(&mut self, t: Track) {
        self.serial += 1;
        self.active = true;
        self.resume = false;
        self.engine.send(Cmd::Play(
            Song {
                path: PathBuf::from(&t.path),
                start: t.start,
                end: t.end,
            },
            self.serial,
        ));
        self.selected = Some(t.clone());
        self.current = Some(t)
    }
    pub fn toggle(&mut self) {
        if self.active && self.state.playing {
            self.engine.send(Cmd::Pause)
        } else if let Some(t) = self.current.clone().or(self.selected.clone()) {
            self.play(t)
        } else {
            self.step(true, false)
        }
    }
    pub fn stop(&mut self) {
        self.active = false;
        self.resume = false;
        self.engine.send(Cmd::Stop)
    }
    pub fn seek(&self, t: f64) {
        self.engine.send(Cmd::Seek(t))
    }
    pub fn volume(&self) {
        self.engine.send(Cmd::Gain(self.gain))
    }
    pub fn step(&mut self, next: bool, auto: bool) {
        if auto && self.mode == 2 {
            if let Some(t) = self.current.clone() {
                self.play(t)
            }
            return;
        }
        if self.loading || self.search_at.is_some() {
            self.resume = auto;
            return;
        }
        let id = self.current.as_ref().map_or(0, |t| t.id);
        let pick = if let Some(t) = self
            .current
            .as_ref()
            .filter(|t| t.number != 0 && matches!(self.mode, 0 | 2))
        {
            match library::neighbor(&self.db, t, next) {
                Ok(None) if !next => Some(id),
                Ok(x) => x,
                Err(e) => {
                    self.status = e.to_string();
                    return;
                }
            }
        } else {
            self.order.step(id, self.mode, next, auto)
        };
        if let Some(id) = pick {
            if let Some(t) = self.row(id) {
                self.scroll = self.order.ids.iter().position(|&x| x == id);
                self.play(t)
            }
        }
    }
}
