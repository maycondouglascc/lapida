//! Modos de formatação. Usa `prompts.json` ao lado do .ini se existir; senão, o embutido.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub struct Mode {
    pub label: String,
    pub system: String,
}

pub const EMBEDDED: &str = include_str!("prompts.default.json");

static CURRENT: RwLock<Option<Arc<Vec<Mode>>>> = RwLock::new(None);

pub fn current() -> Arc<Vec<Mode>> {
    CURRENT.read().unwrap().clone().expect("prompts::set")
}

pub fn set(modes: Vec<Mode>) {
    *CURRENT.write().unwrap() = Some(Arc::new(modes));
}

/// Arquivo com os modos personalizados (criado pela tela de configuração).
pub fn custom_path(dir: &Path) -> PathBuf {
    dir.join("prompts.json")
}

/// JSON dos modos em uso: o personalizado, se for válido; senão, o padrão.
pub fn raw(dir: &Path) -> String {
    std::fs::read_to_string(custom_path(dir))
        .ok()
        .filter(|t| parse(t).is_some())
        .unwrap_or_else(|| EMBEDDED.to_string())
}

pub fn load(dir: &Path) -> Vec<Mode> {
    parse(&raw(dir)).unwrap_or_else(|| parse(EMBEDDED).unwrap())
}

pub fn parse(text: &str) -> Option<Vec<Mode>> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let base = v["base"].as_str()?;
    let modes = v["modes"]
        .as_array()?
        .iter()
        .filter_map(|m| {
            Some(Mode {
                label: m["label"].as_str()?.to_string(),
                system: format!("{base}\n\n{}", m["instruction"].as_str()?),
            })
        })
        .collect::<Vec<_>>();
    (!modes.is_empty() && modes.len() <= 9).then_some(modes)
}

/// Prompt final do modo. `{target}` vira o idioma oposto ao do texto (tradução PT ⇄ EN).
pub fn system_for(mode: &Mode, text: &str) -> String {
    if !mode.system.contains("{target}") {
        return mode.system.clone();
    }
    let target = if is_portuguese(text) { "English" } else { "Brazilian Portuguese" };
    mode.system.replace("{target}", target)
}

/// Heurística barata: acentos e palavras frequentes de cada idioma.
pub fn is_portuguese(text: &str) -> bool {
    const PT: &[&str] = &[
        "que", "não", "nao", "de", "para", "pra", "com", "uma", "um", "é", "eu", "você", "voce", "o", "os", "as",
        "isso", "mas", "está", "tá", "ta", "do", "da", "no", "na", "em", "se", "por", "porque", "então", "entao", "gente",
        "também", "ele", "ela", "vai", "tem", "muito", "aqui", "já", "só", "sim",
    ];
    const EN: &[&str] = &[
        "the", "and", "to", "is", "you", "that", "it", "we", "i", "for", "with", "just", "what", "this", "of", "in", "on",
        "be", "are", "was", "have", "can", "if", "so", "but", "they", "my", "your", "do", "don't", "not", "would", "will",
    ];
    let lower = text.to_lowercase();
    let mut pt = lower.chars().filter(|c| "ãõçáéíóúâêôà".contains(*c)).count() as i32 * 2;
    let mut en = 0;
    for w in lower.split(|c: char| !c.is_alphanumeric() && c != '\'') {
        if PT.contains(&w) {
            pt += 1;
        }
        if EN.contains(&w) {
            en += 1;
        }
    }
    pt >= en
}

pub fn user_message(text: &str) -> String {
    format!("<text>\n{text}\n</text>")
}

/// Remove resíduos que modelos pequenos às vezes deixam: tags, aspas, preâmbulos.
pub fn clean(output: &str, input: &str) -> String {
    let mut s = output.trim();
    for tag in ["<text>", "</text>"] {
        s = s.trim_start_matches(tag).trim_end_matches(tag).trim();
    }
    // Preâmbulo do tipo "Aqui está o texto reescrito:\n\n..."
    if let Some((first, rest)) = s.split_once('\n') {
        let f = first.trim().to_lowercase();
        let looks_preamble = f.ends_with(':')
            && ["aqui", "segue", "here", "texto", "versão", "versao", "tradução", "traducao", "translation", "sure", "claro"]
                .iter()
                .any(|w| f.starts_with(w));
        if looks_preamble && !rest.trim().is_empty() {
            s = rest.trim();
        }
    }
    let quoted = |t: &str| {
        (t.starts_with('"') && t.ends_with('"')) || (t.starts_with('“') && t.ends_with('”'))
    };
    if s.chars().count() > 2 && quoted(s) && !quoted(input.trim()) {
        let mut c = s.chars();
        c.next();
        c.next_back();
        s = c.as_str().trim();
    }
    s.to_string()
}
