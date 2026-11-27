//! nmonScope: visualizzazione e analisi predittiva di file nmon (multi-server).
//!
//! Avvio:     cargo run --release
//! Controllo: cargo run --release -- --check file1.nmon file2.nmon …
//!            (stampa un riepilogo dell'analisi, utile per confrontarla con la versione Python)

// Su Windows niente finestra di console accanto all'interfaccia (solo nella build di rilascio).
// il nome dell'eseguibile è «nmonScope»
#![allow(non_snake_case)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod analysis;
mod app;
mod data;
mod icon;
mod theme;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use rayon::prelude::*;

use crate::data::{Procs, Table};

/// Dati caricati, per server.
#[derive(Default)]
pub struct Store {
    pub data: BTreeMap<String, BTreeMap<String, Table>>,
    pub procs: HashMap<String, Procs>,
    pub loaded: Vec<(PathBuf, String)>,
}

impl Store {
    /// Legge i file in parallelo e li unisce nell'ordine dato (a parità di istante vince l'ultimo).
    /// Lavora a blocchi, così la memoria non deve contenere tutti i file letti insieme.
    pub fn load(&mut self, paths: &[PathBuf], progress: &(dyn Fn(usize) + Sync)) -> (Vec<String>, Vec<String>) {
        let done = std::sync::atomic::AtomicUsize::new(0);
        let (mut touched, mut errors) = (Vec::new(), Vec::new());
        for chunk in paths.chunks(96) {
            let (t, e) = self.load_chunk(chunk, &done, progress);
            for h in t {
                if !touched.contains(&h) {
                    touched.push(h);
                }
            }
            errors.extend(e);
        }
        (touched, errors)
    }

    fn load_chunk(
        &mut self,
        paths: &[PathBuf],
        done: &std::sync::atomic::AtomicUsize,
        progress: &(dyn Fn(usize) + Sync),
    ) -> (Vec<String>, Vec<String>) {
        let parsed: Vec<_> = paths
            .par_iter()
            .map(|p| {
                let r = data::parse_nmon(p);
                progress(done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1);
                (p.clone(), r)
            })
            .collect();
        let mut errors = Vec::new();
        let mut touched: Vec<String> = Vec::new();
        let mut fresh: BTreeMap<String, BTreeMap<String, Vec<Table>>> = BTreeMap::new();
        let mut fresh_procs: BTreeMap<String, Vec<Procs>> = BTreeMap::new();
        for (path, r) in parsed {
            if self.loaded.iter().any(|(p, _)| *p == path) {
                continue;
            }
            match r {
                Ok(p) if !p.res.is_empty() => {
                    let slot = fresh.entry(p.host.clone()).or_default();
                    for (k, tab) in p.res {
                        slot.entry(k).or_default().push(tab);
                    }
                    if let Some(pr) = p.procs {
                        fresh_procs.entry(p.host.clone()).or_default().push(pr);
                    }
                    if !touched.contains(&p.host) {
                        touched.push(p.host.clone());
                    }
                    self.loaded.push((path, p.host));
                }
                Ok(_) => errors.push(tr!("errors.no_nmon_data", file = name_of(&path))),
                Err(e) => errors.push(format!("{}: {e}", name_of(&path))),
            }
        }
        for (host, parts) in fresh_procs {
            let mut all: Vec<Procs> = self.procs.remove(&host).into_iter().collect();
            all.extend(parts);
            self.procs.insert(host, Procs::merge_all(all));
        }
        for (host, res) in fresh {
            let store = self.data.entry(host).or_default();
            for (k, tabs) in res {
                let mut all: Vec<&Table> = Vec::new();
                if let Some(old) = store.get(&k) {
                    all.push(old);
                }
                all.extend(tabs.iter());
                let merged = data::merge_many(&all);
                store.insert(k, merged);
            }
        }
        (touched, errors)
    }
}

pub fn name_of(p: &std::path::Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

fn check(paths: Vec<PathBuf>) {
    let t = std::time::Instant::now();
    let mut st = Store::default();
    let (_, errors) = st.load(&paths, &|_| {});
    println!("parse {:.2}s, errori {}", t.elapsed().as_secs_f64(), errors.len());
    let inds: HashMap<String, analysis::Ind> =
        st.data.iter().filter_map(|(s, r)| analysis::build_indicators(r).map(|i| (s.clone(), i))).collect();
    let servers: Vec<String> = st.data.keys().cloned().collect();
    let t = std::time::Instant::now();
    let an = analysis::run_analysis(&inds, &servers, None, None, &analysis::default_cfg(), 30, 5, 10);
    println!("analysis {:.3}s events {}", t.elapsed().as_secs_f64(), an.events.len());
    let mut sev: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &an.events {
        *sev.entry(e.sev.label()).or_default() += 1;
    }
    println!("sev {sev:?}");
    for s in &an.servers {
        println!("thr {s} {:?}", an.thr[s].iter().map(|(k, v)| format!("{k}={v:.3}")).collect::<Vec<_>>());
    }
    for e in an.events.iter().take(6) {
        println!(
            "ev {} {} {} dur={}m peak={:.2} sev={} pre={:?}",
            e.server,
            e.key,
            data::fmt_input(e.start),
            e.dur / 60,
            e.peak,
            e.sev.label(),
            e.pre.as_ref().map(|p| p.iter().filter(|x| x.elevated || x.rising).map(|x| x.key).collect::<Vec<_>>())
        );
    }
    if let Ok(path) = std::env::var("NMON_EVENTS") {
        let lines: Vec<String> = an
            .events
            .iter()
            .map(|e| format!("{},{},{},{},{:.3},{}", e.server, e.key, data::dt(e.start).format("%Y%m%d%H%M"), e.dur, e.peak, e.sev.label()))
            .collect();
        let _ = std::fs::write(path, lines.join("\n") + "\n");
    }
    println!("aggd {}", an.aggd.len());
    for ((s, k), rows) in an.aggd.iter().take(4) {
        let r: Vec<String> = rows.iter().take(3).map(|r| format!("{}:{:.2}/{:.2}/{:.1}", r.prec, r.elev, r.rise, r.lead)).collect();
        println!("agg {s} {k} {r:?}");
    }
    for s in &an.servers {
        let fc = analysis::build_forecast(&an, s);
        println!("fc {s} ndays={} eta={:?} warn={:?} nxt={}", fc.ndays, fc.eta, fc.warn, fc.nxt.len());
    }
    for (s, p) in &st.procs {
        let rows = analysis::process_summary(s, p, None, None, analysis::Group::Cmd, analysis::Metric::Cpu);
        println!("procs {s} {} top={:?}", rows.len(), rows.iter().take(3).map(|r| (&r.key, (r.avg * 100.0).round() / 100.0)).collect::<Vec<_>>());
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--check") {
        // su Windows l'eseguibile non ha console: usa quella del terminale da cui è stato lanciato
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS);
        }
        let mut files = Vec::new();
        for a in &args[2..] {
            let p = PathBuf::from(a);
            if p.is_dir() {
                app::collect_nmon(&p, &mut files);
            } else {
                files.push(p);
            }
        }
        files.sort();
        check(files);
        return Ok(());
    }
    // nmonScope [--screenshot out.png] [--view andamento|processi|analisi] [--dark] [--event] [--detail] [--then-hours N] [--zoom] [file o cartelle…]
    let mut shot: Option<app::Shot> = None;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut lang_arg: Option<String> = None;
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--screenshot" => shot.get_or_insert_with(Default::default).path = it.next().map(PathBuf::from).unwrap_or_default(),
            "--view" => shot.get_or_insert_with(Default::default).view = it.next().cloned().unwrap_or_default(),
            "--dark" => shot.get_or_insert_with(Default::default).dark = true,
            "--event" => shot.get_or_insert_with(Default::default).event = true,
            "--detail" => shot.get_or_insert_with(Default::default).detail = true,
            "--zoom" => shot.get_or_insert_with(Default::default).zoom = true,
            "--lang" => lang_arg = it.next().cloned(),
            "--then-hours" => {
                shot.get_or_insert_with(Default::default).then_hours = it.next().and_then(|x| x.parse().ok())
            }
            other => {
                let p = PathBuf::from(other);
                if p.is_dir() {
                    app::collect_nmon(&p, &mut files);
                } else {
                    files.push(p);
                }
            }
        }
    }
    files.sort();
    let shot = shot.filter(|s| !s.path.as_os_str().is_empty());
    i18n::init();
    if let Some(code) = lang_arg {
        i18n::set(&code);
    }
    let mut viewport = eframe::egui::ViewportBuilder::default();
    if let Some(ic) = icon::window_icon() {
        viewport = viewport.with_icon(ic);
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_title("nmonScope")
            .with_app_id("nmonScope")
            .with_inner_size([1520.0, 960.0])
            .with_min_inner_size([1180.0, 720.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("nmonScope", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, files, shot)))))
}
