//! Lê `lapida.ini` (chave = valor). Caminhos relativos partem da pasta do .ini.
//! A configuração atual fica num `Arc` trocado a quente quando a tela de configuração salva.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub struct Config {
    pub dir: PathBuf,
    pub ini_path: PathBuf,
    pub server: PathBuf,
    pub model: PathBuf,
    pub draft_model: Option<PathBuf>,
    pub preload: bool,
    pub port: u16,
    pub gpu_layers: i32,
    pub threads: i32,
    pub ctx: u32,
    pub idle_minutes: u64,
    pub hotkey_mods: u32,
    pub hotkey_vk: u32,
    pub auto_popup: bool,
    pub extra_args: Vec<String>,
    pub log: bool,
}

static CURRENT: RwLock<Option<Arc<Config>>> = RwLock::new(None);

pub fn current() -> Arc<Config> {
    CURRENT.read().unwrap().clone().expect("config::set")
}

pub fn set(cfg: Arc<Config>) {
    *CURRENT.write().unwrap() = Some(cfg);
}

/// Procura o .ini na pasta do exe e em até 4 pastas acima (útil em target/release).
fn find_ini() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?.to_path_buf();
    for _ in 0..5 {
        let p = dir.join("lapida.ini");
        if p.exists() {
            return Some(p);
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

pub fn ini_path() -> PathBuf {
    find_ini().unwrap_or_else(|| std::env::current_exe().unwrap().parent().unwrap().join("lapida.ini"))
}

/// Pares chave = valor do .ini, sem comentários. Chaves em minúsculas.
pub fn read_map(path: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#') && !l.starts_with(';'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect()
}

pub fn parse_hotkey(s: &str) -> Option<(u32, u32)> {
    // MOD_ALT=1, MOD_CONTROL=2, MOD_SHIFT=4, MOD_WIN=8
    let mut mods = 0u32;
    let mut vk = 0u32;
    for part in s.split('+').map(|p| p.trim().to_ascii_lowercase()) {
        match part.as_str() {
            "ctrl" | "control" => mods |= 2,
            "alt" => mods |= 1,
            "shift" => mods |= 4,
            "win" => mods |= 8,
            "space" => vk = 0x20,
            "enter" => vk = 0x0D,
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => {
                vk = k.as_bytes()[0].to_ascii_uppercase() as u32
            }
            k if k.starts_with('f') && k[1..].parse::<u32>().is_ok_and(|n| (1..=24).contains(&n)) => {
                vk = 0x6F + k[1..].parse::<u32>().ok()?
            }
            _ => return None,
        }
    }
    (vk != 0 && mods != 0).then_some((mods, vk))
}

impl Config {
    pub fn load() -> Config {
        let ini_path = ini_path();
        let dir = ini_path.parent().map(Path::to_path_buf).unwrap_or_default();
        let map = read_map(&ini_path);
        let get = |key: &str| -> Option<String> {
            map.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).filter(|v| !v.is_empty())
        };
        let path = |key: &str, default: &str| -> PathBuf {
            let p = PathBuf::from(get(key).unwrap_or_else(|| default.to_string()));
            if p.is_absolute() { p } else { dir.join(p) }
        };
        let num = |key: &str, default: i64| -> i64 {
            get(key).and_then(|v| v.parse().ok()).unwrap_or(default)
        };
        let (hotkey_mods, hotkey_vk) = get("hotkey")
            .and_then(|h| parse_hotkey(&h))
            .unwrap_or((2 | 1, 0x20));
        Config {
            server: path("server", r"runtime\llama\llama-server.exe"),
            model: path("model", r"runtime\models\model.gguf"),
            draft_model: get("draft_model").map(|_| path("draft_model", "")).filter(|p| p.exists()),
            preload: get("preload").map(|v| v == "true" || v == "1").unwrap_or(true),
            port: num("port", 8723) as u16,
            gpu_layers: num("gpu_layers", 99) as i32,
            threads: num("threads", 0) as i32,
            ctx: num("ctx", 8192) as u32,
            idle_minutes: num("idle_minutes", 10).max(1) as u64,
            hotkey_mods,
            hotkey_vk,
            auto_popup: get("auto_popup").map(|v| v != "false" && v != "0").unwrap_or(true),
            extra_args: get("extra_args")
                .map(|v| v.split_whitespace().map(String::from).collect())
                .unwrap_or_default(),
            log: get("log").map(|v| v == "true" || v == "1").unwrap_or(false),
            dir,
            ini_path,
        }
    }
}
