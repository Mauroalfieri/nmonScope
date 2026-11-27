//! Interface translations.
//!
//! Each language is a text file `lang/<code>.lng` (for example `en_US.lng`, `it_IT.lng`) with one
//! `key = value` per line; lines starting with `#` are comments. Values may contain placeholders such
//! as `{n}`, filled in by the `tr!` macro, and `\n` for a line break.
//!
//! At start-up the files are read from a `lang` folder next to the executable (or in
//! `Contents/Resources/lang` of the macOS app, or in the current folder). The English and Italian files
//! are also built into the executable, so the program works even without the folder; a file on disk
//! always wins over the built-in copy, and any extra `*.lng` file in the folder appears in the menu.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::RwLock;

pub const DEFAULT_LANG: &str = "en_US";

const BUILTIN: [(&str, &str); 2] =
    [("en_US", include_str!("../lang/en_US.lng")), ("it_IT", include_str!("../lang/it_IT.lng"))];

struct State {
    code: String,
    map: HashMap<String, String>,
    fallback: HashMap<String, String>,
}

static STATE: RwLock<Option<State>> = RwLock::new(None);

#[derive(Clone, Debug)]
pub struct LangInfo {
    pub code: String,
    pub name: String,
}

fn parse(src: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in src.lines() {
        let l = line.trim_start_matches('\u{feff}').trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            out.insert(k.trim().to_string(), v.trim().replace("\\n", "\n"));
        }
    }
    out
}

/// Folders searched for `.lng` files, in order of priority.
pub fn lang_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        v.push(dir.join("lang"));
        v.push(dir.join("../Resources/lang"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        v.push(cwd.join("lang"));
    }
    v
}

fn read_source(code: &str) -> Option<String> {
    for d in lang_dirs() {
        if let Ok(s) = std::fs::read_to_string(d.join(format!("{code}.lng"))) {
            return Some(s);
        }
    }
    BUILTIN.iter().find(|(c, _)| *c == code).map(|(_, s)| s.to_string())
}

/// Languages available: the built-in ones plus every `.lng` file found in the `lang` folders.
pub fn available() -> Vec<LangInfo> {
    let mut codes: Vec<String> = BUILTIN.iter().map(|(c, _)| c.to_string()).collect();
    for d in lang_dirs() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "lng") {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        if !codes.iter().any(|c| c == stem) {
                            codes.push(stem.to_string());
                        }
                    }
                }
            }
        }
    }
    let mut out: Vec<LangInfo> = codes
        .into_iter()
        .map(|code| {
            let name = read_source(&code)
                .and_then(|s| parse(&s).get("language.name").cloned())
                .unwrap_or_else(|| code.clone());
            LangInfo { code, name }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Switches the interface language and remembers the choice for the next start.
pub fn choose(code: &str) {
    set(code);
    save_pref(&current());
}

/// Switches the interface language (missing keys fall back to English).
pub fn set(code: &str) {
    let map = read_source(code).map(|s| parse(&s)).unwrap_or_default();
    let fallback = parse(BUILTIN[0].1);
    let code = if map.is_empty() { DEFAULT_LANG.to_string() } else { code.to_string() };
    *STATE.write().unwrap() = Some(State { code, map, fallback });
}

/// Loads the language chosen last time, or English.
pub fn init() {
    let code = load_pref().unwrap_or_else(|| DEFAULT_LANG.to_string());
    set(&code);
}

pub fn current() -> String {
    STATE.read().unwrap().as_ref().map_or_else(|| DEFAULT_LANG.to_string(), |s| s.code.clone())
}

/// Translation of `key`; the English text if the current language lacks it, the key itself as a last resort.
pub fn t(key: &str) -> String {
    let g = STATE.read().unwrap();
    match g.as_ref() {
        Some(s) => s.map.get(key).or_else(|| s.fallback.get(key)).cloned().unwrap_or_else(|| key.to_string()),
        None => parse(BUILTIN[0].1).get(key).cloned().unwrap_or_else(|| key.to_string()),
    }
}

/// `tr!("key")` or `tr!("key", name = value, …)`: translation with `{name}` placeholders filled in.
#[macro_export]
macro_rules! tr {
    ($k:expr) => {
        $crate::i18n::t($k)
    };
    ($k:expr, $($n:ident = $v:expr),+ $(,)?) => {{
        let mut s = $crate::i18n::t($k);
        $( s = s.replace(concat!("{", stringify!($n), "}"), &($v).to_string()); )+
        s
    }};
}

fn pref_file() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.map(|b| b.join("nmonScope").join("language"))
}

fn load_pref() -> Option<String> {
    let s = std::fs::read_to_string(pref_file()?).ok()?;
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn save_pref(code: &str) {
    if let Some(p) = pref_file() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, code);
    }
}

// Short day and month names, from the language file.
pub fn day_short(i: usize) -> String {
    t(&format!("day.short.{i}"))
}

pub fn day_cap(i: usize) -> String {
    t(&format!("day.cap.{i}"))
}

pub fn month_short(i: usize) -> String {
    t(&format!("month.short.{i}"))
}

pub fn day_long(i: usize) -> String {
    t(&format!("day.long.{i}"))
}

/// «1 server», «3 servers»: noun with number, from `count.<what>.one` / `count.<what>.other`.
pub fn count(what: &str, n: usize) -> String {
    let form = if n == 1 { "one" } else { "other" };
    t(&format!("count.{what}.{form}")).replace("{n}", &n.to_string())
}
