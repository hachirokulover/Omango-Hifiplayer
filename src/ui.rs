use crate::{order::MODES, player::Player, NAME};
use eframe::egui::*;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use windows::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::GetForegroundWindow};

const INK: Color32 = Color32::from_rgb(10, 22, 51);
const BLUE: Color32 = Color32::from_rgb(30, 61, 110);
const STEEL: Color32 = Color32::from_rgb(130, 148, 168);
const PEACH: Color32 = Color32::from_rgb(235, 174, 126);
const ORANGE: Color32 = Color32::from_rgb(230, 108, 39);
const PAPER: Color32 = Color32::from_rgb(249, 247, 240);
const MUTED: Color32 = Color32::from_rgb(177, 197, 220);
const PANEL: Color32 = Color32::from_rgb(16, 33, 67);
const LINE: Color32 = Color32::from_rgb(36, 57, 91);
const HOVER: Color32 = Color32::from_rgb(24, 47, 85);
const NAV: [&str; 6] = [
    "全部音乐",
    "我的收藏",
    "高解析音乐",
    "按专辑",
    "按演唱者",
    "按文件夹",
];
const GLYPHS: [&str; 6] = [
    "\u{e8d6}", "\u{eb51}", "\u{e9d9}", "\u{e93c}", "\u{e77b}", "\u{e8b7}",
];
const ENC: [(i32, &str); 4] = [
    (0, "自动"),
    (932, "Shift-JIS"),
    (54936, "GB18030"),
    (65001, "UTF-8"),
];
fn gradient(t: f32) -> Color32 {
    let stops = [INK, BLUE, STEEL, PEACH, ORANGE];
    let x = t.clamp(0., 1.) * 4.;
    let n = (x as usize).min(3);
    let a = stops[n].to_array();
    let b = stops[n + 1].to_array();
    let mix = |i: usize| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * (x - n as f32)) as u8;
    Color32::from_rgb(mix(0), mix(1), mix(2))
}
pub fn icon() -> IconData {
    let mut rgba = vec![];
    for y in 0..128 {
        for x in 0..128 {
            let r = ((x as f32 - 64.).powi(2) + (y as f32 - 64.).powi(2)).sqrt();
            let c = if r > 63. {
                Color32::TRANSPARENT
            } else if r < 9. {
                PAPER
            } else if r < 23. || ((r - 30.).abs() < 1.5) || ((r - 44.).abs() < 1.5) {
                INK
            } else {
                gradient(y as f32 / 127.)
            };
            rgba.extend(c.to_array())
        }
    }
    IconData {
        rgba,
        width: 128,
        height: 128,
    }
}
pub fn style(ctx: &Context) {
    let mut f = FontDefinitions::default();
    let dir = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()))
        .join("Fonts");
    for name in [
        "msyh.ttc",
        "YuGothM.ttc",
        "malgun.ttf",
        "simsun.ttc",
        "segmdl2.ttf",
        "seguisym.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(dir.join(name)) {
            f.font_data
                .insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                f.families.get_mut(&fam).unwrap().push(name.into())
            }
        }
    }
    ctx.set_fonts(f);
    let mut v = Visuals::dark();
    v.override_text_color = Some(PAPER);
    v.panel_fill = INK;
    v.window_fill = PANEL;
    v.extreme_bg_color = PANEL;
    v.selection.bg_fill = BLUE;
    v.selection.stroke = Stroke::new(1_f32, PEACH);
    v.widgets.inactive.weak_bg_fill = LINE;
    v.widgets.inactive.bg_fill = LINE;
    v.widgets.hovered.weak_bg_fill = BLUE;
    v.widgets.hovered.bg_fill = BLUE;
    v.widgets.active.weak_bg_fill = BLUE;
    v.widgets.open.weak_bg_fill = BLUE;
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.open,
        &mut v.widgets.active,
    ] {
        w.corner_radius = 7.into();
        w.bg_stroke = Stroke::NONE;
    }
    ctx.set_theme(Theme::Dark);
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        for style in [TextStyle::Body, TextStyle::Button] {
            s.text_styles.insert(style, FontId::proportional(15.));
        }
        s.spacing.interact_size.y = 34.;
        s.spacing.button_padding = vec2(12., 5.);
        s.spacing.combo_height = 340.;
    });
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn txt(ui: &Ui, x: f32, y: f32, s: impl ToString, size: f32, c: Color32) {
    ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        s,
        FontId::proportional(size),
        c,
    );
}
fn clip(ui: &Ui, r: Rect, s: &str, size: f32, c: Color32) {
    let mut job = text::LayoutJob::simple_singleline(s.into(), FontId::proportional(size), c);
    job.wrap.max_width = r.width().max(1.);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let g = ui.painter().layout_job(job);
    ui.painter()
        .galley(pos2(r.left(), r.center().y - g.size().y / 2.), g, c);
}
fn center(ui: &Ui, r: Rect, s: &str, size: f32, c: Color32) {
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        s,
        FontId::proportional(size),
        c,
    );
}
fn button(ui: &mut Ui, r: Rect, s: &str, accent: bool) -> bool {
    let res = ui
        .interact(r, ui.id().with(s), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let bg = match (accent, res.hovered()) {
        (true, true) => PAPER,
        (true, false) => PEACH,
        (false, true) => BLUE,
        _ => LINE,
    };
    ui.painter().rect_filled(r, 9, bg);
    center(ui, r, s, 15., if accent { INK } else { PAPER });
    res.clicked()
}
fn combo(ui: &mut Ui, r: Rect, key: &str, s: &str, items: impl FnOnce(&mut Ui)) {
    ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
        ComboBox::from_id_salt(key)
            .width(r.width())
            .truncate()
            .selected_text(s)
            .show_ui(ui, items)
            .response
            .on_hover_text(s);
    });
}
fn stamp(s: f64) -> String {
    let s = s as u64;
    format!("{}:{:02}", s / 60, s % 60)
}
fn cover(ui: &Ui, r: Rect, img: Option<TextureId>, seed: usize) {
    if let Some(id) = img {
        Image::new((id, r.size())).corner_radius(6).paint_at(ui, r);
        return;
    }
    let p = ui.painter();
    let c = r.center();
    let n = r.width();
    p.rect_filled(r, 6, BLUE);
    p.circle_filled(c, n * 0.41, INK);
    for k in 0..4 {
        p.circle_stroke(c, n * (0.25 + k as f32 * 0.04), Stroke::new(0.65_f32, LINE));
    }
    p.circle_filled(c, n * 0.17, [PEACH, ORANGE, STEEL][seed % 3]);
    p.circle_filled(c, n * 0.045, INK);
}
fn bar(ui: &mut Ui, r: Rect, id: &str, f: f32) -> Option<f32> {
    let a = ui
        .interact(r, ui.id().with(id), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let track = rect(r.left(), r.center().y - 2., r.width(), 4.);
    let p = ui.painter();
    p.rect_filled(track, 3, Color32::from_rgb(53, 78, 117));
    let end = if a.dragged() {
        a.interact_pointer_pos()
            .map_or(track.left(), |v| v.x.clamp(track.left(), track.right()))
    } else {
        track.left() + track.width() * f.clamp(0., 1.)
    };
    p.rect_filled(
        Rect::from_min_max(track.min, pos2(end, track.bottom())),
        3,
        ORANGE,
    );
    p.circle_filled(
        pos2(end, track.center().y),
        if a.hovered() { 7. } else { 5. },
        PEACH,
    );
    if a.clicked() || (id == "volume" && a.dragged()) || a.drag_stopped() {
        return a
            .interact_pointer_pos()
            .map(|pt| ((pt.x - r.left()) / r.width()).clamp(0., 1.));
    }
    None
}
impl Player {
    fn sidebar(&mut self, ui: &mut Ui, h: f32) {
        let p = ui.painter().clone();
        p.rect_filled(rect(0., 0., 228., h), 0, PANEL);
        for i in 0..5 {
            let height = [14., 24., 34., 22., 13.][i];
            p.rect_filled(
                rect(24. + i as f32 * 6., 43. - height / 2., 3.5, height),
                2,
                if i == 2 { ORANGE } else { PEACH },
            );
        }
        txt(ui, 59., 42., NAME, 18., PAPER);
        txt(ui, 24., 81., "By KAMIJIN STUDIO", 13., MUTED);
        txt(
            ui,
            24.,
            if h < 572. { 113. } else { 132. },
            "音乐库",
            14.,
            MUTED,
        );
        for (i, s) in NAV.iter().enumerate() {
            let r = rect(
                14.,
                if h < 572. {
                    132. + i as f32 * 44.
                } else {
                    155. + i as f32 * 47.
                },
                200.,
                41.,
            );
            let res = ui
                .interact(r, Id::new(("nav", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let active = i == self.query.filter;
            if active || res.hovered() {
                p.rect_filled(r, 9, if active { BLUE } else { HOVER });
            }
            if active {
                p.rect_filled(rect(r.left(), r.center().y - 9., 3., 18.), 2, ORANGE);
            }
            let color = if active { PEACH } else { PAPER };
            center(ui, rect(23., r.top(), 32., 41.), GLYPHS[i], 18., color);
            txt(ui, 66., r.center().y, s, 16., color);
            if res.clicked() {
                self.query.filter = i;
                self.query.group = None;
                self.groups.clear();
                self.refresh()
            }
        }
        if h > 610. {
            let y = h - 167.;
            for i in 0..44 {
                let s = i as f32 / 44.;
                let n = 3.
                    + (s * 13.).sin().abs() * 9.
                    + (s * std::f32::consts::PI).sin().max(0.) * self.state.peak.min(1.) * 52.;
                p.rect_filled(
                    rect(22. + i as f32 * 4.2, y - n, 2., n),
                    1,
                    gradient(0.32 + s * 0.68),
                );
            }
        }
        let y = h - 130.;
        p.hline(21.0..=206., y, Stroke::new(1_f32, LINE));
        txt(ui, 22., y + 26., "音频输出", 14., MUTED);
        let mut index = self.device;
        let name = self.devices[index].name.replace(" · 系统默认", " · 默认");
        combo(ui, rect(19., y + 46., 190., 36.), "outputs", &name, |ui| {
            for (i, d) in self.devices.iter().enumerate() {
                ui.selectable_value(&mut index, i, &d.name);
            }
        });
        if index != self.device {
            self.device = index;
            self.change_device()
        }
        txt(
            ui,
            22.,
            y + 103.,
            if self.devices[self.device].key.starts_with('0') {
                "系统混音 · 共享输出"
            } else {
                "按源采样率协商"
            },
            13.,
            PEACH,
        );
    }
    fn footer(&mut self, ui: &mut Ui, w: f32, h: f32) {
        let y = h - 140.;
        let p = ui.painter().clone();
        p.rect_filled(rect(0., y, w, 140.), 0, PANEL);
        p.hline(0.0..=w, y, Stroke::new(1_f32, LINE));
        let t = self.current.clone().or(self.selected.clone());
        let img = t.as_ref().and_then(|t| self.cover(&t.path));
        cover(ui, rect(24., y + 26., 88., 88.), img, 0);
        let cx = w * 0.56;
        let bx = cx - 185.;
        if let Some(t) = &t {
            clip(
                ui,
                rect(130., y + 22., bx - 175., 28.),
                &t.display(),
                18.,
                PAPER,
            );
            clip(
                ui,
                rect(130., y + 54., bx - 168., 24.),
                if t.artist.is_empty() {
                    "未知演唱者"
                } else {
                    &t.artist
                },
                14.,
                MUTED,
            );
            clip(
                ui,
                rect(130., y + 82., bx - 139., 24.),
                &format!(
                    "{}{} · {} kHz",
                    if t.number > 0 { "CUE · " } else { "" },
                    t.quality(),
                    t.rate as f64 / 1000.
                ),
                13.,
                PEACH,
            );
            if t.id != 0 {
                let r = rect(bx - 42., y + 37., 38., 38.);
                center(
                    ui,
                    r,
                    if t.fav { "\u{eb52}" } else { "\u{eb51}" },
                    22.,
                    if t.fav { ORANGE } else { PAPER },
                );
                if ui
                    .interact(r, Id::new("fav"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("收藏 / 取消收藏")
                    .clicked()
                {
                    self.favorite(t)
                }
            }
        } else {
            txt(ui, 130., y + 52., "选择一首音乐", 18., PAPER);
            txt(ui, 130., y + 82., "双击曲目开始播放", 14., MUTED)
        }
        let cy = y + 50.;
        for (i, dx) in [-84., 0., 84., 140.].iter().enumerate() {
            let c = pos2(cx + dx, cy);
            let r = Rect::from_center_size(c, Vec2::splat(if i == 1 { 68. } else { 46. }));
            let res = ui
                .interact(r, Id::new(("transport", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(["上一首", "播放 / 暂停", "下一首", "停止"][i]);
            let color = if res.hovered() { PEACH } else { PAPER };
            if i == 1 {
                p.circle_filled(c, 33., if res.hovered() { PEACH } else { ORANGE });
                if self.state.playing && !self.state.paused {
                    for x in [-9., 3.] {
                        p.rect_filled(rect(c.x + x, c.y - 11., 6., 22.), 1, INK);
                    }
                } else {
                    p.add(Shape::convex_polygon(
                        vec![c + vec2(-7., -13.), c + vec2(14., 0.), c + vec2(-7., 13.)],
                        INK,
                        Stroke::NONE,
                    ));
                }
            } else if i == 3 {
                p.rect_filled(Rect::from_center_size(c, Vec2::splat(15.)), 2, color);
            } else {
                let k = if i == 0 { -1. } else { 1. };
                p.add(Shape::convex_polygon(
                    vec![
                        c + vec2(-10. * k, -10.),
                        c + vec2(6. * k, 0.),
                        c + vec2(-10. * k, 10.),
                    ],
                    color,
                    Stroke::NONE,
                ));
                p.rect_filled(
                    Rect::from_center_size(c + vec2(k * 9., 0.), vec2(3., 20.)),
                    1,
                    color,
                );
            }
            if res.clicked() {
                match i {
                    0 => self.step(false, false),
                    1 => self.toggle(),
                    2 => self.step(true, false),
                    _ => self.stop(),
                }
            }
        }
        let d = if !self.state.playing && !self.state.ended {
            t.as_ref().map_or(0., |t| t.duration)
        } else {
            self.state.duration
        };
        let pos = self.state.position;
        center(
            ui,
            rect(bx - 15., y + 92., 55., 28.),
            &stamp(pos),
            13.,
            MUTED,
        );
        center(
            ui,
            rect(cx + 144., y + 92., 55., 28.),
            &stamp(d),
            13.,
            MUTED,
        );
        if let Some(f) = bar(
            ui,
            rect(bx + 48., y + 92., 274., 28.),
            "progress",
            (pos / d.max(0.001)) as f32,
        ) {
            if self.state.playing {
                self.seek(f as f64 * d)
            }
        }
        let x = w - 200.;
        txt(ui, x, y + 39., "\u{e767}", 18., PAPER);
        txt(
            ui,
            x + 136.,
            y + 39.,
            format!("{:.0}%", self.gain * 100.),
            14.,
            MUTED,
        );
        if let Some(g) = bar(ui, rect(x + 32., y + 25., 94., 28.), "volume", self.gain) {
            self.gain = g;
            self.volume()
        }
        let mut mode = self.mode;
        combo(
            ui,
            rect(x, y + 74., 173., 36.),
            "mode",
            &format!("模式   {}", MODES[mode]),
            |ui| {
                for (i, s) in MODES.iter().enumerate() {
                    ui.selectable_value(&mut mode, i, *s);
                }
            },
        );
        if mode != self.mode {
            self.switch(mode)
        }
    }
    fn header(&mut self, ui: &mut Ui, w: f32) {
        let p = ui.painter().clone();
        let x = 255.;
        txt(ui, x, 42., NAV[self.query.filter], 30., PAPER);
        txt(
            ui,
            x,
            80.,
            format!(
                "{} 首曲目    /    曲库共 {} 张专辑",
                self.order.ids.len(),
                self.albums
            ),
            14.,
            MUTED,
        );
        // Thin five-stop spectrum echoes the evening palette without reducing legibility.
        for i in 0..100 {
            let a = i as f32 / 100.;
            p.rect_filled(
                rect(x + (w - x - 28.) * a, 105., (w - x - 28.) / 100. + 0.5, 2.),
                0,
                gradient(a),
            );
        }
        if button(ui, rect(w - 418., 33., 103., 40.), "导入 CUE", false) {
            self.pick(true)
        }
        if button(ui, rect(w - 303., 33., 150., 40.), "＋  添加文件夹", true) {
            self.pick(false)
        }
        if button(
            ui,
            rect(w - 141., 33., 113., 40.),
            if self.scanning {
                "取消扫描"
            } else {
                "刷新曲库"
            },
            false,
        ) {
            self.toggle_scan()
        }
        let grouped = self.query.filter >= 3;
        let right = w - if grouped { 424. } else { 224. };
        let r = rect(x, 127., right - x, 40.);
        p.rect_filled(r, 9, PANEL);
        txt(ui, x + 14., 147., "\u{e721}", 17., MUTED);
        let edit = ui.put(
            rect(x + 45., 128., r.width() - 55., 38.),
            TextEdit::singleline(&mut self.query.text)
                .desired_width(r.width() - 55.)
                .vertical_align(Align::Center)
                .frame(false)
                .hint_text(RichText::new("搜索曲目、演唱者、专辑…").color(MUTED)),
        );
        if edit.changed() {
            self.search_at = Some(Instant::now())
        }
        if self.search_focus {
            edit.request_focus();
            self.search_focus = false
        }
        if grouped {
            let mut group = self.query.group.clone();
            combo(
                ui,
                rect(right + 12., 130., 189., 38.),
                "groups",
                self.query.group.as_deref().unwrap_or("全部分组"),
                |ui| {
                    ui.selectable_value(&mut group, None, "全部分组");
                    ScrollArea::vertical().max_height(270.).show_rows(
                        ui,
                        34.,
                        self.groups.len(),
                        |ui, rows| {
                            for i in rows {
                                let (k, n) = &self.groups[i];
                                ui.selectable_value(
                                    &mut group,
                                    Some(k.clone()),
                                    format!("{}  ({n})", if k.is_empty() { "未知" } else { k }),
                                );
                            }
                        },
                    );
                },
            );
            if group != self.query.group {
                self.query.group = group;
                self.refresh()
            }
        }
        let mut code = self.code;
        let title = ENC.iter().find(|x| x.0 == code).unwrap_or(&ENC[0]).1;
        combo(
            ui,
            rect(w - 211., 130., 183., 38.),
            "encoding",
            &format!("标签编码   {title}"),
            |ui| {
                for (c, s) in ENC {
                    ui.selectable_value(&mut code, c, s);
                }
            },
        );
        if code != self.code {
            self.code = code;
            self.set("tag_codepage", code.to_string());
            self.scan()
        }
    }
    fn list(&mut self, ui: &mut Ui, w: f32, h: f32) {
        let left = 252.;
        let width = w - left - 28.;
        let bottom = h - 184.;
        let cols = [
            left + 12.,
            left + width * 0.33,
            left + width * 0.53,
            left + width * 0.74,
            left + width * 0.90,
            w - 30.,
        ];
        for (i, name) in ["曲目", "演唱者", "专辑", "音质", "时长"]
            .iter()
            .enumerate()
        {
            let r = rect(cols[i], 178., cols[i + 1] - cols[i], 36.);
            let label = format!(
                "{}  {}",
                name,
                if self.query.sort != i {
                    ""
                } else if self.query.desc {
                    "↓"
                } else {
                    "↑"
                }
            );
            txt(
                ui,
                r.left(),
                r.center().y,
                label,
                14.,
                if self.query.sort == i { PEACH } else { MUTED },
            );
            if ui
                .interact(r, Id::new(("sort", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                self.query.desc = self.query.sort == i && !self.query.desc;
                self.query.sort = i;
                self.refresh()
            }
        }
        ui.painter()
            .hline(left..=w - 28., 215., Stroke::new(1_f32, LINE));
        let area = rect(left, 218., width, bottom - 218.);
        if self.order.ids.is_empty() {
            let x = area.center().x;
            let y = area.center().y - 16.;
            for i in 0..63 {
                let s = i as f32 / 62.;
                let height = 6. + (s * 19.).sin().abs() * ((1. - (s - 0.5).abs() * 2.) * 46. + 4.);
                ui.painter().rect_filled(
                    rect(x - 156. + i as f32 * 5., y - 30. - height / 2., 3., height),
                    2,
                    gradient(s),
                );
            }
            center(
                ui,
                rect(left, y + 10., width, 32.),
                if self.loading {
                    "正在读取曲库…"
                } else if self.query.filter == 0 && self.query.text.is_empty() {
                    "添加文件夹或拖入音乐，开始聆听"
                } else {
                    "当前没有匹配的曲目"
                },
                18.,
                PAPER,
            );
        } else {
            ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                let mut scroll = ScrollArea::vertical()
                    .id_salt("tracks")
                    .auto_shrink([false, false]);
                if let Some(i) = self.scroll.take() {
                    scroll =
                        scroll.vertical_scroll_offset((i as f32 * 61. - area.height() / 2.).max(0.))
                }
                scroll.show_rows(ui, 61., self.order.ids.len(), |ui, rows| {
                    for i in rows {
                        let id = self.order.ids[i];
                        let (r, res) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 61.), Sense::click());
                        let Some(t) = self.row(id) else { continue };
                        let sel = self.selected.as_ref().is_some_and(|s| s.id == id);
                        let playing = self.current.as_ref().is_some_and(|s| s.id == id);
                        if sel || res.hovered() {
                            ui.painter().rect_filled(
                                r.shrink2(vec2(0., 1.)),
                                8,
                                if sel { BLUE } else { HOVER },
                            );
                        } else {
                            ui.painter().hline(
                                r.x_range(),
                                r.bottom(),
                                Stroke::new(0.65_f32, LINE),
                            );
                        }
                        let cy = r.center().y;
                        if playing {
                            ui.painter()
                                .rect_filled(rect(r.left(), cy - 14., 3., 28.), 2, ORANGE);
                        }
                        let img = self.cover(&t.path);
                        cover(ui, rect(cols[0], cy - 21., 42., 42.), img, id as usize);
                        for (j, s) in [
                            t.display(),
                            if t.artist.is_empty() {
                                "未知演唱者".into()
                            } else {
                                t.artist.clone()
                            },
                            t.album.clone(),
                            t.quality(),
                            stamp(t.duration),
                        ]
                        .iter()
                        .enumerate()
                        {
                            let start = cols[j] + if j == 0 { 55. } else { 0. };
                            let color = if j == 3 || j == 0 && playing {
                                PEACH
                            } else if j == 0 || sel {
                                PAPER
                            } else {
                                MUTED
                            };
                            clip(
                                ui,
                                rect(start, cy - 14., cols[j + 1] - start - 13., 28.),
                                s,
                                if j == 0 { 16. } else { 14. },
                                color,
                            );
                        }
                        if res.double_clicked() {
                            self.play(t.clone())
                        } else if res.clicked() {
                            self.selected = Some(t.clone())
                        }
                        res.on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(format!("{}\n{}", t.display(), t.path))
                            .context_menu(|ui| {
                                if ui
                                    .button(if t.fav {
                                        "取消收藏"
                                    } else {
                                        "加入收藏"
                                    })
                                    .clicked()
                                {
                                    self.favorite(&t);
                                    ui.close_menu()
                                }
                            });
                    }
                });
            });
        }
        let status = if !self.state.error.is_empty() {
            &self.state.error
        } else if self.scanning || !self.state.playing {
            &self.status
        } else {
            &self.state.info
        };
        let r = rect(left + 3., bottom + 4., width - 6., 34.);
        clip(
            ui,
            r,
            status,
            13.,
            if self.state.error.is_empty() {
                MUTED
            } else {
                PEACH
            },
        );
        if !status.is_empty() {
            ui.interact(r, Id::new("status"), Sense::hover())
                .on_hover_text(status);
        }
    }
    fn pick(&mut self, cue: bool) {
        if cue {
            if let Some(paths) = rfd::FileDialog::new()
                .add_filter("CUE", &["cue"])
                .pick_files()
            {
                self.import(paths)
            }
        } else if let Some(p) = rfd::FileDialog::new().pick_folder() {
            self.import(vec![p])
        }
    }
    fn keys(&mut self, ctx: &Context) {
        let editing = ctx.wants_keyboard_input();
        let ctrl = ctx.input(|i| i.modifiers.ctrl);
        let pressed = |k| ctx.input(|i| i.key_pressed(k));
        if ctrl {
            if pressed(Key::M) {
                self.switch((self.mode + 1) % 4)
            }
            if pressed(Key::O) {
                self.pick(ctx.input(|i| i.modifiers.shift))
            }
            if pressed(Key::F) {
                self.search_focus = true
            }
            if pressed(Key::R) {
                self.toggle_scan()
            }
            if pressed(Key::ArrowRight) {
                self.step(true, false)
            }
            if pressed(Key::ArrowLeft) {
                self.step(false, false)
            }
        } else if !editing {
            if pressed(Key::Space) {
                self.toggle()
            }
            if pressed(Key::Escape) {
                self.stop()
            }
            if pressed(Key::Enter) {
                if let Some(t) = self.selected.clone() {
                    self.play(t)
                }
            }
        }
        if unsafe { GetForegroundWindow().0 as isize } == self.hwnd {
            for (i, key) in [
                VK_MEDIA_PLAY_PAUSE,
                VK_MEDIA_NEXT_TRACK,
                VK_MEDIA_PREV_TRACK,
                VK_MEDIA_STOP,
            ]
            .iter()
            .enumerate()
            {
                let down = unsafe { GetAsyncKeyState(key.0 as i32) } < 0;
                if down && !self.keys[i] {
                    match i {
                        0 => self.toggle(),
                        1 => self.step(true, false),
                        2 => self.step(false, false),
                        _ => self.stop(),
                    }
                }
                self.keys[i] = down;
            }
        }
        let files = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect::<Vec<_>>()
        });
        if !files.is_empty() {
            self.import(files)
        }
    }
}
impl eframe::App for Player {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.tick(ctx);
        self.keys(ctx);
        CentralPanel::default()
            .frame(Frame::NONE.fill(INK))
            .show(ctx, |ui| {
                let w = ui.max_rect().width();
                let h = ui.max_rect().height();
                self.sidebar(ui, h - 140.);
                self.header(ui, w);
                self.list(ui, w, h);
                self.footer(ui, w, h);
            });
        ctx.request_repaint_after(Duration::from_millis(if self.state.playing {
            33
        } else {
            65
        }));
        #[cfg(feature = "preview")]
        if let Some(file) = std::env::var_os("OMANGO_PREVIEW") {
            self.frames += 1;
            if self.frames == 35 {
                if let Some(&id) = self.order.ids.first() {
                    self.selected = self.row(id)
                }
            }
            if self.frames == 45 {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            }
            if let Some(image) = ctx.input(|i| {
                i.events.iter().find_map(|e| {
                    if let Event::Screenshot { image, .. } = e {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            }) {
                let bytes: Vec<_> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                image::save_buffer(
                    file,
                    &bytes,
                    image.width() as u32,
                    image.height() as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }
}
