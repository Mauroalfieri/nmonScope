//! Motore di analisi: indicatori sintetici, criticità, segnali premonitori, ricorrenze, previsione.
//! Stessi risultati della versione Python da cui deriva.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{Datelike, Timelike};

use crate::data::{dt, Procs, Table};

/// key, etichetta, unità, soglia di default, percentile (true) o valore assoluto (false)
pub const INDICATORS: [(&str, &str, &str, f64, bool); 7] = [
    ("cpu_busy", "CPU occupata", "%", 85.0, false),
    ("cpu_wait", "CPU I/O wait", "%", 30.0, false),
    ("mem_used", "Memoria usata", "%", 90.0, false),
    ("swap_used", "Swap usato", "%", 30.0, false),
    ("disk_busy", "Disco più occupato", "%", 80.0, false),
    ("fs_used", "Filesystem più pieno", "%", 90.0, false),
    ("net_total", "Rete totale", "KB/s", 99.0, true),
];
pub const Z_ELEV: f64 = 1.0;
pub const Z_RISE: f64 = 0.75;

/// Nome dell'indicatore nella lingua dell'interfaccia.
pub fn ind_label(k: &str) -> String {
    crate::i18n::t(&format!("ind.{k}"))
}

pub fn ind_unit(k: &str) -> &'static str {
    INDICATORS.iter().find(|x| x.0 == k).map_or("", |x| x.2)
}

// --------------------------------------------------------------------------
// statistica di base (NaN = dato mancante)
// --------------------------------------------------------------------------
pub fn mean(v: &[f64]) -> f64 {
    let (s, n) = v.iter().filter(|x| !x.is_nan()).fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
    if n == 0 { f64::NAN } else { s / n as f64 }
}

/// Deviazione standard campionaria (ddof=1), NaN con meno di 2 valori.
pub fn std(v: &[f64]) -> f64 {
    let xs: Vec<f64> = v.iter().copied().filter(|x| !x.is_nan()).collect();
    if xs.len() < 2 {
        return f64::NAN;
    }
    let m = xs.iter().sum::<f64>() / xs.len() as f64;
    (xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (xs.len() - 1) as f64).sqrt()
}

pub fn max_nan(v: &[f64]) -> f64 {
    v.iter().copied().filter(|x| !x.is_nan()).fold(f64::NAN, |a, b| if a.is_nan() || b > a { b } else { a })
}

pub fn percentile(v: &[f64], q: f64) -> f64 {
    let mut xs: Vec<f64> = v.iter().copied().filter(|x| !x.is_nan()).collect();
    if xs.is_empty() {
        return f64::NAN;
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pos = q.clamp(0.0, 100.0) / 100.0 * (xs.len() - 1) as f64;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    xs[lo] + (xs[hi] - xs[lo]) * (pos - lo as f64)
}

pub fn median(v: &[f64]) -> f64 {
    percentile(v, 50.0)
}

/// Pendenza della retta dei minimi quadrati.
fn slope(x: &[f64], y: &[f64]) -> f64 {
    let n = x.len() as f64;
    let mx = x.iter().sum::<f64>() / n;
    let my = y.iter().sum::<f64>() / n;
    let sxy: f64 = x.iter().zip(y).map(|(a, b)| (a - mx) * (b - my)).sum();
    let sxx: f64 = x.iter().map(|a| (a - mx).powi(2)).sum();
    if sxx <= 0.0 { 0.0 } else { sxy / sxx }
}

// --------------------------------------------------------------------------
// Indicatori sintetici
// --------------------------------------------------------------------------
/// Indicatori allineati su un indice temporale comune. `v[i]` è la serie di `keys[i]`.
#[derive(Clone, Default, Debug)]
pub struct Ind {
    pub t: Vec<i64>,
    pub keys: Vec<&'static str>,
    pub v: Vec<Vec<f64>>,
}

impl Ind {
    pub fn get(&self, k: &str) -> Option<&[f64]> {
        self.keys.iter().position(|x| *x == k).map(|i| self.v[i].as_slice())
    }

    pub fn range(&self, t0: Option<i64>, t1: Option<i64>) -> (usize, usize) {
        let a = t0.map_or(0, |x| self.t.partition_point(|&t| t < x));
        let b = t1.map_or(self.t.len(), |x| self.t.partition_point(|&t| t <= x));
        (a, b.max(a))
    }

    pub fn slice(&self, t0: Option<i64>, t1: Option<i64>) -> Ind {
        let (a, b) = self.range(t0, t1);
        Ind { t: self.t[a..b].to_vec(), keys: self.keys.clone(), v: self.v.iter().map(|c| c[a..b].to_vec()).collect() }
    }
}

pub fn build_indicators(res: &BTreeMap<String, Table>) -> Option<Ind> {
    let mut out: Vec<(&'static str, Vec<i64>, Vec<f64>)> = Vec::new();
    let col = |tab: &Table, i: usize| tab.v[i].clone();
    if let Some(cpu) = res.get("CPU_ALL") {
        if let Some(i) = cpu.find_col_starts("idle") {
            out.push(("cpu_busy", cpu.t.clone(), col(cpu, i).iter().map(|x| 100.0 - x).collect()));
        } else if let (Some(u), Some(s)) = (cpu.find_col_starts("user"), cpu.find_col_starts("sys")) {
            let v = cpu.v[u].iter().zip(&cpu.v[s]).map(|(a, b)| a + b).collect();
            out.push(("cpu_busy", cpu.t.clone(), v));
        }
        if let Some(w) = cpu.find_col_starts("wait") {
            out.push(("cpu_wait", cpu.t.clone(), col(cpu, w)));
        }
    }
    let mut has_mem = false;
    if let Some(mem) = res.get("MEM") {
        if let (Some(tot), Some(free)) = (mem.find_col("memtotal"), mem.find_col("memfree")) {
            let cached = mem.find_col("cached");
            let buf = mem.find_col("buffers");
            let v = (0..mem.len())
                .map(|r| {
                    let t = mem.v[tot][r];
                    let used = t - mem.v[free][r] - cached.map_or(0.0, |c| mem.v[c][r]) - buf.map_or(0.0, |b| mem.v[b][r]);
                    if t == 0.0 { f64::NAN } else { (used / t * 100.0).clamp(0.0, 100.0) }
                })
                .collect();
            out.push(("mem_used", mem.t.clone(), v));
            has_mem = true;
        }
        if let (Some(st), Some(sf)) = (mem.find_col("swaptotal"), mem.find_col("swapfree")) {
            let v = (0..mem.len())
                .map(|r| {
                    let t = mem.v[st][r];
                    if t == 0.0 { f64::NAN } else { ((t - mem.v[sf][r]) / t * 100.0).clamp(0.0, 100.0) }
                })
                .collect();
            out.push(("swap_used", mem.t.clone(), v));
        }
    }
    if !has_mem {
        if let Some(mn) = res.get("MEMNEW") {
            if let Some(f) = mn.find_col_starts("free%") {
                out.push(("mem_used", mn.t.clone(), mn.v[f].iter().map(|x| 100.0 - x).collect()));
            }
        }
    }
    let row_max = |tab: &Table| -> Vec<f64> {
        (0..tab.len()).map(|r| max_nan(&tab.v.iter().map(|c| c[r]).collect::<Vec<_>>())).collect()
    };
    if let Some(d) = res.get("DISKBUSY") {
        out.push(("disk_busy", d.t.clone(), row_max(d)));
    }
    if let Some(f) = res.get("JFSFILE") {
        out.push(("fs_used", f.t.clone(), row_max(f)));
    }
    if let Some(net) = res.get("NET") {
        let cols: Vec<usize> = net
            .cols
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                let l = c.to_lowercase();
                !l.starts_with("lo-") && l != "lo"
            })
            .map(|(i, _)| i)
            .collect();
        if !cols.is_empty() {
            let v = (0..net.len())
                .map(|r| {
                    let xs: Vec<f64> = cols.iter().map(|&c| net.v[c][r]).filter(|x| !x.is_nan()).collect();
                    if xs.is_empty() { f64::NAN } else { xs.iter().sum() }
                })
                .collect();
            out.push(("net_total", net.t.clone(), v));
        }
    }
    if out.is_empty() {
        return None;
    }
    let times: BTreeSet<i64> = out.iter().flat_map(|(_, t, _)| t.iter().copied()).collect();
    let t: Vec<i64> = times.into_iter().collect();
    let pos: HashMap<i64, usize> = t.iter().enumerate().map(|(i, &x)| (x, i)).collect();
    let mut ind = Ind { t, keys: Vec::new(), v: Vec::new() };
    for (k, ts, vals) in out {
        let mut col = vec![f64::NAN; ind.t.len()];
        for (r, x) in vals.into_iter().enumerate() {
            col[pos[&ts[r]]] = x;
        }
        ind.keys.push(k);
        ind.v.push(col);
    }
    Some(ind)
}

// --------------------------------------------------------------------------
// Criticità
// --------------------------------------------------------------------------
#[derive(Clone, Copy, Debug)]
pub struct ThrCfg {
    pub enabled: bool,
    pub value: f64,
    pub pct: bool,
}

pub type Cfg = Vec<(&'static str, ThrCfg)>;

pub fn default_cfg() -> Cfg {
    INDICATORS.iter().map(|(k, _, _, d, p)| (*k, ThrCfg { enabled: true, value: *d, pct: *p })).collect()
}

/// Soglie effettive (in ordine INDICATORS); le percentuali sono calcolate sui dati.
pub fn resolve_thresholds(ind: &Ind, cfg: &Cfg) -> Vec<(&'static str, f64)> {
    let mut out = Vec::new();
    for (k, c) in cfg {
        if !c.enabled {
            continue;
        }
        let Some(s) = ind.get(k) else { continue };
        if s.iter().all(|x| x.is_nan()) {
            continue;
        }
        let thr = if c.pct { percentile(s, c.value) } else { c.value };
        if thr > 0.0 {
            out.push((*k, thr));
        }
    }
    out
}

pub fn sample_step(t: &[i64]) -> i64 {
    if t.len() < 2 {
        return 60;
    }
    let d: Vec<f64> = t.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let m = median(&d);
    if m > 0.0 { m.round() as i64 } else { 60 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sev {
    Alta,
    Media,
    Bassa,
}

impl Sev {
    /// Nome nella lingua dell'interfaccia.
    pub fn name(self) -> String {
        crate::i18n::t(match self {
            Sev::Alta => "sev.high",
            Sev::Media => "sev.medium",
            Sev::Bassa => "sev.low",
        })
    }

    /// Nome fisso, usato nei file di confronto di --check.
    pub fn label(self) -> &'static str {
        match self {
            Sev::Alta => "Alta",
            Sev::Media => "Media",
            Sev::Bassa => "Bassa",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Pre {
    pub key: &'static str,
    pub z: f64,
    pub rz: f64,
    pub lead: f64,
    pub elevated: bool,
    pub rising: bool,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub server: String,
    pub key: &'static str,
    pub start: i64,
    pub end: i64,
    pub dur: i64,
    pub peak: f64,
    pub thr: f64,
    pub step: i64,
    pub pre: Option<Vec<Pre>>,
    pub sev: Sev,
}

struct RawEv {
    start: i64,
    end: i64,
    dur: i64,
    peak: f64,
}

fn detect_events(t: &[i64], v: &[f64], thr: f64, step: i64, min_dur: i64, gap: i64) -> Vec<RawEv> {
    let above: Vec<bool> = v.iter().map(|x| *x > thr).collect();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < above.len() {
        if above[i] {
            let s = i;
            while i + 1 < above.len() && above[i + 1] {
                i += 1;
            }
            runs.push((s, i));
        }
        i += 1;
    }
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in runs {
        match merged.last_mut() {
            Some(last) if t[s] - t[last.1] <= gap => last.1 = e,
            _ => merged.push((s, e)),
        }
    }
    merged
        .into_iter()
        .filter_map(|(s, e)| {
            let dur = t[e] - t[s] + step;
            if dur < min_dur {
                return None;
            }
            Some(RawEv { start: t[s], end: t[e], dur, peak: max_nan(&v[s..=e]) })
        })
        .collect()
}

pub fn severity(peak: f64, thr: f64, dur_s: i64) -> Sev {
    let ratio = if thr != 0.0 { peak / thr } else { 1.0 };
    let dur = dur_s as f64 / 60.0;
    if dur >= 30.0 && ratio >= 1.1 {
        Sev::Alta
    } else if dur >= 15.0 || ratio >= 1.1 {
        Sev::Media
    } else {
        Sev::Bassa
    }
}

fn event_precursors(
    ind: &Ind,
    thr: &[(&'static str, f64)],
    base: &HashMap<&'static str, (f64, f64)>,
    start: i64,
    lookback_s: i64,
    step: i64,
    lookback_min: f64,
) -> Option<Vec<Pre>> {
    let (a, b) = ind.range(Some(start - lookback_s), Some(start - step));
    if b - a < 3 {
        return None;
    }
    let t0 = ind.t[a];
    let mut out = Vec::new();
    for (k, _) in thr {
        let (mu, sd) = base[k];
        if sd <= 1e-9 {
            continue;
        }
        let s = ind.get(k).unwrap();
        let pts: Vec<(i64, f64)> = (a..b).filter(|&r| !s[r].is_nan()).map(|r| (ind.t[r], s[r])).collect();
        if pts.len() < 3 {
            continue;
        }
        let ys: Vec<f64> = pts.iter().map(|p| p.1).collect();
        let z = (ys.iter().sum::<f64>() / ys.len() as f64 - mu) / sd;
        let xs: Vec<f64> = pts.iter().map(|p| (p.0 - t0) as f64 / 60.0).collect();
        let ptp = xs.iter().cloned().fold(f64::MIN, f64::max) - xs.iter().cloned().fold(f64::MAX, f64::min);
        let sl = if ptp > 0.0 { slope(&xs, &ys) } else { 0.0 };
        let rz = sl * lookback_min / sd;
        let lead = pts.iter().find(|p| p.1 > mu + sd).map_or(f64::NAN, |p| (start - p.0) as f64 / 60.0);
        out.push(Pre { key: k, z, rz, lead, elevated: z > Z_ELEV, rising: rz > Z_RISE });
    }
    Some(out)
}

#[derive(Clone, Debug)]
pub struct Rec {
    pub n: usize,
    pub days: usize,
    pub hour_start: u32,
    pub hour_count: usize,
    pub hour_frac: f64,
    pub recurring_hour: bool,
    pub top_wd: usize,
    pub wd_share: f64,
    pub periodic: bool,
    pub period_h: f64,
    pub cv: f64,
    pub last_start: i64,
}

pub fn analyse_recurrence(starts_in: &[i64]) -> Rec {
    let mut starts = starts_in.to_vec();
    starts.sort();
    let n = starts.len();
    let days = starts.iter().map(|&s| dt(s).date()).collect::<BTreeSet<_>>().len();
    let mut counts = [0usize; 24];
    for &s in &starts {
        counts[dt(s).hour() as usize] += 1;
    }
    let (mut best_c, mut best_h) = (0usize, 0u32);
    for h in 0..24 {
        let c = counts[h] + counts[(h + 1) % 24] + counts[(h + 2) % 24];
        if (c, h as u32) > (best_c, best_h) {
            best_c = c;
            best_h = h as u32;
        }
    }
    let frac = best_c as f64 / n as f64;
    let mut wd = [0usize; 7];
    for &s in &starts {
        wd[dt(s).weekday().num_days_from_monday() as usize] += 1;
    }
    let top_wd = (0..7).fold(0, |b, i| if wd[i] > wd[b] { i } else { b });
    let mut r = Rec {
        n,
        days,
        hour_start: best_h,
        hour_count: best_c,
        hour_frac: frac,
        recurring_hour: n >= 3 && frac >= 0.6 && days >= 3,
        top_wd,
        wd_share: wd[top_wd] as f64 / n as f64,
        periodic: false,
        period_h: f64::NAN,
        cv: f64::NAN,
        last_start: *starts.last().unwrap(),
    };
    if n >= 4 {
        let gaps: Vec<f64> = starts.windows(2).map(|w| (w[1] - w[0]) as f64 / 3600.0).collect();
        let m = gaps.iter().sum::<f64>() / gaps.len() as f64;
        if m > 0.0 {
            let sd = (gaps.iter().map(|g| (g - m).powi(2)).sum::<f64>() / gaps.len() as f64).sqrt();
            r.cv = sd / m;
            r.period_h = median(&gaps);
            r.periodic = r.cv < 0.35;
        }
    }
    r
}

#[derive(Clone, Debug)]
pub struct AggRow {
    pub n: usize,
    pub prec: &'static str,
    pub same: bool,
    pub elev: f64,
    pub rise: f64,
    pub lead: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub servers: Vec<String>,
    pub ind: HashMap<String, Ind>,
    pub step: HashMap<String, i64>,
    pub thr: HashMap<String, Vec<(&'static str, f64)>>,
    pub base: HashMap<String, HashMap<&'static str, (f64, f64)>>,
    pub events: Vec<Event>,
    pub aggd: Vec<((String, &'static str), Vec<AggRow>)>,
    pub rec: HashMap<(String, &'static str), Rec>,
    pub lookback: i64,
}

impl Analysis {
    pub fn thr_of(&self, s: &str, k: &str) -> Option<f64> {
        self.thr.get(s)?.iter().find(|x| x.0 == k).map(|x| x.1)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_analysis(
    inds: &HashMap<String, Ind>,
    servers: &[String],
    t0: Option<i64>,
    t1: Option<i64>,
    cfg: &Cfg,
    lookback_min: i64,
    mindur_min: i64,
    gap_min: i64,
) -> Analysis {
    let mut an = Analysis { lookback: lookback_min, ..Default::default() };
    let lookback_s = lookback_min * 60;
    for s in servers {
        let Some(full) = inds.get(s) else { continue };
        let df = full.slice(t0, t1);
        if df.t.len() < 10 {
            continue;
        }
        let step = sample_step(&df.t);
        let thr = resolve_thresholds(&df, cfg);
        if thr.is_empty() {
            continue;
        }
        let base: HashMap<&'static str, (f64, f64)> = thr
            .iter()
            .map(|(k, _)| {
                let v = df.get(k).unwrap();
                let sd = std(v);
                (*k, (mean(v), if sd.is_nan() { 0.0 } else { sd }))
            })
            .collect();
        for (k, th) in &thr {
            let v = df.get(k).unwrap();
            for r in detect_events(&df.t, v, *th, step, mindur_min * 60, gap_min * 60) {
                let pre = event_precursors(&df, &thr, &base, r.start, lookback_s, step, lookback_min as f64);
                an.events.push(Event {
                    server: s.clone(),
                    key: k,
                    start: r.start,
                    end: r.end,
                    dur: r.dur,
                    peak: r.peak,
                    thr: *th,
                    step,
                    pre,
                    sev: severity(r.peak, *th, r.dur),
                });
            }
        }
        an.servers.push(s.clone());
        an.step.insert(s.clone(), step);
        an.thr.insert(s.clone(), thr);
        an.base.insert(s.clone(), base);
        an.ind.insert(s.clone(), df);
    }
    an.events.sort_by_key(|e| e.start);

    let mut order: Vec<(String, &'static str)> = Vec::new();
    let mut groups: HashMap<(String, &'static str), Vec<usize>> = HashMap::new();
    for (i, e) in an.events.iter().enumerate() {
        let g = (e.server.clone(), e.key);
        if !groups.contains_key(&g) {
            order.push(g.clone());
        }
        groups.entry(g).or_default().push(i);
    }
    for g in order {
        let evs = &groups[&g];
        let (s, k) = (&g.0, g.1);
        let pres: Vec<&Vec<Pre>> = evs.iter().filter_map(|&i| an.events[i].pre.as_ref()).collect();
        let mut rows = Vec::new();
        for (pk, _) in &an.thr[s] {
            let vals: Vec<&Pre> = pres.iter().filter_map(|p| p.iter().find(|x| x.key == *pk)).collect();
            if vals.is_empty() {
                continue;
            }
            let leads: Vec<f64> = vals.iter().map(|v| v.lead).filter(|x| !x.is_nan()).collect();
            let nf = vals.len() as f64;
            rows.push(AggRow {
                n: evs.len(),
                prec: pk,
                same: *pk == k,
                elev: vals.iter().filter(|v| v.elevated).count() as f64 / nf,
                rise: vals.iter().filter(|v| v.rising).count() as f64 / nf,
                lead: if leads.is_empty() { f64::NAN } else { median(&leads) },
            });
        }
        rows.sort_by(|a, b| (-(a.elev + 0.5 * a.rise)).partial_cmp(&-(b.elev + 0.5 * b.rise)).unwrap());
        let starts: Vec<i64> = evs.iter().map(|&i| an.events[i].start).collect();
        an.rec.insert(g.clone(), analyse_recurrence(&starts));
        an.aggd.push((g, rows));
    }
    an
}

// --------------------------------------------------------------------------
// Previsione
// --------------------------------------------------------------------------
#[derive(Clone, Debug)]
pub enum Eta {
    Above,
    Eta { minutes: f64, slope: f64 },
}

#[derive(Clone, Debug)]
pub enum Next {
    Hour { from: i64, to: i64 },
    Period { at: i64 },
}

#[derive(Clone, Debug, Default)]
pub struct Forecast {
    pub t_end: i64,
    pub risk: Vec<(&'static str, [f64; 24])>,
    pub ndays: usize,
    pub eta: Vec<(&'static str, Eta)>,
    pub warn: Vec<(&'static str, usize, usize)>,
    pub nxt: Vec<(&'static str, Next)>,
}

/// Probabilità empirica, per ora del giorno, di superare la soglia (frazione di giorni).
fn hourly_risk(t: &[i64], v: &[f64], thr: f64) -> ([f64; 24], [usize; 24]) {
    let mut groups: BTreeMap<(i64, u32), bool> = BTreeMap::new();
    for (i, x) in v.iter().enumerate() {
        if x.is_nan() {
            continue;
        }
        let d = dt(t[i]);
        let e = groups.entry((t[i].div_euclid(86400), d.hour())).or_insert(false);
        *e |= *x > thr;
    }
    let mut hit = [0usize; 24];
    let mut n = [0usize; 24];
    for ((_, h), any) in groups {
        n[h as usize] += 1;
        if any {
            hit[h as usize] += 1;
        }
    }
    let mut p = [0.0; 24];
    for h in 0..24 {
        if n[h] > 0 {
            p[h] = hit[h] as f64 / n[h] as f64;
        }
    }
    (p, n)
}

fn trend_eta(t: &[i64], v: &[f64], thr: f64, window_min: i64) -> Option<Eta> {
    let pts: Vec<(i64, f64)> = t.iter().zip(v).filter(|(_, x)| !x.is_nan()).map(|(a, b)| (*a, *b)).collect();
    if pts.len() < 5 {
        return None;
    }
    let last_t = pts.last().unwrap().0;
    let w: Vec<&(i64, f64)> = pts.iter().filter(|p| p.0 >= last_t - window_min * 60).collect();
    if w.len() < 5 {
        return None;
    }
    let xs: Vec<f64> = w.iter().map(|p| (p.0 - w[0].0) as f64 / 60.0).collect();
    if xs.last().unwrap() - xs[0] <= 0.0 {
        return None;
    }
    let ys: Vec<f64> = w.iter().map(|p| p.1).collect();
    let sl = slope(&xs, &ys);
    let last = *ys.last().unwrap();
    if last >= thr {
        return Some(Eta::Above);
    }
    if sl <= 1e-9 {
        return None; // pendenza nulla o rumore numerico
    }
    Some(Eta::Eta { minutes: (thr - last) / sl, slope: sl })
}

pub fn build_forecast(an: &Analysis, s: &str) -> Forecast {
    let df = &an.ind[s];
    let thr = &an.thr[s];
    let base = &an.base[s];
    let lb = an.lookback;
    let t_end = *df.t.last().unwrap();
    let mut fc = Forecast { t_end, ..Default::default() };
    for (k, th) in thr {
        let v = df.get(k).unwrap();
        let (p, n) = hourly_risk(&df.t, v, *th);
        fc.risk.push((k, p));
        fc.ndays = fc.ndays.max(*n.iter().max().unwrap_or(&0));
        if let Some(e) = trend_eta(&df.t, v, *th, lb.max(30)) {
            fc.eta.push((k, e));
        }
    }
    let (wa, wb) = df.range(Some(t_end - lb * 60), None);
    for ((srv, k), rows) in &an.aggd {
        if srv != s {
            continue;
        }
        let mut cur = Vec::new();
        for r in rows.iter().filter(|r| !r.same && r.elev >= 0.5) {
            let (mu, sd) = base[r.prec];
            let w = &df.get(r.prec).unwrap()[wa..wb];
            if sd > 1e-9 && w.iter().any(|x| !x.is_nan()) {
                cur.push((mean(w) - mu) / sd > Z_ELEV);
            }
        }
        let rec = &an.rec[&(srv.clone(), *k)];
        if !cur.is_empty() && cur.iter().filter(|x| **x).count() as f64 / cur.len() as f64 >= 0.5 && rec.n >= 2 {
            fc.warn.push((k, cur.iter().filter(|x| **x).count(), cur.len()));
        }
        if rec.recurring_hour {
            let mut cand = t_end.div_euclid(86400) * 86400 + rec.hour_start as i64 * 3600;
            if cand + 3 * 3600 <= t_end {
                cand += 86400;
            }
            fc.nxt.push((k, Next::Hour { from: cand, to: cand + 3 * 3600 }));
        }
        if rec.periodic && !rec.period_h.is_nan() {
            let per = (rec.period_h * 3600.0) as i64;
            let mut nxt = rec.last_start + per;
            while nxt < t_end && per > 0 {
                nxt += per;
            }
            fc.nxt.push((k, Next::Period { at: nxt }));
        }
    }
    fc
}

/// Indicatori oltre soglia per più di metà del tempo: condizione cronica, non un picco.
pub fn chronic_keys(ind: &Ind, thr: &[(&'static str, f64)]) -> Vec<&'static str> {
    thr.iter()
        .filter(|(k, th)| {
            let Some(v) = ind.get(k) else { return false };
            let xs: Vec<f64> = v.iter().copied().filter(|x| !x.is_nan()).collect();
            !xs.is_empty() && xs.iter().filter(|x| **x > *th).count() as f64 / xs.len() as f64 > 0.5
        })
        .map(|(k, _)| *k)
        .collect()
}

/// Per ogni ora (da `t0`, `nh` ore): massimo, fra gli indicatori, del rapporto valore / soglia.
/// Carico massimo rispetto alla soglia in `n` blocchi di `step` secondi a partire da `t0`.
pub fn binned_stress(ind: &Ind, thr: &[(&'static str, f64)], t0: i64, step: i64, n: usize) -> Vec<f32> {
    let mut out = vec![f32::NAN; n];
    let (a, b) = ind.range(Some(t0), Some(t0 + step * n as i64 - 1));
    for (k, th) in thr {
        let Some(v) = ind.get(k) else { continue };
        for i in a..b {
            let x = v[i];
            if x.is_nan() {
                continue;
            }
            let h = (ind.t[i] - t0).div_euclid(step);
            if h < 0 || h as usize >= n {
                continue;
            }
            let r = (x / th) as f32;
            let o = &mut out[h as usize];
            if o.is_nan() || r > *o {
                *o = r;
            }
        }
    }
    out
}

// --------------------------------------------------------------------------
// Processi
// --------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Pid,
    Cmd,
    Args,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    Cpu,
    Usr,
    Sys,
}

fn metric_of(r: &crate::data::ProcRec, m: Metric) -> f64 {
    match m {
        Metric::Cpu => r.cpu,
        Metric::Usr => r.usr,
        Metric::Sys => r.sys,
    }
}

fn key_of(p: &Procs, r: &crate::data::ProcRec, g: Group) -> (String, String, String) {
    let info = p.args.get(&(r.pid, r.cmd.to_string())).or_else(|| p.args_pid.get(&r.pid));
    let (user, full) = info.map_or((String::new(), String::new()), |i| (i.user.clone(), i.full.clone()));
    let key = match g {
        Group::Pid => format!("{} [{}]", r.cmd, r.pid),
        Group::Cmd => r.cmd.to_string(),
        Group::Args => if full.is_empty() { r.cmd.to_string() } else { full.clone() },
    };
    (key, user, full)
}

#[derive(Clone, Debug)]
pub struct ProcRow {
    pub server: String,
    pub key: String,
    pub cmd: String,
    pub user: String,
    pub full: String,
    pub npid: usize,
    pub pids: String,
    pub avg: f64,
    pub peak: f64,
    pub active: usize,
    pub first: i64,
    pub last: i64,
}

pub fn process_summary(server: &str, p: &Procs, t0: Option<i64>, t1: Option<i64>, g: Group, mut m: Metric) -> Vec<ProcRow> {
    if p.recs.iter().all(|r| metric_of(r, m).is_nan()) {
        m = Metric::Cpu;
    }
    let inside = |t: i64| t0.is_none_or(|a| t >= a) && t1.is_none_or(|b| t <= b);
    let nsnap = p.times.iter().filter(|&&t| inside(t)).count().max(1) as f64;
    struct Acc {
        per_t: BTreeMap<i64, f64>,
        cmd: String,
        user: String,
        pids: BTreeSet<String>,
        fulls: BTreeSet<String>,
    }
    let mut acc: Vec<(String, Acc)> = Vec::new();
    let mut idx: HashMap<String, usize> = HashMap::new();
    for r in p.recs.iter().filter(|r| inside(r.t)) {
        let (key, user, full) = key_of(p, r, g);
        let i = *idx.entry(key.clone()).or_insert_with(|| {
            acc.push((
                key.clone(),
                Acc { per_t: BTreeMap::new(), cmd: r.cmd.to_string(), user, pids: BTreeSet::new(), fulls: BTreeSet::new() },
            ));
            acc.len() - 1
        });
        let a = &mut acc[i].1;
        let x = metric_of(r, m);
        let e = a.per_t.entry(r.t).or_insert(0.0);
        if !x.is_nan() {
            *e += x;
        }
        a.pids.insert(r.pid.to_string());
        if !full.is_empty() {
            a.fulls.insert(full);
        }
    }
    let mut out: Vec<ProcRow> = acc
        .into_iter()
        .map(|(key, a)| {
            let total: f64 = a.per_t.values().sum();
            ProcRow {
                server: server.to_string(),
                key,
                cmd: a.cmd,
                user: a.user,
                full: a.fulls.iter().take(6).cloned().collect::<Vec<_>>().join("\n"),
                npid: a.pids.len(),
                pids: a.pids.iter().take(12).cloned().collect::<Vec<_>>().join(","),
                avg: total / nsnap,
                peak: a.per_t.values().cloned().fold(f64::MIN, f64::max),
                active: a.per_t.len(),
                first: *a.per_t.keys().next().unwrap(),
                last: *a.per_t.keys().last().unwrap(),
            }
        })
        .collect();
    out.sort_by(|a, b| b.avg.partial_cmp(&a.avg).unwrap());
    out
}

/// Serie temporale di un processo sugli istanti del periodo; dove manca vale 0.
pub fn process_series(p: &Procs, key: &str, t0: Option<i64>, t1: Option<i64>, g: Group, mut m: Metric) -> (Vec<i64>, Vec<f64>) {
    if p.recs.iter().all(|r| metric_of(r, m).is_nan()) {
        m = Metric::Cpu;
    }
    let inside = |t: i64| t0.is_none_or(|a| t >= a) && t1.is_none_or(|b| t <= b);
    let times: Vec<i64> = p.times.iter().copied().filter(|&t| inside(t)).collect();
    let mut per: HashMap<i64, f64> = HashMap::new();
    // i record sono ordinati per tempo
    let a = t0.map_or(0, |x| p.recs.partition_point(|r| r.t < x));
    let b = t1.map_or(p.recs.len(), |x| p.recs.partition_point(|r| r.t <= x)).max(a);
    for r in &p.recs[a..b] {
        if key_of(p, r, g).0 == key {
            let x = metric_of(r, m);
            *per.entry(r.t).or_insert(0.0) += if x.is_nan() { 0.0 } else { x };
        }
    }
    let v = times.iter().map(|t| *per.get(t).unwrap_or(&0.0)).collect();
    (times, v)
}
