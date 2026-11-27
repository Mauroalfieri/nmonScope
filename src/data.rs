//! Lettura dei file nmon: sezioni numeriche (CPU_ALL, MEM, DISKBUSY, …) e processi (TOP/UARG).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, NaiveTime};

/// Tabella con indice temporale (secondi, ora locale del server) e colonne numeriche.
/// I valori mancanti sono NaN. `v[colonna][riga]`.
#[derive(Clone, Default, Debug)]
pub struct Table {
    pub t: Vec<i64>,
    pub cols: Vec<String>,
    pub v: Vec<Vec<f64>>,
}

impl Table {
    pub fn len(&self) -> usize {
        self.t.len()
    }

    pub fn is_empty(&self) -> bool {
        self.t.is_empty()
    }

    /// Righe con t0 <= t <= t1 (estremi inclusi, come `df.loc[t0:t1]`).
    pub fn range(&self, t0: Option<i64>, t1: Option<i64>) -> (usize, usize) {
        let a = t0.map_or(0, |x| self.t.partition_point(|&t| t < x));
        let b = t1.map_or(self.t.len(), |x| self.t.partition_point(|&t| t <= x));
        (a, b.max(a))
    }

    /// Colonna il cui nome (senza spazi, minuscolo) è esattamente `name`.
    pub fn find_col(&self, name: &str) -> Option<usize> {
        self.cols.iter().position(|c| c.trim().to_lowercase() == name)
    }

    /// Prima colonna il cui nome inizia con `prefix`.
    pub fn find_col_starts(&self, prefix: &str) -> Option<usize> {
        self.cols.iter().position(|c| c.trim().to_lowercase().starts_with(prefix))
    }

    pub fn tmin(&self) -> Option<i64> {
        self.t.first().copied()
    }

    pub fn tmax(&self) -> Option<i64> {
        self.t.last().copied()
    }

    /// Ordina per tempo e tiene l'ultima riga per ogni istante duplicato.
    fn finalize(mut self) -> Self {
        let n = self.t.len();
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|&i| self.t[i]); // stabile: a parità di tempo resta l'ordine originale
        let mut keep: Vec<usize> = Vec::with_capacity(n);
        for (j, &i) in order.iter().enumerate() {
            let last = j + 1 == order.len() || self.t[order[j + 1]] != self.t[i];
            if last {
                keep.push(i);
            }
        }
        self.t = keep.iter().map(|&i| self.t[i]).collect();
        for col in self.v.iter_mut() {
            *col = keep.iter().map(|&i| col[i]).collect();
        }
        self
    }

    fn drop_empty_cols(mut self) -> Self {
        let mut cols = Vec::new();
        let mut v = Vec::new();
        for (c, vals) in self.cols.into_iter().zip(self.v) {
            if vals.iter().any(|x| !x.is_nan()) {
                cols.push(c);
                v.push(vals);
            }
        }
        self.cols = cols;
        self.v = v;
        self
    }
}

/// Unisce le righe di più tabelle della stessa risorsa: per gli istanti in comune vince
/// la tabella che viene dopo nell'elenco. Costo O(N log N) sul totale delle righe.
pub fn merge_many(tabs: &[&Table]) -> Table {
    if tabs.len() == 1 {
        return tabs[0].clone();
    }
    let mut cols: Vec<String> = Vec::new();
    for t in tabs {
        for c in &t.cols {
            if !cols.contains(c) {
                cols.push(c.clone());
            }
        }
    }
    let maps: Vec<Vec<usize>> =
        tabs.iter().map(|t| t.cols.iter().map(|c| cols.iter().position(|x| x == c).unwrap()).collect()).collect();
    let mut rows: Vec<(i64, usize, usize)> =
        tabs.iter().enumerate().flat_map(|(k, t)| t.t.iter().enumerate().map(move |(r, &x)| (x, k, r))).collect();
    rows.sort_by_key(|x| (x.0, x.1)); // a parità di tempo, l'ultima tabella resta in fondo
    let mut keep: Vec<(i64, usize, usize)> = Vec::with_capacity(rows.len());
    for (i, x) in rows.iter().enumerate() {
        if i + 1 == rows.len() || rows[i + 1].0 != x.0 {
            keep.push(*x);
        }
    }
    let t: Vec<i64> = keep.iter().map(|x| x.0).collect();
    let mut v = vec![vec![f64::NAN; t.len()]; cols.len()];
    for (i, &(_, k, r)) in keep.iter().enumerate() {
        for (j, &ci) in maps[k].iter().enumerate() {
            v[ci][i] = tabs[k].v[j][r];
        }
    }
    Table { t, cols, v }
}

/// Affianca le colonne di più tabelle (es. DISKBUSY1, DISKBUSY2 -> DISKBUSY).
fn join_cols(tables: Vec<Table>) -> Table {
    if tables.len() == 1 {
        return tables.into_iter().next().unwrap();
    }
    let times: BTreeSet<i64> = tables.iter().flat_map(|t| t.t.iter().copied()).collect();
    let t: Vec<i64> = times.into_iter().collect();
    let pos: HashMap<i64, usize> = t.iter().enumerate().map(|(i, &x)| (x, i)).collect();
    let mut cols = Vec::new();
    let mut v = Vec::new();
    for tab in tables {
        for (c, vals) in tab.cols.into_iter().zip(tab.v) {
            let mut col = vec![f64::NAN; t.len()];
            for (r, x) in vals.into_iter().enumerate() {
                col[pos[&tab.t[r]]] = x;
            }
            cols.push(c);
            v.push(col);
        }
    }
    Table { t, cols, v }
}

// --------------------------------------------------------------------------
// Processi (nmon -T)
// --------------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct ProcRec {
    pub t: i64,
    pub pid: u64,
    pub cmd: Arc<str>,
    pub cpu: f64,
    pub usr: f64,
    pub sys: f64,
}

#[derive(Clone, Debug, Default)]
pub struct ArgInfo {
    pub full: String,
    pub user: String,
}

#[derive(Clone, Debug, Default)]
pub struct Procs {
    pub recs: Vec<ProcRec>,
    pub args: HashMap<(u64, String), ArgInfo>,
    pub args_pid: HashMap<u64, ArgInfo>,
    pub times: Vec<i64>,
}

impl Procs {
    /// Unisce i processi di più file dello stesso server, in un solo passaggio.
    /// Per (tempo, pid, comando) ripetuti vince il file che viene dopo nell'elenco.
    pub fn merge_all(parts: Vec<Procs>) -> Procs {
        let mut out = Procs::default();
        let mut times: BTreeSet<i64> = BTreeSet::new();
        let mut recs: Vec<ProcRec> = Vec::new();
        for p in parts {
            recs.extend(p.recs);
            out.args.extend(p.args);
            out.args_pid.extend(p.args_pid);
            times.extend(p.times);
        }
        let mut seen: HashSet<(i64, u64, u64)> = HashSet::with_capacity(recs.len());
        let mut keep: Vec<ProcRec> = Vec::with_capacity(recs.len());
        for r in recs.into_iter().rev() {
            if seen.insert((r.t, r.pid, str_hash(&r.cmd))) {
                keep.push(r);
            }
        }
        keep.reverse();
        keep.sort_by_key(|r| r.t);
        out.recs = keep;
        out.times = times.into_iter().collect();
        out
    }
}

fn str_hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn norm_pid(x: &str) -> u64 {
    x.trim().parse::<u64>().unwrap_or(0)
}

fn hdr_idx(hdr: Option<&Vec<String>>, name: &str, default: Option<usize>) -> Option<usize> {
    if let Some(h) = hdr {
        for (i, x) in h.iter().enumerate() {
            if x.trim().trim_start_matches('+').to_lowercase() == name {
                return Some(i);
            }
        }
    }
    default
}

fn num(p: &[&str], i: Option<usize>) -> f64 {
    i.and_then(|i| p.get(i)).and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(f64::NAN)
}

fn get(p: &[&str], i: Option<usize>) -> String {
    i.and_then(|i| p.get(i)).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn build_procs(
    top_hdr: Option<&Vec<String>>,
    top_rows: &[String],
    uarg_hdr: Option<&Vec<String>>,
    uarg_rows: &[String],
    ts: &HashMap<String, i64>,
) -> Option<Procs> {
    if top_rows.is_empty() {
        return None;
    }
    let ip = hdr_idx(top_hdr, "pid", Some(1));
    let it = hdr_idx(top_hdr, "time", Some(2));
    let ic = hdr_idx(top_hdr, "%cpu", Some(3));
    let iu = hdr_idx(top_hdr, "%usr", Some(4));
    let isy = hdr_idx(top_hdr, "%sys", Some(5));
    let icmd = hdr_idx(top_hdr, "command", None);
    let mut recs = Vec::new();
    let mut names: HashMap<String, Arc<str>> = HashMap::new();
    for line in top_rows {
        let p: Vec<&str> = line.split(',').collect();
        let Some(&t) = ts.get(&get(&p, it)) else { continue };
        let cpu = num(&p, ic);
        if cpu.is_nan() {
            continue;
        }
        let cmd = match icmd {
            Some(_) => get(&p, icmd),
            None => p.last().map(|s| s.trim().to_string()).unwrap_or_default(),
        };
        let cmd = names.entry(cmd).or_insert_with_key(|k| Arc::from(k.as_str())).clone();
        recs.push(ProcRec { t, pid: norm_pid(&get(&p, ip)), cmd, cpu, usr: num(&p, iu), sys: num(&p, isy) });
    }
    if recs.is_empty() {
        return None;
    }
    let mut args = HashMap::new();
    let mut args_pid = HashMap::new();
    let ip2 = hdr_idx(uarg_hdr, "pid", Some(2));
    let ico = hdr_idx(uarg_hdr, "comm", Some(4));
    let iu2 = hdr_idx(uarg_hdr, "user", Some(6));
    let ifc = hdr_idx(uarg_hdr, "fullcommand", Some(8));
    for line in uarg_rows {
        let p: Vec<&str> = line.split(',').collect();
        let pid = norm_pid(&get(&p, ip2));
        let full = match ifc {
            Some(i) if p.len() > i => p[i..].join(",").trim().to_string(),
            _ => String::new(),
        };
        let info = ArgInfo { full, user: get(&p, iu2) };
        args.insert((pid, get(&p, ico)), info.clone());
        args_pid.insert(pid, info);
    }
    let set: BTreeSet<i64> = ts.values().copied().collect();
    Some(Procs { recs, args, args_pid, times: set.into_iter().collect() })
}

// --------------------------------------------------------------------------
// Parser
// --------------------------------------------------------------------------
pub struct Parsed {
    pub host: String,
    pub res: BTreeMap<String, Table>,
    pub procs: Option<Procs>,
}

fn is_tag(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0] == b'T' && b[1..].iter().all(|c| c.is_ascii_digit())
}

fn month(m: &str) -> Option<u32> {
    let i = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"]
        .iter()
        .position(|x| *x == m.to_uppercase())?;
    Some(i as u32 + 1)
}

fn parse_zzzz(time: &str, date: &str) -> Option<i64> {
    let mut hms = time.split(':').map(|x| x.trim().parse::<u32>());
    let (h, m, s) = (hms.next()?.ok()?, hms.next()?.ok()?, hms.next()?.ok()?);
    let mut d = date.trim().split('-');
    let day: u32 = d.next()?.parse().ok()?;
    let mon = month(d.next()?)?;
    let year: i32 = d.next()?.trim().parse().ok()?;
    let dt = NaiveDate::from_ymd_opt(year, mon, day)?.and_time(NaiveTime::from_hms_opt(h, m, s)?);
    Some(dt.and_utc().timestamp())
}

/// Nomi di colonna resi unici: nome, nome_1, nome_2 …
fn uniq(names: Vec<String>) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    names
        .into_iter()
        .map(|n| match seen.get_mut(&n) {
            Some(c) => {
                *c += 1;
                format!("{n}_{c}")
            }
            None => {
                seen.insert(n.clone(), 0);
                n
            }
        })
        .collect()
}

fn build_table(hdr: &[String], rows: &[String], ts: &HashMap<String, i64>) -> Option<Table> {
    let names: Vec<String> = hdr.iter().skip(2).map(|h| h.trim().to_string()).collect();
    let keep: Vec<usize> = names.iter().enumerate().filter(|(_, n)| !n.is_empty()).map(|(i, _)| i).collect();
    if keep.is_empty() {
        return None;
    }
    let cols = uniq(keep.iter().map(|&i| names[i].clone()).collect());
    let mut t = Vec::with_capacity(rows.len());
    let mut v = vec![Vec::with_capacity(rows.len()); keep.len()];
    for line in rows {
        let p: Vec<&str> = line.split(',').collect();
        let Some(&time) = p.get(1).and_then(|tag| ts.get(*tag)) else { continue };
        t.push(time);
        for (j, &i) in keep.iter().enumerate() {
            let x = p.get(2 + i).and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(f64::NAN);
            v[j].push(x);
        }
    }
    if t.is_empty() {
        return None;
    }
    let tab = Table { t, cols, v }.drop_empty_cols().finalize();
    if tab.cols.is_empty() { None } else { Some(tab) }
}

/// DISKBUSY1, DISKBUSY12 -> DISKBUSY (le sezioni dei dischi oltre il 150esimo).
fn group_name(sec: &str) -> String {
    if let Some(rest) = sec.strip_prefix("DISK") {
        let letters: String = rest.chars().take_while(|c| c.is_ascii_uppercase()).collect();
        let tail = &rest[letters.len()..];
        if !letters.is_empty() && !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
            return format!("DISK{letters}");
        }
    }
    sec.to_string()
}

pub fn parse_nmon(path: &Path) -> Result<Parsed, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    let mut host: Option<String> = None;
    let mut ts: HashMap<String, i64> = HashMap::new();
    let mut headers: HashMap<String, Vec<String>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut rows: HashMap<String, Vec<String>> = HashMap::new();
    let (mut top_hdr, mut uarg_hdr) = (None::<Vec<String>>, None::<Vec<String>>);
    let (mut top_rows, mut uarg_rows) = (Vec::new(), Vec::new());

    for line in text.lines() {
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            continue;
        }
        let p: Vec<&str> = line.split(',').collect();
        let sec = p[0];
        match sec {
            "ZZZZ" => {
                if p.len() >= 4 {
                    if let Some(t) = parse_zzzz(p[2], p[3]) {
                        ts.insert(p[1].to_string(), t);
                    }
                }
                continue;
            }
            "AAA" => {
                if p.len() >= 3 && p[1].eq_ignore_ascii_case("host") {
                    host = Some(p[2].trim().to_string());
                }
                continue;
            }
            "TOP" => {
                if p.len() >= 3 && p[1].starts_with('+') {
                    top_hdr = Some(p.iter().map(|s| s.to_string()).collect());
                } else if p.len() >= 4 && is_tag(p[2]) {
                    top_rows.push(line.to_string());
                }
                continue;
            }
            "UARG" => {
                if p.len() >= 3 && p[1].starts_with('+') {
                    uarg_hdr = Some(p.iter().map(|s| s.to_string()).collect());
                } else if p.len() >= 3 && is_tag(p[1]) {
                    uarg_rows.push(line.to_string());
                }
                continue;
            }
            _ => {}
        }
        if sec.starts_with("BBB") || p.len() < 3 {
            continue;
        }
        if is_tag(p[1]) {
            rows.entry(sec.to_string()).or_default().push(line.to_string());
        } else if !headers.contains_key(sec) {
            headers.insert(sec.to_string(), p.iter().map(|s| s.to_string()).collect());
            order.push(sec.to_string());
        }
    }

    let host = host.unwrap_or_else(|| {
        path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
    });
    let mut grouped: BTreeMap<String, Vec<Table>> = BTreeMap::new();
    for sec in &order {
        let Some(r) = rows.get(sec) else { continue };
        if let Some(tab) = build_table(&headers[sec], r, &ts) {
            grouped.entry(group_name(sec)).or_default().push(tab);
        }
    }
    let res: BTreeMap<String, Table> =
        grouped.into_iter().map(|(k, v)| (k, join_cols(v).finalize())).collect();
    let procs = build_procs(top_hdr.as_ref(), &top_rows, uarg_hdr.as_ref(), &uarg_rows, &ts);
    Ok(Parsed { host, res, procs })
}

// --------------------------------------------------------------------------
// Date e formati
// --------------------------------------------------------------------------
// i nomi di giorni e mesi e l'ordine delle parti vengono dal file di lingua (vedi i18n.rs)

pub fn dt(t: i64) -> NaiveDateTime {
    DateTime::from_timestamp(t, 0).map(|d| d.naive_utc()).unwrap_or_default()
}

pub fn wd(t: i64) -> usize {
    dt(t).weekday().num_days_from_monday() as usize
}

pub fn floor_hour(t: i64) -> i64 {
    t.div_euclid(3600) * 3600
}

pub fn ceil_hour(t: i64) -> i64 {
    -((-t).div_euclid(3600)) * 3600
}

pub fn floor_day(t: i64) -> i64 {
    t.div_euclid(86400) * 86400
}

pub fn fmt_day(t: i64) -> String {
    let d = dt(t);
    crate::tr!("date.wd_day_month", wd = crate::i18n::day_short(wd(t)), day = d.day(), month = crate::i18n::month_short(d.month0() as usize))
}

pub fn fmt_hm(t: i64) -> String {
    dt(t).format("%H:%M").to_string()
}

pub fn fmt_day_time(t: i64) -> String {
    format!("{}, {}", fmt_day(t), fmt_hm(t))
}

pub fn fmt_input(t: i64) -> String {
    dt(t).format("%Y-%m-%d %H:%M").to_string()
}

pub fn parse_input(s: &str) -> Option<i64> {
    let s = s.trim();
    for f in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M", "%d/%m/%Y %H:%M"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(s, f) {
            return Some(d.and_utc().timestamp());
        }
    }
    for f in ["%Y-%m-%d", "%d/%m/%Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(s, f) {
            return Some(d.and_hms_opt(0, 0, 0)?.and_utc().timestamp());
        }
    }
    None
}

pub fn fnum(v: f64, d: usize) -> String {
    let s = format!("{v:.d$}");
    let sep = crate::i18n::t("num.decimal");
    if sep == "." { s } else { s.replace('.', &sep) }
}

pub fn fmt_min(m: f64) -> String {
    let m = m.round() as i64;
    let (h, mm) = (m / 60, m % 60);
    if h > 0 { format!("{h}h {mm:02}m") } else { format!("{mm}m") }
}

pub fn fmt_hours(h: f64) -> String {
    if h < 1.0 {
        return crate::tr!("dur.minutes", n = ((h * 60.0).round() as i64).max(1));
    }
    let total = h.round() as i64;
    let (d, hh) = (total / 24, total % 24);
    let mut parts = Vec::new();
    if d > 0 {
        parts.push(crate::tr!(if d == 1 { "dur.day" } else { "dur.days" }, n = d));
    }
    if hh > 0 {
        parts.push(crate::tr!(if hh == 1 { "dur.hour" } else { "dur.hours" }, n = hh));
    }
    parts.join(&format!(" {} ", crate::i18n::t("dur.and")))
}

pub fn fmt_eta(minutes: f64) -> String {
    if minutes < 90.0 {
        crate::tr!("eta.minutes", n = (minutes.round() as i64).max(1))
    } else if minutes < 48.0 * 60.0 {
        crate::tr!("eta.hours", n = (minutes / 60.0).round() as i64)
    } else {
        crate::tr!("eta.days", n = (minutes / 1440.0).round() as i64)
    }
}

pub fn fmt_period(h: f64) -> String {
    if h >= 36.0 {
        crate::tr!("period.n_days", n = fnum(h / 24.0, 1))
    } else if h >= 1.5 {
        crate::tr!("period.n_hours", n = fnum(h, 1))
    } else {
        crate::tr!("period.n_min", n = format!("{:.0}", h * 60.0))
    }
}

pub fn describe(key: &str) -> String {
    let k = match key {
        "MEMUSE" => "MEMNEW",
        k => k,
    };
    const KNOWN: [&str; 19] = [
        "CPU_ALL", "MEM", "MEMNEW", "VM", "PAGE", "PROC", "FILE", "JFSFILE", "DISKBUSY", "DISKREAD", "DISKWRITE", "DISKXFER",
        "DISKBSIZE", "NET", "NETPACKET", "NETERROR", "LPAR", "NFSCLIV2", "NFSCLIV3",
    ];
    if KNOWN.contains(&k) {
        return crate::i18n::t(&format!("res.{k}"));
    }
    for (pre, what) in [("SCPU", "res.cpu_socket"), ("CPU", "res.cpu_core")] {
        if let Some(n) = key.strip_prefix(pre) {
            if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) {
                return crate::tr!(what, n = n.parse::<u32>().unwrap_or(0));
            }
        }
    }
    String::new()
}
