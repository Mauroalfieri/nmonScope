//! Interfaccia: header con le viste, striscia del periodo, Andamento, Processi, Analisi predittiva.

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};

use chrono::{Datelike, Timelike};
use eframe::egui::{
    self, Align, Align2, Button, Color32, ComboBox, CornerRadius, Frame, Key, Layout, Margin, Rect, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, Ui, pos2, vec2,
};
use egui_plot::{Corner, GridInput, GridMark, HLine, HoverPosition, Legend, Line, LineStyle, Plot, PlotPoints, Span, VLine};

use crate::analysis::{
    analyse_recurrence, build_forecast, build_indicators, binned_stress, chronic_keys, ind_label, ind_unit,
    process_series, process_summary, resolve_thresholds, run_analysis, sample_step, Analysis, Cfg, Eta, Forecast, Group, Ind,
    Metric, Next, ProcRow, Sev, ThrCfg, INDICATORS,
};
use crate::data::{
    ceil_hour, describe, dt, floor_day, floor_hour, fmt_day, fmt_day_time, fmt_eta, fmt_hm, fmt_hours, fmt_input,
    fmt_min, fmt_period, fnum, parse_input, wd,
};
use crate::theme::{self, alpha, fid, fid_bold, fid_cond, level_of, mix, txt, txt_b, Pal};
use crate::{i18n, name_of, Store};

const DEFAULT_RES: [&str; 3] = ["CPU_ALL", "MEM", "DISKBUSY"];
const RES_THR: [(&str, &str); 2] = [("DISKBUSY", "disk_busy"), ("JFSFILE", "fs_used")];

fn res_ind(res: &str) -> Option<&'static [&'static str]> {
    Some(match res {
        "CPU_ALL" => &["cpu_busy", "cpu_wait"],
        "MEM" => &["mem_used", "swap_used"],
        "MEMNEW" | "MEMUSE" => &["mem_used"],
        "DISKBUSY" => &["disk_busy"],
        "JFSFILE" => &["fs_used"],
        "NET" => &["net_total"],
        _ => return None,
    })
}

fn sev_idx(s: Sev) -> usize {
    match s {
        Sev::Alta => 0,
        Sev::Media => 1,
        Sev::Bassa => 2,
    }
}

#[derive(PartialEq, Clone, Copy)]
enum View {
    Trend,
    Procs,
    Analysis,
}

struct LoadResult {
    store: Store,
    inds: HashMap<String, Ind>,
    touched: Vec<String>,
    errors: Vec<String>,
}

struct Loader {
    rx: mpsc::Receiver<LoadResult>,
    done: Arc<AtomicUsize>,
    total: usize,
}

struct StripRow {
    name: String,
    color: usize,
    v: Vec<f32>,
}

#[derive(Default)]
struct Strip {
    /// intervallo mostrato (coincide con il periodo scelto)
    v0: i64,
    v1: i64,
    /// inizio e durata in secondi del primo blocco, numero di blocchi
    t0: i64,
    bs: i64,
    n: usize,
    rows: Vec<StripRow>,
    chronic: Vec<String>,
    /// soglie usate per i colori, per server (senza gli indicatori cronici)
    thr: Vec<Vec<(&'static str, f64)>>,
}

struct Series {
    name: String,
    color: usize,
    style: usize,
    segs: Vec<Vec<[f64; 2]>>,
}

struct Chart {
    res: String,
    desc: String,
    series: Vec<Series>,
    peak: Option<(f64, String)>,
    thr: Vec<f64>,
    spans: Vec<(f64, f64, bool)>,
}

/// Lista a scelta multipla con campo di ricerca.
#[derive(Default)]
struct FList {
    items: Vec<(String, String)>,
    sel: BTreeSet<String>,
    q: String,
}

impl FList {
    fn set_items(&mut self, items: Vec<(String, String)>) {
        let keys: BTreeSet<String> = items.iter().map(|x| x.0.clone()).collect();
        self.sel.retain(|k| keys.contains(k));
        self.items = items;
    }

    fn selected(&self) -> Vec<String> {
        self.items.iter().filter(|x| self.sel.contains(&x.0)).map(|x| x.0.clone()).collect()
    }

    /// Ritorna true se la selezione è cambiata.
    fn ui(&mut self, ui: &mut Ui, pal: &Pal, title: &str, rows: usize, hint: Option<&str>) -> bool {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(txt_b(title, 13.0, pal.ink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let q = self.q.to_lowercase();
                if ui.add(Button::new(txt(tr!("list.none"), 12.0, pal.text2)).frame(false)).clicked() {
                    for (k, l) in &self.items {
                        if l.to_lowercase().contains(&q) {
                            self.sel.remove(k);
                        }
                    }
                    changed = true;
                }
                if ui.add(Button::new(txt(tr!("list.all"), 12.0, pal.text2)).frame(false)).clicked() {
                    for (k, l) in &self.items {
                        if l.to_lowercase().contains(&q) {
                            self.sel.insert(k.clone());
                        }
                    }
                    changed = true;
                }
            });
        });
        ui.add(field(&pal, &mut self.q).hint_text(tr!("list.filter")).desired_width(f32::INFINITY));
        let q = self.q.to_lowercase();
        Frame::new()
            .fill(pal.surface)
            .stroke(Stroke::new(1.0, pal.line))
            .corner_radius(6)
            .inner_margin(Margin::same(4))
            .show(ui, |ui| {
                ScrollArea::vertical().id_salt(title).max_height(rows as f32 * 24.0).auto_shrink([false, true]).show(
                    ui,
                    |ui| {
                        ui.set_width(ui.available_width());
                        if self.items.is_empty() {
                            ui.label(txt(tr!("list.empty"), 12.0, pal.muted));
                        }
                        ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for (k, l) in self.items.iter().filter(|x| x.1.to_lowercase().contains(&q)) {
                                let on = self.sel.contains(k);
                                let r = ui.add(
                                    Button::selectable(on, txt(l, 13.0, pal.ink)).wrap_mode(egui::TextWrapMode::Truncate),
                                );
                                if r.clicked() {
                                    if on {
                                        self.sel.remove(k);
                                    } else {
                                        self.sel.insert(k.clone());
                                    }
                                    changed = true;
                                }
                            }
                        });
                    },
                );
            });
        if let Some(h) = hint {
            ui.label(txt(h, 12.0, pal.muted));
        }
        changed
    }
}

/// Avvio automatico per prove e schermate: carica i file, apre una vista, salva un PNG ed esce.
#[derive(Default, Clone)]
pub struct Shot {
    pub path: PathBuf,
    pub view: String,
    pub dark: bool,
    pub event: bool,
    pub detail: bool,
    /// dopo qualche fotogramma passa alle ultime N ore (simula un cambio di periodo)
    pub then_hours: Option<i64>,
    /// dopo qualche fotogramma preme «Zoom +»
    pub zoom: bool,
    frames: u32,
    done: Arc<std::sync::atomic::AtomicBool>,
}

pub struct App {
    ctx: egui::Context,
    autoload: Vec<PathBuf>,
    shot: Option<Shot>,
    pal: Pal,
    dark: bool,
    view: View,
    st: Store,
    inds: HashMap<String, Ind>,
    servers: Vec<String>,
    srv_on: HashMap<String, bool>,
    res: FList,
    cols: FList,
    hl: bool,
    bounds: Option<(i64, i64)>,
    sel: Option<(i64, i64)>,
    in_start: String,
    in_end: String,
    strip: Strip,
    drag_from: Option<i64>,
    drag_sel: Option<(i64, i64)>,
    /// periodi precedenti, per «Indietro»
    phist: Vec<(i64, i64)>,
    /// primo clic della selezione sui grafici e posizione del puntatore
    pick_a: Option<i64>,
    pick_hover: Option<f64>,
    hint: Option<String>,
    an: Option<Analysis>,
    an_gen: u64,
    fc: HashMap<String, Forecast>,
    thr_ui: Vec<(&'static str, bool, String)>,
    lb: String,
    md: String,
    gap: String,
    an_period: bool,
    sel_event: Option<usize>,
    detail_event: Option<usize>,
    sev_on: [bool; 3],
    charts: Option<(u64, Vec<Chart>)>,
    status: String,
    loader: Option<Loader>,
    errors: Vec<String>,
    // processi
    pgroup: Group,
    pmetric: Metric,
    psort_peak: bool,
    pmin: String,
    pq: String,
    ptop: String,
    pstack: bool,
    prows: Vec<ProcRow>,
    psel: BTreeSet<usize>,
    pfocus: Option<usize>,
    pplot: Option<(String, Vec<(String, Vec<i64>, Vec<f64>)>, bool)>,
    /// periodo per cui è stato calcolato il grafico dei processi
    pplot_sel: Option<(i64, i64)>,
    /// lingue disponibili (file .lng)
    langs: Vec<i18n::LangInfo>,
    // analisi
    heat_srv: String,
    heat_ind: String,
    // vista dei grafici: un nuovo "epoch" riporta tutti i grafici al periodo intero
    view_epoch: u64,
    zoom_req: Option<f64>,
    /// logo dell'intestazione (icona dell'app)
    logo: Option<egui::TextureHandle>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, files: Vec<PathBuf>, shot: Option<Shot>) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let mut app = App::empty_like(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx, &app.pal);
        app.autoload = files;
        app.shot = shot;
        app
    }

    fn step_shot(&mut self, ctx: &egui::Context) {
        let Some(shot) = self.shot.as_mut() else { return };
        if self.loader.is_some() || !self.autoload.is_empty() {
            ctx.request_repaint();
            return;
        }
        shot.frames += 1;
        let (frames, view, dark, event, detail) = (shot.frames, shot.view.clone(), shot.dark, shot.event, shot.detail);
        if frames == 1 {
            self.view = match view.as_str() {
                "processi" => View::Procs,
                "analisi" => View::Analysis,
                _ => View::Trend,
            };
            if dark {
                self.dark = true;
                self.pal = Pal::new(true);
                theme::apply(ctx, &self.pal);
            }
            if self.view == View::Procs {
                self.update_proc_list();
                let vis = self.proc_visible();
                self.psel = vis.iter().take(5).copied().collect();
                self.pfocus = vis.first().copied();
                self.plot_procs();
            }
            if event || detail {
                let mut ev = self.period_events();
                if let Some(an) = &self.an {
                    ev.sort_by_key(|&i| (sev_idx(an.events[i].sev), -an.events[i].start));
                }
                if let Some(&i) = ev.first() {
                    self.pick_event(i);
                    if detail {
                        self.detail_event = Some(i);
                    }
                }
            }
        }
        if frames == 6 {
            if let Some(h) = self.shot.as_ref().unwrap().then_hours {
                self.quick_period(Some(h));
            }
        }
        if (frames == 9 || frames == 11) && self.shot.as_ref().unwrap().zoom {
            // come due clic sul grafico: il terzo centrale del periodo
            if let Some((a, b)) = self.sel {
                let d = (b - a) / 3;
                self.zoom_to(a + d, b - d);
            }
        }
        let shot = self.shot.as_mut().unwrap();
        if frames == 16 {
            let path = shot.path.clone();
            let done = shot.done.clone();
            let c2 = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                if let Err(e) = save_png(&path, &img) {
                    eprintln!("schermata non salvata: {e}");
                }
                done.store(true, Ordering::Relaxed);
                c2.request_repaint();
            })));
        }
        if shot.done.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }

    // ================================================================ caricamento
    fn pick_files(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .set_title(tr!("dialog.pick_files"))
            .add_filter(tr!("dialog.filter_nmon"), &["nmon", "txt", "csv"])
            .add_filter(tr!("dialog.filter_all"), &["*"])
            .pick_files()
        {
            self.start_load(paths);
        }
    }

    fn pick_folder(&mut self) {
        if let Some(dir) = rfd::FileDialog::new().set_title(tr!("dialog.pick_folder")).pick_folder() {
            let mut out = Vec::new();
            collect_nmon(&dir, &mut out);
            out.sort();
            if out.is_empty() {
                self.status = tr!("status.no_nmon_in", dir = dir.display());
            }
            self.start_load(out);
        }
    }

    fn start_load(&mut self, paths: Vec<PathBuf>) {
        if self.loader.is_some() || paths.is_empty() {
            return;
        }
        let mut store = std::mem::take(&mut self.st);
        let done = Arc::new(AtomicUsize::new(0));
        let d2 = done.clone();
        let (tx, rx) = mpsc::channel();
        let total = paths.len();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let (touched, errors) = store.load(&paths, &|n| {
                d2.store(n, Ordering::Relaxed);
                ctx.request_repaint();
            });
            let inds: HashMap<String, Ind> = touched
                .iter()
                .filter_map(|h| build_indicators(&store.data[h]).map(|i| (h.clone(), i)))
                .collect();
            let _ = tx.send(LoadResult { store, inds, touched, errors });
            ctx.request_repaint();
        });
        self.loader = Some(Loader { rx, done, total });
    }

    fn poll_loader(&mut self) {
        let Some(l) = &self.loader else { return };
        match l.rx.try_recv() {
            Ok(r) => {
                self.loader = None;
                self.st = r.store;
                self.inds.extend(r.inds);
                self.errors = r.errors;
                if !r.touched.is_empty() {
                    self.after_load();
                }
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.status = tr!("status.reading", done = l.done.load(Ordering::Relaxed), total = l.total);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.loader = None;
                self.status = tr!("status.read_error");
            }
        }
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if dropped.is_empty() {
            return;
        }
        let mut out = Vec::new();
        for p in dropped {
            if p.is_dir() {
                collect_nmon(&p, &mut out);
            } else {
                out.push(p);
            }
        }
        out.sort();
        self.start_load(out);
    }

    fn after_load(&mut self) {
        self.servers = self.st.data.keys().cloned().collect();
        let all = self.servers.len() <= 4;
        for (i, s) in self.servers.iter().enumerate() {
            self.srv_on.entry(s.clone()).or_insert(all || i == 0);
        }
        self.bounds = data_bounds(&self.st);
        self.refresh_resources();
        let span_h = self.bounds.map_or(0.0, |(a, b)| (b - a) as f64 / 3600.0);
        self.phist.clear();
        self.pick_a = None;
        self.quick_period(if span_h <= 168.0 { None } else { Some(168) });
        self.run_analysis(true);
        let nproc = self.servers.iter().filter(|s| self.st.procs.contains_key(*s)).count();
        let failed = if self.errors.is_empty() { String::new() } else { format!(" {}", tr!("status.files_failed", n = self.errors.len())) };
        self.status = tr!(
            "status.loaded",
            files = i18n::count("file", self.st.loaded.len()),
            servers = i18n::count("server", self.servers.len()),
            procs = i18n::count("server", nproc),
            failed = failed
        );
    }

    fn clear_all(&mut self) {
        let mut fresh = App::empty_like(&self.ctx);
        fresh.dark = self.dark;
        fresh.pal = self.pal.clone();
        fresh.thr_ui = std::mem::take(&mut self.thr_ui);
        fresh.status = tr!("status.cleared");
        *self = fresh;
    }

    fn empty_like(ctx: &egui::Context) -> App {
        let cc_ctx = ctx.clone();
        let pal = Pal::new(false);
        let mut a = App {
            ctx: cc_ctx,
            autoload: Vec::new(),
            shot: None,
            pal,
            dark: false,
            view: View::Trend,
            st: Store::default(),
            inds: HashMap::new(),
            servers: Vec::new(),
            srv_on: HashMap::new(),
            res: FList::default(),
            cols: FList::default(),
            hl: true,
            bounds: None,
            sel: None,
            in_start: String::new(),
            in_end: String::new(),
            strip: Strip::default(),
            drag_from: None,
            drag_sel: None,
            phist: Vec::new(),
            pick_a: None,
            pick_hover: None,
            hint: None,
            an: None,
            an_gen: 0,
            fc: HashMap::new(),
            thr_ui: Vec::new(),
            lb: "30".into(),
            md: "5".into(),
            gap: "10".into(),
            an_period: false,
            sel_event: None,
            detail_event: None,
            sev_on: [true; 3],
            charts: None,
            status: tr!("status.welcome"),
            loader: None,
            errors: Vec::new(),
            pgroup: Group::Cmd,
            pmetric: Metric::Cpu,
            psort_peak: false,
            pmin: "0.1".into(),
            pq: String::new(),
            ptop: "5".into(),
            pstack: false,
            prows: Vec::new(),
            psel: BTreeSet::new(),
            pfocus: None,
            pplot: None,
            pplot_sel: None,
            langs: i18n::available(),
            heat_srv: String::new(),
            heat_ind: String::new(),
            view_epoch: 0,
            zoom_req: None,
            logo: crate::icon::logo_texture(ctx),
        };
        a.thr_ui = INDICATORS.iter().map(|(k, _, _, d, _)| (*k, true, format!("{d}"))).collect();
        a
    }

    // ================================================================ server e risorse
    fn sel_servers(&self) -> Vec<String> {
        self.servers.iter().filter(|s| *self.srv_on.get(*s).unwrap_or(&false)).cloned().collect()
    }

    fn server_idx(&self, s: &str) -> usize {
        self.servers.iter().position(|x| x == s).unwrap_or(0)
    }

    fn refresh_resources(&mut self) {
        let servers = {
            let s = self.sel_servers();
            if s.is_empty() { self.servers.clone() } else { s }
        };
        let mut keys: BTreeSet<String> = BTreeSet::new();
        for s in &servers {
            keys.extend(self.st.data[s].keys().cloned());
        }
        let had = self.res.sel.iter().any(|k| keys.contains(k));
        self.res.set_items(
            keys.iter()
                .map(|k| {
                    let d = describe(k);
                    (k.clone(), if d.is_empty() { k.clone() } else { format!("{k}  {d}") })
                })
                .collect(),
        );
        if !had {
            let def: Vec<String> = DEFAULT_RES.iter().filter(|k| keys.contains(**k)).map(|s| s.to_string()).collect();
            self.res.sel = if def.is_empty() { keys.iter().take(1).cloned().collect() } else { def.into_iter().collect() };
        }
        self.refresh_columns();
    }

    fn refresh_columns(&mut self) {
        let servers = {
            let s = self.sel_servers();
            if s.is_empty() { self.servers.clone() } else { s }
        };
        let mut names: Vec<String> = Vec::new();
        for r in self.res.selected() {
            for s in &servers {
                if let Some(t) = self.st.data[s].get(&r) {
                    for c in &t.cols {
                        if !names.contains(c) {
                            names.push(c.clone());
                        }
                    }
                }
            }
        }
        self.cols.set_items(names.into_iter().map(|c| (c.clone(), c)).collect());
    }

    // ================================================================ periodo
    fn set_period(&mut self, mut a: i64, mut b: i64) {
        if let Some((lo, hi)) = self.bounds {
            a = a.max(floor_hour(lo));
            b = b.min(ceil_hour(hi));
        }
        if b - a < 60 {
            b = a + 60;
        }
        self.sel = Some((a, b));
        self.in_start = fmt_input(a);
        self.in_end = fmt_input(b);
        self.detail_event = None;
    }

    fn quick_period(&mut self, hours: Option<i64>) {
        let Some((lo, hi)) = self.bounds else { return };
        let end = ceil_hour(hi);
        let start = hours.map_or(floor_hour(lo), |h| end - h * 3600);
        self.set_period(start, end);
    }

    fn quick_on(&self, hours: Option<i64>) -> bool {
        let (Some((lo, hi)), Some((a, b))) = (self.bounds, self.sel) else { return false };
        match hours {
            None => a <= floor_hour(lo) && b >= floor_hour(hi),
            Some(h) => (b - ceil_hour(hi)).abs() < 3600 && ((b - a) - h * 3600).abs() < 3600,
        }
    }

    /// Passa a un nuovo periodo ricordando quello attuale per «Indietro».
    fn zoom_to(&mut self, a: i64, b: i64) {
        let (a, b) = (a.min(b), a.max(b));
        let (a, b) = if b - a < 60 { ((a + b) / 2 - 30, (a + b) / 2 + 30) } else { (a, b) };
        if let Some(cur) = self.sel {
            if self.phist.last() != Some(&cur) {
                self.phist.push(cur);
            }
        }
        self.set_period(a, b);
        if self.phist.last() == self.sel.as_ref() {
            self.phist.pop();
        }
    }

    fn period_back(&mut self) {
        if let Some((a, b)) = self.phist.pop() {
            self.set_period(a, b);
        }
        self.pick_a = None;
    }

    fn period_reset(&mut self) {
        self.phist.clear();
        self.pick_a = None;
        self.quick_period(None);
    }

    /// Ingrandisce (f > 1) o allarga (f < 1) il periodo attorno al centro.
    fn zoom_factor(&mut self, f: f64) {
        let (Some((a, b)), Some((lo, hi))) = (self.sel, self.bounds) else { return };
        let (lo, hi) = (floor_hour(lo), ceil_hour(hi));
        let c = (a + b) as f64 / 2.0;
        let half = ((b - a) as f64 / 2.0 / f).max(30.0).min((hi - lo) as f64 / 2.0);
        let (mut na, mut nb) = ((c - half).round() as i64, (c + half).round() as i64);
        if na < lo {
            nb += lo - na;
            na = lo;
        }
        if nb > hi {
            na -= nb - hi;
            nb = hi;
        }
        self.zoom_to(na.max(lo), nb);
    }

    /// Sposta il periodo di `d` secondi mantenendone la durata.
    fn pan(&mut self, d: i64) {
        let (Some((a, b)), Some((lo, hi))) = (self.sel, self.bounds) else { return };
        let (lo, hi) = (floor_hour(lo), ceil_hour(hi));
        let d = d.clamp((lo - a).min(0), (hi - b).max(0));
        if d != 0 {
            self.set_period(a + d, b + d);
        }
    }

    fn apply_pcmd(&mut self, c: PCmd) {
        match c {
            PCmd::Back => self.period_back(),
            PCmd::ZoomIn => self.zoom_factor(2.0),
            PCmd::ZoomOut => self.zoom_factor(0.5),
            PCmd::Reset => self.period_reset(),
        }
    }

    fn plot_hint(&self) -> String {
        match self.pick_a {
            Some(a) => tr!("plot.pick_started", time = fmt_day_time(a)),
            None => tr!("plot.hint"),
        }
    }

    fn apply_typed_period(&mut self) {
        match (parse_input(&self.in_start), parse_input(&self.in_end)) {
            (Some(a), Some(b)) if a < b => {
                self.zoom_to(a, b);
            }
            (Some(_), Some(_)) => self.status = tr!("status.dates_swapped"),
            _ => {
                self.status = tr!("status.bad_date");
                if let Some((a, b)) = self.sel {
                    self.in_start = fmt_input(a);
                    self.in_end = fmt_input(b);
                }
            }
        }
    }

    fn rebuild_strip(&mut self) {
        if self.bounds.is_none() {
            self.strip = Strip::default();
            return;
        }
        let cfg = self.cfg(false).unwrap_or_default();
        let mut chronic = Vec::new();
        let mut thrs = Vec::new();
        for s in &self.servers {
            let mut keep = Vec::new();
            if let Some(ind) = self.inds.get(s) {
                let thr = match self.an.as_ref().and_then(|a| a.thr.get(s)) {
                    Some(t) => t.clone(),
                    None => resolve_thresholds(ind, &cfg),
                };
                let ch = chronic_keys(ind, &thr);
                for k in &ch {
                    chronic.push(tr!("fmt.what_on_server", what = ind_label(k).to_lowercase(), server = s));
                }
                keep = thr.into_iter().filter(|(k, _)| !ch.contains(k)).collect();
            }
            thrs.push(keep);
        }
        self.strip = Strip { thr: thrs, chronic, ..Default::default() };
        self.fill_strip();
    }

    /// Calcola i blocchi colorati per l'intervallo mostrato (il periodo scelto).
    fn fill_strip(&mut self) {
        let Some((v0, v1)) = self.sel.or(self.bounds) else { return };
        let span = (v1 - v0).max(60);
        // un blocco non è mai più corto dell'intervallo tra due campioni
        let sample = self
            .servers
            .iter()
            .filter_map(|s| self.inds.get(s))
            .map(|ind| {
                let (a, b) = ind.range(Some(v0), Some(v1));
                let (a, b) = if b - a >= 3 { (a, b) } else { (0, ind.t.len().min(2000)) };
                sample_step(&ind.t[a..b])
            })
            .min()
            .unwrap_or(60);
        let target = (span / 480).max(sample);
        let bs = [60i64, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400, 172800, 604800]
            .into_iter()
            .find(|s| *s >= target)
            .unwrap_or(604800);
        let t0 = if bs >= 86400 {
            floor_day(v0)
        } else if bs > 3600 {
            floor_hour(v0)
        } else {
            v0 - v0.rem_euclid(bs)
        };
        let n = ((v1 - t0 + bs - 1) / bs).max(1) as usize;
        let rows = self
            .servers
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let v = match (self.inds.get(s), self.strip.thr.get(i)) {
                    (Some(ind), Some(thr)) => binned_stress(ind, thr, t0, bs, n),
                    _ => vec![f32::NAN; n],
                };
                StripRow { name: s.clone(), color: i, v }
            })
            .collect();
        let st = &mut self.strip;
        (st.v0, st.v1, st.t0, st.bs, st.n, st.rows) = (v0, v1, t0, bs, n, rows);
    }

    // ================================================================ analisi
    fn cfg(&self, strict: bool) -> Result<Cfg, String> {
        let mut out = Vec::new();
        for (k, en, val) in &self.thr_ui {
            let (_, _, _, def, pct) = INDICATORS.iter().find(|x| x.0 == *k).unwrap();
            let v = match val.replace(',', ".").trim().parse::<f64>() {
                Ok(v) => v,
                Err(_) if strict => return Err(tr!("status.thr_not_number", name = ind_label(k))),
                Err(_) => *def,
            };
            out.push((*k, ThrCfg { enabled: *en, value: v, pct: *pct }));
        }
        Ok(out)
    }

    fn run_analysis(&mut self, silent: bool) {
        if self.servers.is_empty() {
            if !silent {
                self.status = tr!("status.load_first");
            }
            return;
        }
        let cfg = match self.cfg(true) {
            Ok(c) => c,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let parse = |s: &str| s.trim().parse::<i64>().ok();
        let (Some(lb), Some(md), Some(gap)) = (parse(&self.lb), parse(&self.md), parse(&self.gap)) else {
            self.status = tr!("status.params_int");
            return;
        };
        let (t0, t1) = match (self.an_period, self.sel) {
            (true, Some((a, b))) => (Some(a), Some(b)),
            _ => (None, None),
        };
        let an = run_analysis(&self.inds, &self.servers, t0, t1, &cfg, lb, md, gap);
        self.sel_event = None;
        self.detail_event = None;
        if an.servers.is_empty() {
            self.an = None;
            self.fc.clear();
            if !silent {
                self.status = tr!("status.analysis_skipped");
            }
        } else {
            self.fc = an.servers.iter().map(|s| (s.clone(), build_forecast(&an, s))).collect();
            if !silent {
                self.status = tr!("status.analysis_done", events = i18n::count("event", an.events.len()), servers = i18n::count("server", an.servers.len()));
            }
            let ks: BTreeSet<&str> = an.events.iter().map(|e| e.key).collect();
            if !ks.iter().any(|k| ind_label(k) == self.heat_ind) {
                self.heat_ind = String::new();
            }
            self.an = Some(an);
        }
        self.an_gen += 1;
        self.rebuild_strip();
    }

    fn period_events(&self) -> Vec<usize> {
        let Some(an) = &self.an else { return Vec::new() };
        let on = self.sel_servers();
        an.events
            .iter()
            .enumerate()
            .filter(|(_, e)| on.contains(&e.server))
            .filter(|(_, e)| self.sel.is_none_or(|(a, b)| e.end >= a && e.start <= b))
            .map(|(i, _)| i)
            .collect()
    }

    fn pick_event(&mut self, i: usize) {
        if self.sel_event == Some(i) {
            self.sel_event = None;
            return;
        }
        self.sel_event = Some(i);
        self.detail_event = None;
        let e = &self.an.as_ref().unwrap().events[i];
        let (s, t) = (e.start, e.end + e.step);
        if let Some((a, b)) = self.sel {
            if s < a || t > b {
                self.set_period(s - 6 * 3600, t + 6 * 3600);
                self.detail_event = None;
            }
        }
    }

    // ================================================================ frame
    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.autoload.is_empty() && self.loader.is_none() {
            let files = std::mem::take(&mut self.autoload);
            self.start_load(files);
        }
        self.poll_loader();
        self.handle_drops(&ctx);
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.pick_a.is_some() {
                self.pick_a = None;
            } else {
                self.detail_event = None;
            }
        }
        let pal = self.pal.clone();

        egui::Panel::top("header")
            .frame(Frame::NONE.fill(pal.ground).inner_margin(Margin { left: 24, right: 24, top: 16, bottom: 10 }))
            .show(ui, |ui| self.header(ui));
        egui::Panel::top("period")
            .frame(Frame::NONE.fill(pal.ground).inner_margin(Margin { left: 24, right: 24, top: 0, bottom: 6 }))
            .show(ui, |ui| self.period_card(ui));
        egui::Panel::bottom("status")
            .frame(Frame::NONE.fill(pal.ground).inner_margin(Margin { left: 26, right: 24, top: 4, bottom: 8 }))
            .show(ui, |ui| {
                ui.label(txt(&self.status, 12.0, pal.muted));
            });
        egui::CentralPanel::no_frame()
            .frame(Frame::NONE.fill(pal.ground).inner_margin(Margin { left: 24, right: 24, top: 6, bottom: 4 }))
            .show(ui, |ui| {
                if self.loader.is_some() {
                    card(ui, &pal, |ui| {
                        ui.set_min_size(ui.available_size());
                        ui.centered_and_justified(|ui| {
                            ui.label(txt(&self.status, 15.0, pal.text2));
                        });
                    });
                    return;
                }
                match self.view {
                    View::Trend => self.trend_view(ui),
                    View::Procs => self.proc_view(ui),
                    View::Analysis => self.analysis_view(ui),
                }
            });

        self.step_shot(&ctx);
        if !self.errors.is_empty() {
            let mut open = true;
            egui::Window::new(tr!("errors.title")).open(&mut open).collapsible(false).resizable(true).show(&ctx, |ui| {
                ui.label(txt(tr!("errors.intro"), 13.0, pal.ink));
                ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for e in &self.errors {
                        ui.label(txt(e, 12.0, pal.text2));
                    }
                });
            });
            if !open {
                self.errors.clear();
            }
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        ui.horizontal(|ui| {
            if let Some(logo) = &self.logo {
                ui.add(egui::Image::new(logo).fit_to_exact_size(vec2(40.0, 40.0)));
                ui.add_space(4.0);
            }
            ui.vertical(|ui| {
                ui.label(txt_b("nmonScope", 21.0, pal.ink));
                ui.label(txt(subtitle(&self.st, self.bounds), 13.0, pal.muted));
            });
            ui.add_space(24.0);
            Frame::new().fill(pal.nav).corner_radius(8).inner_margin(Margin::same(3)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (v, key) in [(View::Trend, "view.trend"), (View::Procs, "view.procs"), (View::Analysis, "view.analysis")] {
                    let on = self.view == v;
                    let label = tr!(key);
                    let t = if on { txt_b(label, 13.0, pal.ink) } else { txt(label, 13.0, pal.text2) };
                    let b = Button::new(t)
                        .fill(if on { pal.surface } else { Color32::TRANSPARENT })
                        .stroke(Stroke::NONE)
                        .corner_radius(6)
                        .min_size(vec2(0.0, 30.0));
                    if ui.add(b).clicked() {
                        self.view = v;
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let busy = self.loader.is_some();
                if ui.add_enabled(!busy, primary_btn(&pal, &tr!("btn.add_files"))).clicked() {
                    self.pick_files();
                }
                if ui.add_enabled(!busy, ghost_btn(&pal, &tr!("btn.add_folder"))).clicked() {
                    self.pick_folder();
                }
                if ui.add_enabled(!busy, ghost_btn(&pal, &tr!("btn.clear"))).clicked() {
                    self.clear_all();
                }
                ui.add_space(8.0);
                let mut dark = self.dark;
                if ui.checkbox(&mut dark, txt(tr!("header.dark"), 13.0, pal.text2)).changed() {
                    self.dark = dark;
                    self.pal = Pal::new(dark);
                    theme::apply(ui.ctx(), &self.pal);
                }
                ui.add_space(8.0);
                self.lang_menu(ui);
            });
        });
    }

    /// Menu a discesa per la lingua dell'interfaccia.
    fn lang_menu(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        let cur = i18n::current();
        let name = self.langs.iter().find(|l| l.code == cur).map_or(cur.clone(), |l| l.name.clone());
        let mut pick = None;
        ComboBox::from_id_salt("lang")
            .selected_text(txt(format!("🌐 {name}"), 13.0, pal.text2))
            .width(130.0)
            .show_ui(ui, |ui| {
                for l in &self.langs {
                    if ui.selectable_label(l.code == cur, &l.name).clicked() {
                        pick = Some(l.code.clone());
                    }
                }
            })
            .response
            .on_hover_text(tr!("header.language_tip"));
        if let Some(code) = pick.filter(|c| *c != cur) {
            i18n::choose(&code);
            // testi che dipendono dalla lingua: grafici e striscia vengono ricalcolati
            self.charts = None;
            self.heat_ind.clear();
            self.refresh_resources();
            self.rebuild_strip();
            self.status = tr!("status.language", name = self.langs.iter().find(|l| l.code == code).map_or(code.clone(), |l| l.name.clone()));
        }
    }

    // ------------------------------------------------------------ striscia
    fn period_card(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        card(ui, &pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(txt_b(tr!("period.title"), 15.0, pal.ink));
                ui.add_space(12.0);
                ui.label(txt(tr!("period.from"), 13.0, pal.text2));
                let r1 = ui.add(field(&pal, &mut self.in_start).desired_width(132.0));
                ui.label(txt(tr!("period.to"), 13.0, pal.text2));
                let r2 = ui.add(field(&pal, &mut self.in_end).desired_width(132.0));
                if (r1.lost_focus() || r2.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter)) {
                    self.apply_typed_period();
                }
                if let Some((a, b)) = self.drag_preview().or(self.sel) {
                    ui.label(txt(format!("({})", fmt_hours((b - a) as f64 / 3600.0)), 13.0, pal.muted));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (label, h) in
                        [("period.all", None), ("period.7d", Some(168)), ("period.3d", Some(72)), ("period.24h", Some(24))]
                    {
                        let on = self.quick_on(h);
                        if ui.add(pill(&pal, &tr!(label), on, None)).clicked() {
                            match h {
                                None => self.period_reset(),
                                Some(_) => {
                                    let cur = self.sel;
                                    self.quick_period(h);
                                    if let Some(c) = cur.filter(|c| Some(*c) != self.sel) {
                                        self.phist.push(c);
                                    }
                                }
                            }
                        }
                    }
                });
            });
            ui.add_space(4.0);
            self.strip_ui(ui);
            ui.horizontal(|ui| {
                let hint = self.hint.take().unwrap_or_else(|| {
                    tr!("strip.hint")
                });
                ui.label(txt(hint, 12.0, pal.muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| legend_ui(ui, &pal));
            });
            if !self.strip.chronic.is_empty() {
                ui.label(txt(
                    tr!("strip.chronic", list = self.strip.chronic.join(", ")),
                    12.0,
                    pal.text2,
                ));
            }
        });
    }

    fn drag_preview(&self) -> Option<(i64, i64)> {
        self.drag_sel
    }

    fn strip_ui(&mut self, ui: &mut Ui) {
        const LABEL_W: f32 = 128.0;
        const ROW_H: f32 = 20.0;
        const GAP: f32 = 6.0;
        const TOP: f32 = 6.0;
        const AXIS_H: f32 = 24.0;
        // la striscia mostra sempre il periodo scelto
        if let Some(v) = self.sel.or(self.bounds) {
            if !self.strip.thr.is_empty() && v != (self.strip.v0, self.strip.v1) {
                self.fill_strip();
            }
        }
        let pal = self.pal.clone();
        let nrows = self.strip.rows.len().max(1);
        let h = TOP + nrows as f32 * (ROW_H + GAP) + AXIS_H;
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
        let p = ui.painter_at(rect.expand(2.0));
        if self.strip.rows.is_empty() {
            p.text(
                pos2(rect.left() + LABEL_W, rect.top() + 16.0),
                Align2::LEFT_CENTER,
                tr!("strip.empty"),
                fid(13.0),
                pal.muted,
            );
            return;
        }
        let (v0, v1, t0, bs, n) = (self.strip.v0, self.strip.v1, self.strip.t0, self.strip.bs, self.strip.n);
        let span = (v1 - v0).max(1) as f64;
        let x0 = rect.left() + LABEL_W;
        let pw = (rect.width() - LABEL_W - 4.0).max(50.0);
        let hx = |t: i64| x0 + ((t - v0) as f64 / span) as f32 * pw;
        let xt = |x: f32| v0 + (((x - x0) / pw) as f64 * span).round() as i64;
        let clip = |x: f32| x.clamp(x0, x0 + pw);
        // blocchi disegnati: almeno 2,5 pixel ciascuno
        let pxb = pw as f64 * bs as f64 / span;
        let mult = ((2.5 / pxb).ceil() as usize).max(1);
        let gs = bs * mult as i64;
        let ng = n.div_ceil(mult);
        let gap = if hx(t0 + gs) - hx(t0) >= 3.0 { 1.0 } else { 0.0 };
        let drag = self.drag_sel;
        let ybot = rect.top() + TOP + nrows as f32 * (ROW_H + GAP) - GAP;
        for (r, row) in self.strip.rows.iter().enumerate() {
            let y0 = rect.top() + TOP + r as f32 * (ROW_H + GAP);
            p.rect_filled(
                Rect::from_min_size(pos2(rect.left() + 8.0, y0 + ROW_H / 2.0 - 1.5), vec2(14.0, 3.0)),
                1,
                pal.server(row.color),
            );
            p.text(pos2(rect.left() + 28.0, y0 + ROW_H / 2.0), Align2::LEFT_CENTER, &row.name, fid_cond(13.0), pal.ink2);
            for g in 0..ng {
                let seg = &row.v[g * mult..((g + 1) * mult).min(row.v.len())];
                let m = seg.iter().copied().filter(|x| !x.is_nan()).fold(f32::NAN, |a, b| if a.is_nan() || b > a { b } else { a });
                let Some(lvl) = level_of(m) else { continue };
                let ta = t0 + g as i64 * gs;
                let tb = ta + gs;
                let inside = drag.is_none_or(|(a, b)| tb > a && ta < b);
                let c = if inside { pal.levels[lvl] } else { mix(pal.levels[lvl], pal.surface, 0.72) };
                let (xa, xb) = (clip(hx(ta)), clip(hx(tb) - gap));
                if xb > xa {
                    p.rect_filled(Rect::from_min_max(pos2(xa, y0), pos2(xb, y0 + ROW_H)), 0, c);
                }
            }
        }
        // asse dei tempi: dai mesi fino ai minuti
        let pps = pw as f64 / span;
        let steps = [
            60i64, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400, 172800, 604800, 1209600, 2592000,
        ];
        let step = steps.into_iter().find(|s| *s as f64 * pps >= 72.0).unwrap_or(2592000);
        let line_span = (rect.top() + TOP - 4.0)..=(ybot + 4.0);
        if step < 86400 {
            let mut t = floor_day(v0);
            while t < v0 {
                t += step;
            }
            let mut first = true;
            while t <= v1 {
                let x = hx(t);
                let d = dt(t);
                let midnight = d.hour() == 0 && d.minute() == 0;
                p.vline(x, line_span.clone(), Stroke::new(if midnight { 2.0 } else { 1.0 }, pal.surface));
                let label = if midnight {
                    tr!("date.wd_day", wd = i18n::day_short(wd(t)), day = d.day())
                } else if first {
                    format!("{} {}", tr!("date.wd_day", wd = i18n::day_short(wd(t)), day = d.day()), d.format("%H:%M"))
                } else {
                    d.format("%H:%M").to_string()
                };
                if x + 30.0 < x0 + pw + 4.0 {
                    p.text(pos2(x + 4.0, ybot + 14.0), Align2::LEFT_CENTER, label, fid_cond(12.0), pal.muted);
                }
                first = false;
                t += step;
            }
        } else {
            let sd = step / 86400;
            let mut d = floor_day(v0);
            if d < v0 {
                d += 86400;
            }
            let mut i = 0i64;
            while d < v1 {
                let date = dt(d);
                let show = if sd >= 30 { date.day() == 1 } else { i % sd == 0 };
                if show {
                    let x = hx(d);
                    p.vline(x, line_span.clone(), Stroke::new(2.0, pal.surface));
                    let label = if sd == 1 {
                        tr!("date.wd_day", wd = i18n::day_short(wd(d)), day = date.day())
                    } else if sd < 30 {
                        tr!("date.day_month", day = date.day(), month = i18n::month_short(date.month0() as usize))
                    } else {
                        tr!("date.month_year", month = i18n::month_short(date.month0() as usize), year = date.year())
                    };
                    p.text(pos2(x + 4.0, ybot + 14.0), Align2::LEFT_CENTER, label, fid_cond(12.0), pal.muted);
                }
                d += 86400;
                i += 1;
            }
        }
        // criticità
        if let Some(an) = &self.an {
            for e in &an.events {
                if e.end + e.step < v0 || e.start > v1 {
                    continue;
                }
                let Some(r) = self.strip.rows.iter().position(|x| x.name == e.server) else { continue };
                let x = hx(e.start.max(v0));
                let y0 = rect.top() + TOP + r as f32 * (ROW_H + GAP);
                let rr = Rect::from_min_max(pos2(x - 1.0, y0 - 3.0), pos2(x + 2.0, y0 + ROW_H + 3.0));
                p.rect_filled(rr.expand(1.0), 0, pal.surface);
                p.rect_filled(rr, 0, pal.crit_dark);
            }
        }
        // selezione in corso
        if let Some((a, b)) = drag {
            p.rect_stroke(
                Rect::from_min_max(pos2(hx(a), rect.top() + TOP - 5.0), pos2(hx(b), ybot + 5.0)),
                3,
                Stroke::new(2.0, pal.ink),
                StrokeKind::Middle,
            );
        }
        // pulsante per tornare all'intero periodo dei dati
        let zoomed = !self.quick_on(None);
        let mut reset_hover = false;
        if zoomed {
            let br = Rect::from_min_size(pos2(rect.left() + 4.0, ybot + 4.0), vec2(LABEL_W - 14.0, 20.0));
            let b = Button::new(txt(tr!("strip.reset"), 12.0, pal.ink2))
                .fill(pal.soft)
                .stroke(Stroke::new(1.0, pal.line2))
                .corner_radius(5);
            let r = ui.put(br, b).on_hover_text(tr!("strip.reset_tip"));
            reset_hover = r.hovered();
            if r.clicked() {
                self.period_reset();
                return;
            }
        }

        // interazione
        // aggancio al minuto se lo spazio lo permette (almeno 4 pixel), altrimenti ai blocchi
        let unit = if 60.0 * pps >= 4.0 { 60 } else { gs };
        let base = if unit == 60 { 0 } else { t0 };
        let snap = |t: i64| (base + ((t - base) as f64 / unit as f64).round() as i64 * unit).clamp(v0, v1);
        if resp.drag_started() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if pos.x >= x0 {
                    self.drag_from = Some(xt(pos.x));
                }
            }
        }
        if resp.dragged() {
            if let (Some(h0), Some(pos)) = (self.drag_from, resp.interact_pointer_pos()) {
                let h1 = xt(pos.x.clamp(x0, x0 + pw));
                let (mut a, mut b) = (snap(h0.min(h1)), snap(h0.max(h1)));
                if b - a < unit {
                    b = (a + unit).min(v1);
                    a = (b - unit).max(v0);
                }
                self.drag_sel = Some((a, b));
                self.in_start = fmt_input(a);
                self.in_end = fmt_input(b);
            }
        }
        if resp.drag_stopped() {
            if let Some((a, b)) = self.drag_sel {
                if (a, b) != (v0, v1) {
                    self.zoom_to(a, b);
                } else if let Some((a, b)) = self.sel {
                    self.in_start = fmt_input(a);
                    self.in_end = fmt_input(b);
                }
            }
            self.drag_from = None;
            self.drag_sel = None;
        }
        if resp.clicked() && !reset_hover {
            if let Some(pos) = resp.interact_pointer_pos() {
                if pos.x >= x0 {
                    let t = xt(pos.x).clamp(v0, v1 - 1);
                    if span > 2.0 * 86400.0 {
                        let day = floor_day(t);
                        self.zoom_to(day, day + 86400);
                    } else if span > 2.0 * 3600.0 {
                        let hr = floor_hour(t);
                        self.zoom_to(hr, hr + 3600);
                    }
                }
            }
        }
        if let Some(pos) = resp.hover_pos() {
            let r = ((pos.y - rect.top() - TOP) / (ROW_H + GAP)).floor();
            if pos.x >= x0 && r >= 0.0 && (r as usize) < self.strip.rows.len() && self.drag_sel.is_none() {
                let row = &self.strip.rows[r as usize];
                let g = (xt(pos.x) - t0).div_euclid(gs);
                if g >= 0 && (g as usize) < ng {
                    let g = g as usize;
                    let seg = &row.v[g * mult..((g + 1) * mult).min(row.v.len())];
                    let m = seg.iter().copied().filter(|x| !x.is_nan()).fold(f32::NAN, f32::max);
                    let ta = t0 + g as i64 * gs;
                    let when = format!(
                        "{}{}",
                        fmt_day_time(ta),
                        if gs > 60 { format!(" {}", tr!("strip.block", dur = fmt_dur(gs))) } else { String::new() }
                    );
                    self.hint = Some(if m.is_nan() {
                        tr!("strip.tip_nodata", server = row.name, when = when)
                    } else {
                        tr!("strip.tip_peak", server = row.name, when = when, pct = format!("{:.0}", m * 100.0))
                    });
                }
            }
            if pos.x >= x0 {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
        }
    }

    // ================================================================ Andamento
    fn trend_view(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        egui::Panel::left("filters")
            .resizable(false)
            .exact_size(250.0)
            .show_separator_line(false)
            .frame(Frame::NONE.inner_margin(Margin { left: 0, right: 12, top: 0, bottom: 0 }))
            .show(ui, |ui| {
                ScrollArea::vertical().id_salt("filters_scroll").show(ui, |ui| self.filters(ui));
            });
        egui::Panel::right("crit")
            .resizable(false)
            .exact_size(372.0)
            .show_separator_line(false)
            .frame(Frame::NONE.inner_margin(Margin { left: 12, right: 0, top: 0, bottom: 0 }))
            .show(ui, |ui| self.crit_panel(ui));
        egui::CentralPanel::no_frame().show(ui, |ui| {
            card(ui, &pal, |ui| {
                ui.set_min_size(ui.available_size());
                self.charts_ui(ui);
            });
        });
    }

    fn filters(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        ui.label(txt_b(tr!("filters.servers"), 13.0, pal.ink));
        if self.servers.is_empty() {
            ui.label(txt(tr!("filters.no_servers"), 12.0, pal.muted));
        }
        let mut changed = false;
        let nfiles = |s: &str| self.st.loaded.iter().filter(|(_, h)| h == s).count();
        for (i, s) in self.servers.clone().iter().enumerate() {
            ui.horizontal(|ui| {
                let on = self.srv_on.entry(s.clone()).or_insert(false);
                if ui.checkbox(on, "").changed() {
                    changed = true;
                }
                let (r, _) = ui.allocate_exact_size(vec2(14.0, 10.0), Sense::hover());
                ui.painter().rect_filled(Rect::from_center_size(r.center(), vec2(14.0, 3.0)), 1, pal.server(i));
                ui.label(txt(s, 13.0, pal.ink));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(txt(tr!("filters.n_files", n = i18n::count("file", nfiles(s))), 12.0, pal.muted));
                });
            });
        }
        if changed {
            self.refresh_resources();
            self.sel_event = None;
        }
        ui.add_space(12.0);
        if self.res.ui(ui, &pal, &tr!("filters.resources"), 9, None) {
            self.refresh_columns();
        }
        ui.add_space(12.0);
        self.cols.ui(ui, &pal, &tr!("filters.columns"), 6, Some(&tr!("filters.columns_hint")));
        ui.add_space(10.0);
        ui.checkbox(&mut self.hl, txt(tr!("filters.highlight"), 13.0, pal.ink));
        ui.add_space(12.0);
        ui.label(txt_b(tr!("filters.loaded"), 13.0, pal.ink));
        Frame::new().fill(pal.surface).stroke(Stroke::new(1.0, pal.line)).corner_radius(6).inner_margin(Margin::same(6)).show(
            ui,
            |ui| {
                ScrollArea::vertical().id_salt("files").max_height(110.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if self.st.loaded.is_empty() {
                        ui.label(txt(tr!("filters.loaded_none"), 11.0, pal.muted));
                    }
                    for (p, h) in &self.st.loaded {
                        ui.label(txt(format!("{}: {h}", name_of(p)), 11.0, pal.text2));
                    }
                });
            },
        );
    }

    fn chart_key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.sel.hash(&mut h);
        self.sel_servers().hash(&mut h);
        self.res.selected().hash(&mut h);
        self.cols.selected().hash(&mut h);
        self.hl.hash(&mut h);
        self.sel_event.hash(&mut h);
        self.an_gen.hash(&mut h);
        self.st.loaded.len().hash(&mut h);
        h.finish()
    }

    fn build_charts(&self) -> Vec<Chart> {
        let servers = self.sel_servers();
        let multi = servers.len() > 1;
        let Some((t0, t1)) = self.sel.or(self.bounds) else { return Vec::new() };
        let span = (t1 - t0) as f64;
        let colsel: BTreeSet<String> = self.cols.selected().into_iter().collect();
        let mut out = Vec::new();
        for res in self.res.selected() {
            let mut ch =
                Chart { res: res.clone(), desc: describe(&res), series: Vec::new(), peak: None, thr: Vec::new(), spans: Vec::new() };
            let mut ci = 0usize;
            for srv in &servers {
                let Some(tab) = self.st.data[srv].get(&res) else { continue };
                let (a, b) = tab.range(Some(t0), Some(t1));
                if a == b {
                    continue;
                }
                let picked: Vec<usize> = (0..tab.cols.len()).filter(|&c| colsel.contains(&tab.cols[c])).collect();
                let cols: Vec<usize> = if picked.is_empty() { (0..tab.cols.len()).collect() } else { picked };
                for (j, &c) in cols.iter().enumerate() {
                    let pts = downsample(&tab.t[a..b], &tab.v[c][a..b], t0, span);
                    for p in &pts {
                        if ch.peak.as_ref().is_none_or(|(v, _)| p[1] > *v) {
                            ch.peak = Some((p[1], if multi { srv.clone() } else { tab.cols[c].clone() }));
                        }
                    }
                    let (color, style, name) = if multi {
                        (self.server_idx(srv), j % 4, format!("{srv} {}", tab.cols[c]))
                    } else {
                        (ci, 0, tab.cols[c].clone())
                    };
                    ci += 1;
                    ch.series.push(Series { name, color, style, segs: break_gaps(pts) });
                }
            }
            if let Some(an) = &self.an {
                if let Some((_, ik)) = RES_THR.iter().find(|(r, _)| *r == res) {
                    for s in &servers {
                        if let Some(th) = an.thr_of(s, ik) {
                            if !ch.thr.contains(&th) {
                                ch.thr.push(th);
                            }
                        }
                    }
                }
                if self.hl {
                    let related = res_ind(&res);
                    for (i, e) in an.events.iter().enumerate() {
                        if !servers.contains(&e.server) || related.is_some_and(|r| !r.contains(&e.key)) {
                            continue;
                        }
                        if e.end < t0 || e.start > t1 {
                            continue;
                        }
                        ch.spans.push((e.start as f64, (e.end + e.step) as f64, self.sel_event == Some(i)));
                    }
                }
            }
            out.push(ch);
        }
        out
    }

    fn charts_ui(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        let detail = self.detail_event.and_then(|i| self.an.as_ref().and_then(|a| a.events.get(i)).map(|e| (i, e.clone())));
        ui.horizontal(|ui| {
            match &detail {
                Some((_, e)) => {
                    ui.label(txt_b(tr!("fmt.what_on_server", what = ind_label(e.key), server = e.server), 14.0, pal.ink));
                    ui.label(txt(tr!("detail.subtitle", time = fmt_day_time(e.start)), 12.0, pal.muted));
                    if ui.add(ghost_btn(&pal, &tr!("detail.back"))).clicked() {
                        self.detail_event = None;
                    }
                }
                None => {
                    ui.label(txt_b(tr!("charts.title"), 14.0, pal.ink));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if detail.is_some() {
                    match plot_toolbar(ui, &pal) {
                        Some(PlotCmd::Home) => self.view_epoch += 1,
                        Some(PlotCmd::Zoom(f)) => self.zoom_req = Some(f),
                        None => {}
                    }
                } else if let Some(c) = period_toolbar(ui, &pal, !self.phist.is_empty(), !self.quick_on(None)) {
                    self.apply_pcmd(c);
                }
            });
        });
        let hint = if detail.is_some() { tr!("plot.hint_detail") } else { self.plot_hint() };
        ui.label(txt(hint, 11.0, if self.pick_a.is_some() { pal.ink } else { pal.muted }));
        if self.st.data.is_empty() {
            empty(ui, &pal, &tr!("charts.empty"));
            return;
        }
        if let Some((_, e)) = detail {
            let zoom = self.zoom_req.take();
            self.event_plot(ui, &e, zoom);
            return;
        }
        if self.sel_servers().is_empty() || self.res.sel.is_empty() {
            empty(ui, &pal, &tr!("charts.choose"));
            return;
        }
        let key = self.chart_key();
        if self.charts.as_ref().is_none_or(|(k, _)| *k != key) {
            self.charts = Some((key, self.build_charts()));
        }
        let (t0, t1) = self.sel.or(self.bounds).unwrap();
        let sel_band = self.sel_event.and_then(|i| self.an.as_ref().map(|a| (&a.events[i], a.lookback)));
        let band = sel_band.map(|(e, lb)| ((e.start - lb * 60) as f64, (e.end + e.step) as f64));
        let charts = &self.charts.as_ref().unwrap().1;
        let n = charts.len().max(1);
        let avail = ui.available_height();
        let h = ((avail - n as f32 * 34.0) / n as f32).max(170.0);
        // l'asse dei tempi è sempre il periodo scelto: lo cambiano i due clic, lo scorrimento
        // orizzontale e i pulsanti; la striscia in alto segue
        let link = ui.scope_id().with("xlink");
        let pick = self.pick_a;
        let prev_hover = self.pick_hover;
        let mut nav = PlotNav::default();
        ScrollArea::vertical().id_salt("charts").show(ui, |ui| {
            for c in charts {
                ui.horizontal(|ui| {
                    ui.label(txt_b(&c.res, 13.0, pal.ink));
                    ui.label(txt(&c.desc, 13.0, pal.text2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some((v, w)) = &c.peak {
                            ui.label(txt(tr!("charts.peak", value = fnum(*v, 1), what = w), 12.0, pal.text2));
                        }
                    });
                });
                let nser = c.series.len();
                let mut plot = locked_plot(Plot::new(("chart", &c.res)))
                    .height(h)
                    .link_cursor(link, [true, false])
                    .include_y(0.0)
                    .x_grid_spacer(time_spacer)
                    .x_axis_formatter(axis_fmt)
                    .label_formatter(|pos| {
                        Some(match pos {
                            HoverPosition::NearDataPoint { plot_name, position, .. } => {
                                let n = if plot_name.is_empty() { String::new() } else { format!("{plot_name}\n") };
                                format!("{n}{}\n{}", fmt_day_time(position.x as i64), fnum(position.y, 1))
                            }
                            HoverPosition::Elsewhere { position } => {
                                format!("{}\n{}", fmt_day_time(position.x as i64), fnum(position.y, 1))
                            }
                        })
                    });
                if (1..=8).contains(&nser) {
                    plot = plot.legend(Legend::default().position(Corner::LeftTop).background_alpha(0.85));
                }
                let r = plot.show(ui, |pu| {
                    pu.set_plot_bounds_x(t0 as f64..=t1.max(t0 + 60) as f64);
                    for (a, b, strong) in &c.spans {
                        pu.span(Span::new("", *a..=*b).fill(alpha(pal.crit, if *strong { 0.26 } else { 0.12 })).border_width(0.0));
                    }
                    if let Some((a, b)) = band {
                        pu.span(Span::new("", a..=b).fill(alpha(pal.ink, 0.05)).border_width(0.0));
                        pu.vline(VLine::new("", a).color(alpha(pal.ink, 0.7)).width(0.8));
                        pu.vline(VLine::new("", b).color(alpha(pal.ink, 0.7)).width(0.8));
                    }
                    for s in &c.series {
                        let color = pal.server(s.color);
                        let style = match s.style {
                            1 => LineStyle::dashed_loose(),
                            2 => LineStyle::dotted_dense(),
                            3 => LineStyle::dashed_dense(),
                            _ => LineStyle::Solid,
                        };
                        for (k, seg) in s.segs.iter().enumerate() {
                            let name = if k == 0 { s.name.as_str() } else { "" };
                            pu.line(Line::new(name, PlotPoints::from(seg.clone())).color(color).width(1.3).style(style));
                        }
                    }
                    for th in &c.thr {
                        pu.hline(HLine::new("", *th).color(pal.crit).width(1.2).style(LineStyle::dashed_loose()));
                    }
                    draw_pick(pu, &pal, pick, prev_hover);
                });
                nav.read(ui, &r, t1 - t0);
                ui.add_space(8.0);
            }
            if charts.iter().any(|c| c.series.len() > 8) {
                ui.label(txt(
                    tr!("charts.legend_hidden"),
                    12.0,
                    pal.muted,
                ));
            }
        });
        self.apply_nav(nav);
    }

    /// Applica clic e scorrimento letti sui grafici.
    fn apply_nav(&mut self, nav: PlotNav) {
        self.pick_hover = nav.hover;
        if let Some(x) = nav.click {
            let x = x.round() as i64;
            match self.pick_a.take() {
                None => self.pick_a = Some(x),
                Some(a) => self.zoom_to(a, x),
            }
        }
        if nav.pan.abs() >= 1.0 {
            self.pan(nav.pan.round() as i64);
        }
    }

    fn event_plot(&self, ui: &mut Ui, e: &crate::analysis::Event, zoom: Option<f64>) {
        let pal = &self.pal;
        let an = self.an.as_ref().unwrap();
        let df = &an.ind[&e.server];
        let thr = &an.thr[&e.server];
        let lb = an.lookback * 60;
        let (a, b) = df.range(Some(e.start - 2 * lb), Some(e.end + lb));
        ui.label(txt_b(
            tr!("detail.severity", sev = e.sev.name().to_lowercase(), value = fnum(e.peak, 1), unit = ind_unit(e.key)),
            13.0,
            pal.ink,
        ));
        let mut ymax: f64 = 130.0;
        let mut lines = Vec::new();
        for (j, (k, th)) in thr.iter().enumerate() {
            let v = df.get(k).unwrap();
            let pts: Vec<[f64; 2]> =
                (a..b).filter(|&r| !v[r].is_nan()).map(|r| [df.t[r] as f64, v[r] / th * 100.0]).collect();
            for p in &pts {
                ymax = ymax.max(p[1]);
            }
            lines.push((ind_label(k), j, *k == e.key, pts));
        }
        let t0 = df.t.get(a).copied().unwrap_or(e.start) as f64;
        let t1 = df.t.get(b.saturating_sub(1)).copied().unwrap_or(e.end) as f64;
        Plot::new(("event", e.start, e.key, &e.server, self.view_epoch))
            .height(ui.available_height())
            .default_x_bounds(t0, t1.max(t0 + 60.0))
            .default_y_bounds(0.0, (ymax * 1.05).min(300.0))
            .allow_scroll(false)
            .x_grid_spacer(time_spacer)
            .x_axis_formatter(axis_fmt)
            .y_axis_label(tr!("detail.y_axis"))
            .legend(Legend::default().position(Corner::LeftTop).background_alpha(0.85))
            .show(ui, |pu| {
                if let Some(f) = zoom {
                    pu.zoom_bounds(vec2(f as f32, 1.0), pu.plot_bounds().center());
                }
                pu.span(
                    Span::new(tr!("detail.signal_window"), (e.start - lb) as f64..=e.start as f64)
                        .fill(alpha(pal.levels[3], 0.16))
                        .border_width(0.0),
                );
                pu.span(
                    Span::new(tr!("detail.event"), e.start as f64..=(e.end + e.step) as f64).fill(alpha(pal.crit, 0.2)).border_width(0.0),
                );
                pu.hline(HLine::new("", 100.0).color(pal.crit).width(1.2).style(LineStyle::dashed_loose()));
                for (name, j, main, pts) in lines {
                    pu.line(Line::new(name, PlotPoints::from(pts)).color(pal.server(j)).width(if main { 2.6 } else { 1.2 }));
                }
            });
    }

    // ------------------------------------------------------------ criticità
    fn crit_panel(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        let evs = self.period_events();
        let mut counts = [0usize; 3];
        if let Some(an) = &self.an {
            for &i in &evs {
                counts[sev_idx(an.events[i].sev)] += 1;
            }
        }
        let mut listed: Vec<usize> = evs
            .iter()
            .copied()
            .filter(|&i| self.sev_on[sev_idx(self.an.as_ref().unwrap().events[i].sev)])
            .collect();
        if let Some(an) = &self.an {
            listed.sort_by_key(|&i| (sev_idx(an.events[i].sev), -an.events[i].start));
        }
        Frame::new()
            .fill(pal.surface)
            .stroke(Stroke::new(1.0, pal.line))
            .corner_radius(10)
            .inner_margin(Margin { left: 0, right: 0, top: 14, bottom: 6 })
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.label(txt_b(tr!("crit.title"), 15.0, pal.ink));
                    if self.an.is_some() {
                        ui.label(txt(tr!("crit.in_period", n = listed.len()), 13.0, pal.muted));
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    for (k, sev) in [Sev::Alta, Sev::Media, Sev::Bassa].into_iter().enumerate() {
                        let on = self.sev_on[k];
                        let (bg, ink) = pal.sev[k];
                        if ui.add(pill(&pal, &format!("{} {}", sev.name(), counts[k]), on, Some((bg, ink)))).clicked() {
                            self.sev_on[k] = !on;
                        }
                    }
                });
                ui.add_space(8.0);
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(r, 0, pal.line);
                ScrollArea::vertical().id_salt("crit_list").show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if self.an.is_none() {
                        pad_label(ui, &pal, &tr!("crit.empty"));
                        return;
                    }
                    if listed.is_empty() {
                        pad_label(
                            ui,
                            &pal,
                            &if evs.is_empty() { tr!("crit.none") } else { tr!("crit.none_hidden") },
                        );
                        return;
                    }
                    const LIMIT: usize = 80;
                    let mut clicked = None;
                    let mut detail = None;
                    for &i in listed.iter().take(LIMIT) {
                        let (c, d) = self.event_row(ui, i);
                        if c {
                            clicked = Some(i);
                        }
                        if d {
                            detail = Some(i);
                        }
                    }
                    if listed.len() > LIMIT {
                        pad_label(
                            ui,
                            &pal,
                            &tr!("crit.more", n = listed.len() - LIMIT),
                        );
                    }
                    if let Some(i) = clicked {
                        self.pick_event(i);
                    }
                    if let Some(i) = detail {
                        self.detail_event = Some(i);
                    }
                });
            });
    }

    /// Ritorna (clic sulla riga, clic su «Mostra il dettaglio»).
    fn event_row(&self, ui: &mut Ui, i: usize) -> (bool, bool) {
        let pal = &self.pal;
        let an = self.an.as_ref().unwrap();
        let e = &an.events[i];
        let open = self.sel_event == Some(i);
        let (sbg, sink) = pal.sev[sev_idx(e.sev)];
        let mut detail = false;
        let mut head_rect = Rect::NOTHING;
        Frame::new().fill(if open { pal.soft } else { pal.surface }).inner_margin(Margin::symmetric(14, 9)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let r = ui.horizontal_top(|ui| {
                Frame::new().fill(sbg).corner_radius(4).inner_margin(Margin::symmetric(7, 2)).show(ui, |ui| {
                    ui.set_min_width(40.0);
                    ui.label(txt_b(e.sev.name(), 12.0, sink));
                });
                ui.vertical(|ui| {
                    ui.label(txt_b(tr!("fmt.what_on_server", what = ind_label(e.key), server = e.server), 13.0, pal.ink));
                    let end = e.end + e.step;
                    ui.label(txt(
                        tr!(
                            "crit.row",
                            day = fmt_day(e.start),
                            from = fmt_hm(e.start),
                            to = fmt_hm(end),
                            dur = fmt_min((end - e.start) as f64 / 60.0),
                            peak = fnum(e.peak, 1),
                            unit = ind_unit(e.key),
                            thr = fnum(e.thr, 1)
                        ),
                        12.0,
                        pal.text2,
                    ));
                });
            });
            head_rect = r.response.rect;
            if open {
                ui.add_space(6.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(62.0);
                    ui.vertical(|ui| {
                        ui.label(txt_b(tr!("crit.before", n = an.lookback), 12.0, pal.ink2));
                        match &e.pre {
                            None => {
                                ui.label(txt(tr!("crit.no_data_before"), 12.0, pal.text2));
                            }
                            Some(pre) => {
                                let mut items: Vec<_> = pre.iter().filter(|p| p.elevated || p.rising).collect();
                                items.sort_by(|a, b| (b.z + b.rz).partial_cmp(&(a.z + a.rz)).unwrap());
                                if items.is_empty() {
                                    ui.label(txt(
                                        tr!("crit.no_signal"),
                                        12.0,
                                        pal.text2,
                                    ));
                                }
                                for p in items.iter().take(4) {
                                    let what = if p.elevated { tr!("signal.elevated") } else { tr!("signal.rising") };
                                    let same = if p.key == e.key { format!(" {}", tr!("signal.same")) } else { String::new() };
                                    let lead = if p.lead.is_nan() { String::new() } else { tr!("signal.lead", dur = fmt_min(p.lead)) };
                                    ui.label(txt(format!("{}{same} {what}{lead}", ind_label(p.key)), 12.0, pal.ink2));
                                }
                            }
                        }
                        if let Some(rec) = an.rec.get(&(e.server.clone(), e.key)) {
                            let t = if rec.recurring_hour {
                                tr!(
                                    "crit.recurs",
                                    k = rec.hour_count,
                                    n = rec.n,
                                    from = format!("{:02}:00", rec.hour_start),
                                    to = format!("{:02}:00", (rec.hour_start + 3) % 24)
                                )
                            } else if rec.n >= 2 {
                                tr!("crit.recurs_no_hour", n = rec.n)
                            } else {
                                tr!("crit.only_one")
                            };
                            ui.add_space(4.0);
                            ui.label(txt(t, 12.0, pal.text2));
                        }
                        ui.add_space(4.0);
                        if ui.add(ghost_btn(pal, &tr!("crit.show_detail"))).clicked() {
                            detail = true;
                        }
                    });
                });
            }
        });
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(r, 0, pal.rule);
        let resp = ui.interact(head_rect, ui.scope_id().with(("ev", i)), Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        (resp.clicked(), detail)
    }

    // ================================================================ Processi
    fn update_proc_list(&mut self) {
        let servers: Vec<String> = {
            let s = self.sel_servers();
            if s.is_empty() { self.servers.clone() } else { s }
        }
        .into_iter()
        .filter(|s| self.st.procs.contains_key(s))
        .collect();
        if servers.is_empty() {
            self.status = tr!("status.no_procs");
            return;
        }
        let (t0, t1) = self.sel.map_or((None, None), |(a, b)| (Some(a), Some(b)));
        let mut rows = Vec::new();
        for s in &servers {
            rows.extend(process_summary(s, &self.st.procs[s], t0, t1, self.pgroup, self.pmetric));
        }
        rows.sort_by(|a, b| b.avg.partial_cmp(&a.avg).unwrap());
        self.status = tr!("status.procs_listed", n = i18n::count("process", rows.len()), servers = i18n::count("server", servers.len()));
        self.prows = rows;
        self.psel.clear();
        self.pfocus = None;
    }

    fn proc_visible(&self) -> Vec<usize> {
        let mn: f64 = self.pmin.replace(',', ".").trim().parse().unwrap_or(0.0);
        let q = self.pq.trim().to_lowercase();
        let mut idx: Vec<usize> = (0..self.prows.len())
            .filter(|&i| {
                let r = &self.prows[i];
                let v = if self.psort_peak { r.peak } else { r.avg };
                v >= mn
                    && (q.is_empty()
                        || format!("{} {} {} {} {}", r.key, r.cmd, r.user, r.full, r.pids).to_lowercase().contains(&q))
            })
            .collect();
        if self.psort_peak {
            idx.sort_by(|&a, &b| self.prows[b].peak.partial_cmp(&self.prows[a].peak).unwrap());
        }
        idx
    }

    fn plot_procs(&mut self) {
        if self.psel.is_empty() {
            self.status = tr!("status.select_proc");
            return;
        }
        let (t0, t1) = self.sel.map_or((None, None), |(a, b)| (Some(a), Some(b)));
        let rows: Vec<&ProcRow> = self.psel.iter().map(|&i| &self.prows[i]).collect();
        let multi = rows.iter().map(|r| &r.server).collect::<BTreeSet<_>>().len() > 1;
        let mut series = Vec::new();
        for r in rows {
            let (t, v) = process_series(&self.st.procs[&r.server], &r.key, t0, t1, self.pgroup, self.pmetric);
            let base = if r.key.chars().count() <= 60 { r.key.clone() } else { format!("{}…", r.key.chars().take(57).collect::<String>()) };
            series.push((if multi { format!("{}: {base}", r.server) } else { base }, t, v));
        }
        let mname = match self.pmetric {
            Metric::Cpu => "%CPU",
            Metric::Usr => "%Usr",
            Metric::Sys => "%Sys",
        };
        let gname = match self.pgroup {
            Group::Pid => tr!("procs.by_pid"),
            Group::Cmd => tr!("procs.by_cmd"),
            Group::Args => tr!("procs.by_args"),
        };
        self.pplot = Some((tr!("procs.plot_title", metric = mname, group = gname, n = series.len()), series, self.pstack));
        self.pplot_sel = self.sel;
    }

    fn proc_view(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        card(ui, &pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(txt_b(tr!("procs.title"), 15.0, pal.ink));
                ui.add_space(16.0);
                ui.label(txt(tr!("procs.group_by"), 13.0, pal.text2));
                Frame::new().fill(pal.nav).corner_radius(6).inner_margin(Margin::same(2)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (g, key) in [(Group::Pid, "procs.group_pid"), (Group::Cmd, "procs.group_cmd"), (Group::Args, "procs.group_args")] {
                        let on = self.pgroup == g;
                        let l = tr!(key);
                        let b = Button::new(if on { txt_b(&l, 12.0, pal.ink) } else { txt(&l, 12.0, pal.text2) })
                            .fill(if on { pal.surface } else { Color32::TRANSPARENT })
                            .stroke(Stroke::NONE)
                            .corner_radius(5);
                        if ui.add(b).clicked() && !on {
                            self.pgroup = g;
                            self.update_proc_list();
                        }
                    }
                });
                ui.label(txt(tr!("procs.metric"), 13.0, pal.text2));
                let before = self.pmetric;
                ComboBox::from_id_salt("pmetric")
                    .selected_text(match self.pmetric {
                        Metric::Cpu => "%CPU",
                        Metric::Usr => "%Usr",
                        Metric::Sys => "%Sys",
                    })
                    .width(80.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.pmetric, Metric::Cpu, "%CPU");
                        ui.selectable_value(&mut self.pmetric, Metric::Usr, "%Usr");
                        ui.selectable_value(&mut self.pmetric, Metric::Sys, "%Sys");
                    });
                if before != self.pmetric {
                    self.update_proc_list();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(primary_btn(&pal, &tr!("procs.refresh"))).clicked() {
                        self.update_proc_list();
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(txt(tr!("procs.show_with"), 13.0, pal.text2));
                ComboBox::from_id_salt("psort")
                    .selected_text(if self.psort_peak { tr!("procs.peak") } else { tr!("procs.avg_cpu") })
                    .width(100.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.psort_peak, false, tr!("procs.avg_cpu"));
                        ui.selectable_value(&mut self.psort_peak, true, tr!("procs.peak"));
                    });
                ui.label(txt(tr!("procs.at_least"), 13.0, pal.text2));
                ui.add(field(&pal, &mut self.pmin).desired_width(50.0));
                ui.label(txt("%", 13.0, pal.text2));
                ui.add_space(12.0);
                ui.add(field(&pal, &mut self.pq).hint_text(tr!("procs.search")).desired_width(300.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(txt(
                        tr!("procs.count", n = i18n::count("process", self.proc_visible().len()), sel = self.psel.len()),
                        12.0,
                        pal.muted,
                    ));
                });
            });
        });
        ui.add_space(12.0);
        let w = ui.available_width() - 12.0;
        let hgt = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(w * 0.46, hgt), Layout::top_down(Align::Min), |ui| {
                card(ui, &pal, |ui| {
                    ui.set_min_size(ui.available_size() - vec2(34.0, 26.0));
                    ui.set_max_width(ui.available_width() - 34.0);
                    self.proc_table(ui);
                });
            });
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(vec2(w * 0.54, hgt), Layout::top_down(Align::Min), |ui| {
                card(ui, &pal, |ui| {
                    ui.set_min_size(ui.available_size() - vec2(34.0, 26.0));
                    ui.set_max_width(ui.available_width() - 34.0);
                    self.proc_plot(ui);
                });
            });
        });
    }

    fn proc_table(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        let vis = self.proc_visible();
        let table_h = (ui.available_height() - 190.0).max(160.0);
        let widths = [0.0f32, 80.0, 60.0, 34.0, 50.0, 50.0, 44.0, 78.0, 78.0];
        let fixed: f32 = widths.iter().sum::<f32>() + 8.0 * 9.0;
        let w0 = (ui.available_width() - fixed - 14.0).max(120.0);
        let head: Vec<String> = ["proc", "server", "user", "pid", "avg", "peak", "samples", "first", "last"].iter().map(|k| tr!(&format!("procs.col.{k}"))).collect();
        let cell = |ui: &mut Ui, w: f32, text: egui::RichText, right: bool| {
            ui.allocate_ui_with_layout(
                vec2(w, 20.0),
                if right { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) },
                |ui| {
                    ui.set_width(w);
                    ui.add(egui::Label::new(text).truncate());
                },
            );
        };
        ui.horizontal(|ui| {
            for (j, hname) in head.iter().enumerate() {
                cell(ui, if j == 0 { w0 } else { widths[j] }, txt_b(hname, 12.0, pal.text2), (4..=6).contains(&j));
            }
        });
        let mut toggle = None;
        ScrollArea::vertical().id_salt("proc_table").max_height(table_h).auto_shrink([false, false]).show(ui, |ui| {
            if self.prows.is_empty() {
                ui.label(txt(
                    tr!("procs.empty"),
                    13.0,
                    pal.text2,
                ));
            }
            for &i in &vis {
                let r = &self.prows[i];
                let on = self.psel.contains(&i);
                let resp = Frame::new()
                    .fill(if on { pal.selbg } else { Color32::TRANSPARENT })
                    .corner_radius(3)
                    .show(ui, |ui| ui.horizontal(|ui| {
                        let key = if r.key.chars().count() <= 70 { r.key.clone() } else { format!("{}…", r.key.chars().take(67).collect::<String>()) };
                        let vals = [
                            key,
                            r.server.clone(),
                            r.user.clone(),
                            r.npid.to_string(),
                            fnum(r.avg, 2),
                            fnum(r.peak, 1),
                            r.active.to_string(),
                            dt(r.first).format(&tr!("date.short_dt")).to_string(),
                            dt(r.last).format(&tr!("date.short_dt")).to_string(),
                        ];
                        for (j, v) in vals.into_iter().enumerate() {
                            cell(ui, if j == 0 { w0 } else { widths[j] }, txt(v, 13.0, pal.ink), (4..=6).contains(&j));
                        }
                    }))
                    .response;
                let click = ui.interact(resp.rect, ui.scope_id().with(("prow", i)), Sense::click());
                if click.clicked() {
                    toggle = Some(i);
                }
            }
        });
        if let Some(i) = toggle {
            if !self.psel.remove(&i) {
                self.psel.insert(i);
                self.pfocus = Some(i);
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(txt(tr!("procs.top"), 13.0, pal.text2));
            ui.add(field(&pal, &mut self.ptop).desired_width(36.0));
            if ui.add(ghost_btn(&pal, &tr!("procs.select_top"))).clicked() {
                let n = self.ptop.trim().parse::<usize>().unwrap_or(5).max(1);
                self.psel = vis.iter().take(n).copied().collect();
                self.pfocus = vis.first().copied();
            }
            if ui.add(ghost_btn(&pal, &tr!("procs.deselect"))).clicked() {
                self.psel.clear();
                self.pfocus = None;
            }
            ui.checkbox(&mut self.pstack, txt(tr!("procs.stacked"), 13.0, pal.ink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(primary_btn(&pal, &tr!("procs.draw"))).clicked() {
                    self.plot_procs();
                }
            });
        });
        ui.add_space(6.0);
        let detail = self.pfocus.filter(|i| self.psel.contains(i)).map(|i| &self.prows[i]);
        let rest = (ui.available_height() - 18.0).max(60.0);
        Frame::new().fill(pal.soft).corner_radius(6).inner_margin(Margin::same(8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical().id_salt("proc_detail").max_height(rest).auto_shrink([false, true]).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match detail {
                None => {
                    ui.label(txt(tr!("procs.click_row"), 12.0, pal.muted));
                }
                Some(r) => {
                    ui.label(txt_b(&r.key, 12.0, pal.ink));
                    ui.label(txt(
                        tr!(
                            "procs.detail",
                            server = r.server,
                            user = if r.user.is_empty() { "-" } else { &r.user },
                            pids = r.pids,
                            n = r.npid,
                            avg = fnum(r.avg, 2),
                            peak = fnum(r.peak, 1)
                        ),
                        12.0,
                        pal.ink2,
                    ));
                    ui.label(txt(
                        tr!("procs.args", args = if r.full.is_empty() { tr!("procs.args_missing") } else { r.full.clone() }),
                        12.0,
                        pal.ink2,
                    ));
                }
            }
            });
        });
    }

    fn proc_plot(&mut self, ui: &mut Ui) {
        // il grafico segue il periodo scelto: se cambia, ridisegna gli stessi processi
        if self.pplot.is_some() && self.pplot_sel != self.sel && !self.psel.is_empty() {
            self.plot_procs();
        }
        let pal = self.pal.clone();
        let pal = &pal;
        ui.horizontal(|ui| {
            ui.label(txt_b(tr!("procs.plot"), 14.0, pal.ink));
            if self.pplot.is_some() {
                let c = ui
                    .with_layout(Layout::right_to_left(Align::Center), |ui| {
                        period_toolbar(ui, pal, !self.phist.is_empty(), !self.quick_on(None))
                    })
                    .inner;
                if let Some(c) = c {
                    self.apply_pcmd(c);
                }
            }
        });
        let Some((t0, t1)) = self.sel.or(self.bounds) else { return };
        let hint = self.plot_hint();
        let pick = self.pick_a;
        let prev_hover = self.pick_hover;
        let Some((title, series, stacked)) = &self.pplot else {
            empty(ui, pal, &tr!("procs.plot_empty"));
            return;
        };
        ui.label(txt(format!("{title}. {hint}"), 12.0, if pick.is_some() { pal.ink } else { pal.muted }));
        let n = series.len();
        let mut plot = locked_plot(Plot::new("procs"))
            .height(ui.available_height())
            .include_y(0.0)
            .x_grid_spacer(time_spacer)
            .x_axis_formatter(axis_fmt);
        if n <= 15 {
            plot = plot.legend(Legend::default().position(Corner::RightTop).background_alpha(0.85));
        }
        let r = plot.show(ui, |pu| {
            pu.set_plot_bounds_x(t0 as f64..=t1.max(t0 + 60) as f64);
            if *stacked {
                let mut acc: Vec<f64> = vec![0.0; series.first().map_or(0, |s| s.2.len())];
                let mut layers = Vec::new();
                for (j, (name, t, v)) in series.iter().enumerate() {
                    for (a, x) in acc.iter_mut().zip(v) {
                        *a += x;
                    }
                    layers.push((name.clone(), j, t.iter().zip(&acc).map(|(t, y)| [*t as f64, *y]).collect::<Vec<_>>()));
                }
                for (name, j, pts) in layers.into_iter().rev() {
                    pu.line(Line::new(name, PlotPoints::from(pts)).color(pal.server(j)).width(1.0).fill(0.0).fill_alpha(0.85));
                }
            } else {
                for (j, (name, t, v)) in series.iter().enumerate() {
                    let pts: Vec<[f64; 2]> = t.iter().zip(v).map(|(t, y)| [*t as f64, *y]).collect();
                    for (k, seg) in break_gaps(pts).into_iter().enumerate() {
                        let n = if k == 0 { name.as_str() } else { "" };
                        pu.line(Line::new(n, PlotPoints::from(seg)).color(pal.server(j)).width(1.3));
                    }
                }
            }
            draw_pick(pu, pal, pick, prev_hover);
        });
        let mut nav = PlotNav::default();
        nav.read(ui, &r, t1 - t0);
        self.apply_nav(nav);
    }

    // ================================================================ Analisi predittiva
    fn analysis_view(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        ScrollArea::vertical().id_salt("analysis").show(ui, |ui| {
            card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(txt_b(tr!("an.rules"), 15.0, pal.ink));
                    ui.label(txt(self.scope_label(), 13.0, pal.muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(primary_btn(&pal, &tr!("an.rerun"))).clicked() {
                            self.run_analysis(false);
                        }
                        ui.checkbox(&mut self.an_period, txt(tr!("an.only_period"), 13.0, pal.ink));
                    });
                });
                ui.add_space(4.0);
                egui::Grid::new("thr_grid").num_columns(4).spacing(vec2(8.0, 8.0)).show(ui, |ui| {
                    for (n, (k, en, val)) in self.thr_ui.iter_mut().enumerate() {
                        let (_, _, unit, _, pct) = INDICATORS.iter().find(|x| x.0 == *k).unwrap();
                        let lab = ind_label(k);
                        Frame::new()
                            .stroke(Stroke::new(1.0, pal.line2))
                            .corner_radius(8)
                            .inner_margin(Margin::symmetric(10, 5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.checkbox(en, txt(&lab, 13.0, pal.ink));
                                    ui.label(txt(if *pct { tr!("an.over_pct") } else { tr!("an.over") }, 13.0, pal.muted));
                                    ui.add(field(&pal, val).desired_width(42.0));
                                    ui.label(txt(if *pct { tr!("an.percentile") } else { unit.to_string() }, 13.0, pal.muted));
                                });
                            });
                        if n % 4 == 3 {
                            ui.end_row();
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (pre, which, post) in [
                        ("an.min_dur", 0, "an.min_dur_post"),
                        ("an.merge", 1, "an.merge_post"),
                        ("an.lookback", 2, "an.lookback_post"),
                    ] {
                        ui.label(txt(tr!(pre), 13.0, pal.text2));
                        let v = match which {
                            0 => &mut self.md,
                            1 => &mut self.gap,
                            _ => &mut self.lb,
                        };
                        ui.add(field(&pal, v).desired_width(36.0));
                        ui.label(txt(tr!(post), 13.0, pal.text2));
                        ui.add_space(18.0);
                    }
                });
            });
            ui.add_space(12.0);
            let w = ui.available_width();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(w * 0.6 - 6.0, 0.0), Layout::top_down(Align::Min), |ui| {
                    card(ui, &pal, |ui| {
                        ui.set_width(ui.available_width() - 34.0);
                        self.forecast_ui(ui);
                    });
                });
                ui.add_space(12.0);
                ui.allocate_ui_with_layout(vec2(w * 0.4 - 6.0, 0.0), Layout::top_down(Align::Min), |ui| {
                    card(ui, &pal, |ui| {
                        ui.set_width(ui.available_width() - 34.0);
                        self.heat_ui(ui);
                    });
                });
            });
            ui.add_space(12.0);
            card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                self.precursor_table(ui);
            });
        });
    }

    fn scope_label(&self) -> String {
        if self.an.is_none() {
            return String::new();
        }
        match (self.an_period, self.sel, self.bounds) {
            (true, Some((a, b)), _) => tr!("an.scope_sel", from = fmt_day(a), to = fmt_day(b)),
            (_, _, Some((a, b))) => tr!("an.scope_all", from = fmt_day(a), to = fmt_day(b)),
            _ => String::new(),
        }
    }

    fn risk_rows(&self) -> Option<(Vec<i64>, Vec<(String, [f64; 24], String, bool)>)> {
        let an = self.an.as_ref()?;
        let t_end = self.fc.values().map(|f| f.t_end).max()?;
        let hours: Vec<i64> = (0..24).map(|i| ceil_hour(t_end) + i * 3600).collect();
        let mut rows = Vec::new();
        for s in &an.servers {
            let fc = &self.fc[s];
            let ch = chronic_keys(&an.ind[s], &an.thr[s]);
            let mut comb = [0.0f64; 24];
            for (k, p) in &fc.risk {
                if ch.contains(k) {
                    continue;
                }
                for (i, t) in hours.iter().enumerate() {
                    comb[i] = comb[i].max(p[dt(*t).hour() as usize]);
                }
            }
            let j = (0..24).fold(0, |b, i| if comb[i] > comb[b] { i } else { b });
            let hh = dt(hours[j]).hour();
            let (mut t, strong) = if comb[j] >= 0.5 {
                (tr!("risk.high", hour = format!("{hh:02}:00")), true)
            } else if comb[j] >= 0.2 {
                (tr!("risk.medium", hour = format!("{hh:02}:00")), true)
            } else if comb[j] > 0.0 {
                (tr!("risk.low", hour = format!("{hh:02}:00")), false)
            } else {
                (tr!("risk.none"), false)
            };
            let above: Vec<String> =
                fc.eta.iter().filter(|e| matches!(e.1, Eta::Above)).map(|e| ind_label(e.0).to_lowercase()).collect();
            if !above.is_empty() {
                t += &tr!("risk.above", list = above.iter().take(2).cloned().collect::<Vec<_>>().join(", "));
            }
            rows.push((s.clone(), comb, t, strong));
        }
        Some((hours, rows))
    }

    fn forecast_ui(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        ui.horizontal(|ui| {
            ui.label(txt_b(tr!("fc.title"), 15.0, pal.ink));
            if let Some(t_end) = self.fc.values().map(|f| f.t_end).max() {
                ui.label(txt(
                    tr!("fc.subtitle", time = fmt_day_time(ceil_hour(t_end))),
                    13.0,
                    pal.muted,
                ));
            }
        });
        let Some((hours, rows)) = self.risk_rows() else {
            ui.label(txt(tr!("fc.empty"), 13.0, pal.text2));
            return;
        };
        const LW: f32 = 128.0;
        const RW: f32 = 240.0;
        const RH: f32 = 28.0;
        const G: f32 = 8.0;
        let h = rows.len() as f32 * (RH + G) + 22.0;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        let p = ui.painter_at(rect);
        let w = (rect.width() - LW - RW - 12.0).max(200.0);
        let cw = w / 24.0;
        for (r, (s, comb, t, strong)) in rows.iter().enumerate() {
            let y = rect.top() + r as f32 * (RH + G);
            p.rect_filled(
                Rect::from_min_size(pos2(rect.left(), y + RH / 2.0 - 1.5), vec2(14.0, 3.0)),
                1,
                pal.server(self.server_idx(s)),
            );
            p.text(pos2(rect.left() + 20.0, y + RH / 2.0), Align2::LEFT_CENTER, s, fid_cond(13.0), pal.ink2);
            for (i, v) in comb.iter().enumerate() {
                let lvl = if *v >= 0.65 { 5 } else if *v >= 0.45 { 4 } else if *v >= 0.3 { 3 } else if *v >= 0.15 { 2 } else if *v >= 0.05 { 1 } else { 0 };
                let x0 = rect.left() + LW + i as f32 * cw;
                p.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x0 + cw - 2.0, y + RH)), 0, pal.levels[lvl]);
            }
            let galley = p.layout(
                t.clone(),
                if *strong { fid_bold(12.0) } else { fid(12.0) },
                if *strong { pal.crit_dark } else { pal.text2 },
                RW - 8.0,
            );
            let gh = galley.size().y;
            p.galley(pos2(rect.left() + LW + w + 14.0, y + RH / 2.0 - gh / 2.0), galley, pal.ink);
        }
        let yb = rect.top() + rows.len() as f32 * (RH + G) + 8.0;
        for i in (0..24).step_by(3) {
            p.text(pos2(rect.left() + LW + i as f32 * cw, yb), Align2::LEFT_CENTER, format!("{}:00", dt(hours[i]).format("%H")), fid_cond(12.0), pal.muted);
        }
        ui.add_space(8.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(r, 0, pal.line);
        ui.add_space(8.0);
        ui.label(txt_b(tr!("fc.trends"), 14.0, pal.ink));
        let an = self.an.as_ref().unwrap();
        let mut items: Vec<(u8, f64, String, &'static str, f64, f64, String)> = Vec::new();
        for s in &an.servers {
            let fc = &self.fc[s];
            let df = &an.ind[s];
            for (k, e) in &fc.eta {
                if ind_unit(k) != "%" {
                    continue;
                }
                let th = an.thr_of(s, k).unwrap();
                let last = df.get(k).and_then(|v| v.iter().rev().find(|x| !x.is_nan()).copied()).unwrap_or(f64::NAN);
                match e {
                    Eta::Above => items.push((
                        0,
                        0.0,
                        s.clone(),
                        k,
                        last,
                        th,
                        tr!("fc.above", value = fnum(last, 1), thr = fnum(th, 0)),
                    )),
                    Eta::Eta { minutes, slope } if *minutes <= 7.0 * 1440.0 => items.push((
                        1,
                        *minutes,
                        s.clone(),
                        k,
                        last,
                        th,
                        tr!("fc.eta", value = fnum(last, 1), slope = fnum(slope * 60.0, 2), eta = fmt_eta(*minutes)),
                    )),
                    _ => {}
                }
            }
        }
        items.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap());
        if items.is_empty() {
            ui.label(txt(tr!("fc.no_trends"), 13.0, pal.text2));
        }
        egui::Grid::new("trends").num_columns(3).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
            for (_, _, s, k, last, th, t) in items.iter().take(8) {
                ui.label(txt(tr!("fmt.what_on_server", what = ind_label(k), server = s), 13.0, pal.ink));
                let (r, _) = ui.allocate_exact_size(vec2(180.0, 12.0), Sense::hover());
                let p = ui.painter();
                let scale = 100f64.max(if last.is_nan() { 0.0 } else { *last });
                p.rect_filled(Rect::from_min_size(r.min + vec2(0.0, 3.0), vec2(180.0, 6.0)), 3, pal.levels[0]);
                if !last.is_nan() {
                    let lvl = level_of((last / th) as f32).unwrap_or(0).max(2);
                    p.rect_filled(
                        Rect::from_min_size(r.min + vec2(0.0, 3.0), vec2((180.0 * last / scale) as f32, 6.0)),
                        3,
                        pal.levels[lvl],
                    );
                }
                let x = r.left() + (180.0 * th / scale) as f32;
                p.rect_filled(Rect::from_min_max(pos2(x - 1.0, r.top()), pos2(x + 1.0, r.bottom())), 0, pal.crit);
                ui.label(txt(t, 12.0, pal.ink2));
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        ui.label(txt_b(tr!("fc.warnings"), 14.0, pal.ink));
        let g_end = self.fc.values().map(|f| f.t_end).max().unwrap_or(0);
        let mut warns = Vec::new();
        for s in &an.servers {
            let fc = &self.fc[s];
            if fc.t_end < g_end - 12 * 3600 {
                warns.push(tr!("fc.w_data_end", server = s, time = fmt_day_time(fc.t_end)));
            }
            for (k, hit, tot) in &fc.warn {
                warns.push(tr!("fc.w_signals", server = s, hit = hit, tot = tot, what = ind_label(k)));
            }
            for (k, n) in &fc.nxt {
                warns.push(match n {
                    Next::Hour { from, to } => {
                        tr!("fc.w_hour", server = s, what = ind_label(k), from = fmt_hm(*from), to = fmt_hm(*to), day = fmt_day(*from))
                    }
                    Next::Period { at } => {
                        tr!("fc.w_period", server = s, what = ind_label(k), time = fmt_day_time(*at))
                    }
                });
            }
        }
        if warns.is_empty() {
            warns.push(tr!("fc.no_warnings"));
        }
        for w in warns.iter().take(10) {
            ui.label(txt(w, 13.0, pal.ink2));
        }
        let ndays = self.fc.values().map(|f| f.ndays).max().unwrap_or(0);
        if ndays < 3 {
            ui.label(txt(
                tr!(if ndays == 1 { "fc.short_history_one" } else { "fc.short_history" }, n = ndays),
                12.0,
                pal.muted,
            ));
        }
    }

    fn heat_ui(&mut self, ui: &mut Ui) {
        let pal = self.pal.clone();
        ui.label(txt_b(tr!("heat.title"), 15.0, pal.ink));
        let (servers, labels) = match &self.an {
            Some(an) => {
                let ks: BTreeSet<&str> = an.events.iter().map(|e| e.key).collect();
                let mut l: Vec<String> = ks.iter().map(|k| ind_label(k)).collect();
                l.sort();
                (an.servers.clone(), l)
            }
            None => (Vec::new(), Vec::new()),
        };
        ui.horizontal(|ui| {
            let all_srv = tr!("heat.all_servers");
            let shown = if self.heat_srv.is_empty() { all_srv.clone() } else { self.heat_srv.clone() };
            ComboBox::from_id_salt("heat_srv").selected_text(shown).width(160.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.heat_srv, String::new(), all_srv);
                for s in &servers {
                    ui.selectable_value(&mut self.heat_srv, s.clone(), s);
                }
            });
            let all_ind = tr!("heat.all_resources");
            let shown = if self.heat_ind.is_empty() { all_ind.clone() } else { self.heat_ind.clone() };
            ComboBox::from_id_salt("heat_ind").selected_text(shown).width(180.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.heat_ind, String::new(), all_ind);
                for l in &labels {
                    ui.selectable_value(&mut self.heat_ind, l.clone(), l);
                }
            });
        });
        let evs: Vec<i64> = match &self.an {
            Some(an) => an
                .events
                .iter()
                .filter(|e| self.heat_srv.is_empty() || e.server == self.heat_srv)
                .filter(|e| self.heat_ind.is_empty() || ind_label(e.key) == self.heat_ind)
                .map(|e| e.start)
                .collect(),
            None => Vec::new(),
        };
        let mut m = [[0usize; 24]; 7];
        for &s in &evs {
            m[wd(s)][dt(s).hour() as usize] += 1;
        }
        const LW: f32 = 40.0;
        const RH: f32 = 22.0;
        const G: f32 = 3.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0 * (RH + G) + 22.0), Sense::hover());
        let p = ui.painter_at(rect);
        let cw = (rect.width() - LW) / 24.0;
        for (d, row) in m.iter().enumerate() {
            let y = rect.top() + d as f32 * (RH + G);
            p.text(pos2(rect.left(), y + RH / 2.0), Align2::LEFT_CENTER, i18n::day_cap(d), fid_cond(12.0), pal.text2);
            for (h, &n) in row.iter().enumerate() {
                let x0 = rect.left() + LW + h as f32 * cw;
                let r = Rect::from_min_max(pos2(x0, y), pos2(x0 + cw - 2.0, y + RH));
                p.rect_filled(r, 2, pal.heat[n.min(3)]);
                if n > 0 {
                    p.text(r.center(), Align2::CENTER_CENTER, n.to_string(), fid_bold(11.0), if n == 1 { pal.ink } else { pal.surface });
                }
            }
        }
        for h in (0..24).step_by(3) {
            p.text(
                pos2(rect.left() + LW + h as f32 * cw, rect.top() + 7.0 * (RH + G) + 10.0),
                Align2::LEFT_CENTER,
                format!("{h:02}"),
                fid_cond(12.0),
                pal.muted,
            );
        }
        if let Some(pos) = resp.hover_pos() {
            let d = ((pos.y - rect.top()) / (RH + G)).floor();
            let h = ((pos.x - rect.left() - LW) / cw).floor();
            if (0.0..7.0).contains(&d) && (0.0..24.0).contains(&h) {
                let n = m[d as usize][h as usize];
                resp.on_hover_text(tr!("heat.tip", day = i18n::day_cap(d as usize), hour = format!("{:02}:00", h as usize), n = i18n::count("event", n)));
            }
        }
        let note = if self.an.is_none() {
            tr!("heat.empty")
        } else if evs.is_empty() {
            tr!("heat.none")
        } else {
            let r = analyse_recurrence(&evs);
            let h = r.hour_start;
            let mut s = if r.recurring_hour {
                tr!(
                    "heat.recurring",
                    k = r.hour_count,
                    n = r.n,
                    from = format!("{h:02}:00"),
                    to = format!("{:02}:00", (h + 3) % 24),
                    days = r.days
                )
            } else if r.n >= 3 {
                tr!(
                    "heat.not_fixed",
                    n = r.n,
                    from = format!("{h:02}:00"),
                    to = format!("{:02}:00", (h + 3) % 24),
                    pct = format!("{:.0}", r.hour_frac * 100.0)
                )
            } else {
                tr!("heat.too_few")
            };
            if r.periodic {
                s += &format!(" {}", tr!("heat.periodic", period = fmt_period(r.period_h)));
            }
            if r.n >= 5 && r.wd_share >= 0.4 {
                s += &format!(" {}", tr!("heat.weekday", pct = format!("{:.0}", r.wd_share * 100.0), day = i18n::day_long(r.top_wd)));
            }
            s
        };
        Frame::new().fill(pal.soft).corner_radius(8).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(txt(note, 13.0, pal.ink2));
        });
    }

    fn precursor_table(&self, ui: &mut Ui) {
        let pal = &self.pal;
        ui.horizontal(|ui| {
            ui.label(txt_b(tr!("prec.title"), 15.0, pal.ink));
            if let Some(an) = &self.an {
                ui.label(txt(
                    tr!("prec.subtitle", n = an.lookback),
                    13.0,
                    pal.muted,
                ));
            }
        });
        let Some(an) = &self.an else {
            ui.label(txt(tr!("prec.empty"), 13.0, pal.text2));
            return;
        };
        let mut groups: Vec<&((String, &'static str), Vec<crate::analysis::AggRow>)> = an.aggd.iter().collect();
        groups.sort_by(|a, b| (ind_label(a.0.1), &a.0.0).cmp(&(ind_label(b.0.1), &b.0.0)));
        egui::Grid::new("prec").num_columns(7).striped(true).spacing(vec2(18.0, 6.0)).show(ui, |ui| {
            for h in ["event", "server", "events", "signal", "trend", "present", "lead"] {
                ui.label(txt_b(tr!(&format!("prec.col.{h}")), 12.0, pal.text2));
            }
            ui.end_row();
            for ((s, k), rows) in groups {
                let n = an.rec[&(s.clone(), *k)].n;
                let top: Vec<_> = rows.iter().filter(|r| r.elev >= 0.4 || r.rise >= 0.4).take(3).collect();
                if top.is_empty() {
                    for v in [ind_label(k), s.clone(), n.to_string(), tr!("prec.none"), tr!("prec.sudden"), "-".into(), "-".into()] {
                        ui.label(txt(v, 13.0, pal.ink));
                    }
                    ui.end_row();
                }
                for r in top {
                    let share = r.elev.max(r.rise);
                    let how = if r.same {
                        tr!("signal.ramp")
                    } else if r.elev >= r.rise {
                        tr!("signal.elevated")
                    } else {
                        tr!("signal.rising")
                    };
                    for v in [
                        ind_label(k),
                        s.clone(),
                        n.to_string(),
                        ind_label(r.prec),
                        how,
                        tr!("fmt.k_of_n", k = (share * r.n as f64).round() as i64, n = r.n),
                        if r.lead.is_nan() { "-".into() } else { fmt_min(r.lead) },
                    ] {
                        ui.label(txt(v, 13.0, pal.ink));
                    }
                    ui.end_row();
                }
            }
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }
}

// --------------------------------------------------------------------------
// Componenti
// --------------------------------------------------------------------------
fn card<R>(ui: &mut Ui, pal: &Pal, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    Frame::new()
        .fill(pal.surface)
        .stroke(Stroke::new(1.0, pal.line))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, add)
}

#[derive(Clone, Copy)]
enum PlotCmd {
    Home,
    Zoom(f64),
}

/// Pulsanti di navigazione dei grafici (in un layout da destra a sinistra).
fn plot_toolbar(ui: &mut Ui, pal: &Pal) -> Option<PlotCmd> {
    let mut cmd = None;
    let small = |t: String| {
        Button::new(txt(t, 12.0, pal.text2))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, pal.line2))
            .corner_radius(6)
            .min_size(vec2(0.0, 26.0))
    };
    if ui.add(small(tr!("tb.zoom_out"))).on_hover_text(tr!("tb.zoom_out_tip_view")).clicked() {
        cmd = Some(PlotCmd::Zoom(0.5));
    }
    if ui.add(small(tr!("tb.zoom_in"))).on_hover_text(tr!("tb.zoom_in_tip_view")).clicked() {
        cmd = Some(PlotCmd::Zoom(2.0));
    }
    if ui.add(small(tr!("tb.full_view"))).on_hover_text(tr!("tb.full_view_tip")).clicked() {
        cmd = Some(PlotCmd::Home);
    }
    cmd
}

#[derive(Clone, Copy)]
enum PCmd {
    Back,
    ZoomIn,
    ZoomOut,
    Reset,
}

/// Pulsanti del periodo sui grafici (in un layout da destra a sinistra).
fn period_toolbar(ui: &mut Ui, pal: &Pal, can_back: bool, zoomed: bool) -> Option<PCmd> {
    let mut cmd = None;
    let small = |t: String, strong: bool| {
        Button::new(if strong { txt_b(t, 12.0, pal.ink) } else { txt(t, 12.0, pal.text2) })
            .fill(if strong { pal.soft } else { Color32::TRANSPARENT })
            .stroke(Stroke::new(1.0, if strong { pal.axis } else { pal.line2 }))
            .corner_radius(6)
            .min_size(vec2(0.0, 26.0))
    };
    if ui
        .add_enabled(zoomed, small(tr!("tb.whole_period"), false))
        .on_hover_text(tr!("tb.whole_period_tip"))
        .clicked()
    {
        cmd = Some(PCmd::Reset);
    }
    if ui.add(small(tr!("tb.zoom_out"), false)).on_hover_text(tr!("tb.zoom_out_tip")).clicked() {
        cmd = Some(PCmd::ZoomOut);
    }
    if ui.add(small(tr!("tb.zoom_in"), false)).on_hover_text(tr!("tb.zoom_in_tip")).clicked() {
        cmd = Some(PCmd::ZoomIn);
    }
    if can_back && ui.add(small(tr!("tb.back"), true)).on_hover_text(tr!("tb.back_tip")).clicked() {
        cmd = Some(PCmd::Back);
    }
    cmd
}

/// Grafico con l'asse dei tempi bloccato sul periodo: niente trascinamento, zoom o doppio clic.
fn locked_plot(p: Plot<'_>) -> Plot<'_> {
    p.allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .allow_double_click_reset(false)
}

/// Linea del primo clic e intervallo in anteprima fino al puntatore.
fn draw_pick(pu: &mut egui_plot::PlotUi<'_>, pal: &Pal, pick: Option<i64>, hover: Option<f64>) {
    let Some(a) = pick else { return };
    let a = a as f64;
    if let Some(h) = hover {
        pu.span(Span::new("", a.min(h)..=a.max(h)).fill(alpha(pal.ink, 0.10)).border_width(0.0));
        pu.vline(VLine::new("", h).color(alpha(pal.ink, 0.6)).width(1.0).style(LineStyle::dashed_dense()));
    }
    pu.vline(VLine::new("", a).color(pal.ink).width(1.6));
}

/// Clic, posizione del puntatore e scorrimento orizzontale letti dai grafici in un fotogramma.
#[derive(Default)]
struct PlotNav {
    click: Option<f64>,
    hover: Option<f64>,
    /// spostamento richiesto in secondi
    pan: f64,
}

impl PlotNav {
    fn read(&mut self, ui: &Ui, r: &egui_plot::PlotResponse<()>, span: i64) {
        let resp = &r.response;
        if let Some(pos) = resp.hover_pos() {
            self.hover = Some(r.transform.value_from_position(pos).x);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            let (d, shift) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.shift));
            let dx = if d.x != 0.0 { d.x } else if shift { d.y } else { 0.0 };
            let w = r.transform.frame().width().max(1.0);
            self.pan -= dx as f64 / w as f64 * span as f64;
        }
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                self.click = Some(r.transform.value_from_position(pos).x);
            }
        }
    }
}

/// Campo di testo con bordo visibile in entrambi i temi.
fn field<'t>(pal: &Pal, text: &'t mut String) -> TextEdit<'t> {
    TextEdit::singleline(text)
        .frame(Frame::new().fill(pal.surface).stroke(Stroke::new(1.0, pal.line2)).corner_radius(6).inner_margin(Margin::symmetric(7, 4)))
}

fn primary_btn<'a>(pal: &Pal, text: &'a str) -> Button<'a> {
    Button::new(txt_b(text, 13.0, pal.on_primary)).fill(pal.primary).stroke(Stroke::NONE).corner_radius(6).min_size(vec2(0.0, 32.0))
}

fn ghost_btn<'a>(pal: &Pal, text: &'a str) -> Button<'a> {
    Button::new(txt(text, 13.0, pal.text2))
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::new(1.0, pal.line2))
        .corner_radius(6)
        .min_size(vec2(0.0, 30.0))
}

fn pill<'a>(pal: &Pal, text: &str, on: bool, colors: Option<(Color32, Color32)>) -> Button<'a> {
    let (bg, ink) = colors.unwrap_or((pal.primary, pal.on_primary));
    let (fill, color, border) = if on { (bg, ink, bg) } else { (pal.surface, pal.ink2, pal.line2) };
    Button::new(txt(text.to_string(), 12.0, color)).fill(fill).stroke(Stroke::new(1.0, border)).corner_radius(14).min_size(vec2(0.0, 28.0))
}

fn empty(ui: &mut Ui, pal: &Pal, text: &str) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(520.0);
        ui.label(txt(text, 14.0, pal.text2));
    });
}

fn pad_label(ui: &mut Ui, pal: &Pal, text: &str) {
    Frame::new().inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
        ui.label(txt(text, 13.0, pal.text2));
    });
}

fn legend_ui(ui: &mut Ui, pal: &Pal) {
    let (rect, _) = ui.allocate_exact_size(vec2(380.0, 18.0), Sense::hover());
    let p = ui.painter_at(rect);
    let y = rect.center().y;
    let r0 = p.text(pos2(rect.left(), y), Align2::LEFT_CENTER, tr!("legend.load"), fid(12.0), pal.muted);
    let mut x = r0.right() + 10.0;
    for c in pal.levels {
        p.rect_filled(Rect::from_min_size(pos2(x, y - 6.0), vec2(16.0, 12.0)), 2, c);
        x += 18.0;
    }
    let r1 = p.text(pos2(x + 4.0, y), Align2::LEFT_CENTER, tr!("legend.over"), fid(12.0), pal.muted);
    x = r1.right() + 14.0;
    p.rect_filled(Rect::from_min_size(pos2(x, y - 8.0), vec2(3.0, 16.0)), 0, pal.crit_dark);
    p.text(pos2(x + 8.0, y), Align2::LEFT_CENTER, tr!("legend.event"), fid(12.0), pal.muted);
}

fn subtitle(st: &Store, bounds: Option<(i64, i64)>) -> String {
    let Some((a, b)) = bounds else { return tr!("header.no_files") };
    let (da, db) = (dt(a), dt(b));
    let left = if da.year() == db.year() {
        tr!("date.day_month", day = da.day(), month = i18n::month_short(da.month0() as usize))
    } else {
        tr!("date.day_month_year", day = da.day(), month = i18n::month_short(da.month0() as usize), year = da.year())
    };
    tr!(
        "header.subtitle",
        servers = i18n::count("server", st.data.len()),
        files = i18n::count("nmon_file", st.loaded.len()),
        from = left,
        to = tr!("date.day_month_year", day = db.day(), month = i18n::month_short(db.month0() as usize), year = db.year())
    )
}

fn data_bounds(st: &Store) -> Option<(i64, i64)> {
    let mut lo: Option<i64> = None;
    let mut hi: Option<i64> = None;
    for res in st.data.values() {
        for t in res.values() {
            if let (Some(a), Some(b)) = (t.tmin(), t.tmax()) {
                lo = Some(lo.map_or(a, |x| x.min(a)));
                hi = Some(hi.map_or(b, |x| x.max(b)));
            }
        }
    }
    Some((lo?, hi?))
}

fn save_png(path: &Path, img: &egui::ColorImage) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), img.size[0] as u32, img.size[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
    w.write_image_data(&bytes).map_err(|e| e.to_string())
}

pub fn collect_nmon(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_nmon(&p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nmon")) {
            out.push(p);
        }
    }
}

/// Durata breve in parole: «5 min», «2 ore», «3 giorni».
fn fmt_dur(secs: i64) -> String {
    if secs < 3600 {
        tr!("period.n_min", n = secs / 60)
    } else {
        fmt_hours(secs as f64 / 3600.0)
    }
}

/// Se i campioni sono troppo fitti per lo schermo tiene il massimo per intervallo.
fn downsample(t: &[i64], v: &[f64], t0: i64, span: f64) -> Vec<[f64; 2]> {
    if t.len() <= 4000 || span <= 0.0 {
        return t.iter().zip(v).filter(|(_, y)| !y.is_nan()).map(|(x, y)| [*x as f64, *y]).collect();
    }
    let w = (span / 2000.0).max(60.0) as i64;
    let mut out: Vec<[f64; 2]> = Vec::new();
    let mut cur: Option<(i64, f64)> = None;
    for (x, y) in t.iter().zip(v) {
        if y.is_nan() {
            continue;
        }
        let b = (x - t0).div_euclid(w);
        match &mut cur {
            Some((cb, m)) if *cb == b => *m = m.max(*y),
            _ => {
                if let Some((cb, m)) = cur {
                    out.push([(t0 + cb * w) as f64, m]);
                }
                cur = Some((b, *y));
            }
        }
    }
    if let Some((cb, m)) = cur {
        out.push([(t0 + cb * w) as f64, m]);
    }
    out
}

/// Spezza la linea dove mancano dati (pausa più lunga di 3 passi tipici).
fn break_gaps(pts: Vec<[f64; 2]>) -> Vec<Vec<[f64; 2]>> {
    if pts.len() < 3 {
        return vec![pts];
    }
    let mut d: Vec<f64> = pts.windows(2).map(|w| w[1][0] - w[0][0]).collect();
    d.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let step = d[d.len() / 2];
    let mut out = vec![Vec::new()];
    for (i, p) in pts.iter().enumerate() {
        if i > 0 && p[0] - pts[i - 1][0] > step * 3.0 {
            out.push(Vec::new());
        }
        out.last_mut().unwrap().push(*p);
    }
    out
}

fn time_spacer(input: GridInput) -> Vec<GridMark> {
    let (a, b) = input.bounds;
    let span = b - a;
    let steps = [
        60.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0, 10800.0, 21600.0, 43200.0, 86400.0, 172800.0, 604800.0,
        1209600.0, 2592000.0, 7776000.0,
    ];
    let step = steps.iter().copied().find(|s| span / s <= 9.0).unwrap_or(7776000.0);
    let mut out = Vec::new();
    let mut t = (a / step).ceil() * step;
    while t <= b {
        out.push(GridMark { value: t, step_size: step });
        t += step;
    }
    out
}

fn axis_fmt(mark: GridMark, range: &RangeInclusive<f64>) -> String {
    let span = (range.end() - range.start()) / 86400.0;
    let t = mark.value as i64;
    let d = dt(t);
    if span > 120.0 {
        if d.day() == 1 {
            tr!("date.month_year", month = i18n::month_short(d.month0() as usize), year = d.year())
        } else {
            tr!("date.day_month", day = d.day(), month = i18n::month_short(d.month0() as usize))
        }
    } else if span > 6.0 {
        tr!("date.day_month", day = d.day(), month = i18n::month_short(d.month0() as usize))
    } else if d.hour() == 0 && d.minute() == 0 {
        tr!("date.wd_day", wd = i18n::day_short(wd(t)), day = d.day())
    } else {
        d.format("%H:%M").to_string()
    }
}
