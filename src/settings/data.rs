//! O que a janela de configurações edita: lê `lapida.ini` e os modos, e grava de volta.

use std::path::Path;

use serde_json::{json, Value};

use crate::{config, prompts};

#[derive(Clone, PartialEq, Debug)]
pub struct ModeDraft {
    pub key: String,
    pub label: String,
    pub instruction: String,
}

/// Rascunho de tudo o que a tela edita. Campos numéricos ficam como texto enquanto se digita.
#[derive(Clone, PartialEq, Debug)]
pub struct Draft {
    pub auto_popup: bool,
    pub hotkey: String,
    pub autostart: bool,
    pub log: bool,
    pub server: String,
    pub model: String,
    pub draft_model: String,
    pub gpu_layers: i64,
    pub preload: bool,
    pub idle_minutes: i64,
    pub ctx: String,
    pub threads: String,
    pub port: String,
    pub extra_args: String,
    pub base: String,
    pub modes: Vec<ModeDraft>,
}

impl Draft {
    /// Mudanças que fazem o motor recarregar o modelo.
    pub fn engine_differs(&self, other: &Draft) -> bool {
        self.server != other.server
            || self.model != other.model
            || self.draft_model != other.draft_model
            || self.gpu_layers != other.gpu_layers
            || self.ctx.trim() != other.ctx.trim()
            || self.threads.trim() != other.threads.trim()
            || self.port.trim() != other.port.trim()
            || self.extra_args.trim() != other.extra_args.trim()
    }
}

#[derive(Clone, Debug)]
pub struct ModelFile {
    pub path: String,
    pub name: String,
    pub size_mb: u64,
    pub draft: bool,
}

pub fn parse_prompts(text: &str) -> (String, Vec<ModeDraft>) {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let modes = v["modes"]
        .as_array()
        .map(|a| {
            a.iter()
                .enumerate()
                .map(|(i, m)| ModeDraft {
                    key: m["key"].as_str().map(String::from).unwrap_or_else(|| format!("modo{i}")),
                    label: m["label"].as_str().unwrap_or("").to_string(),
                    instruction: m["instruction"].as_str().unwrap_or("").to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    (v["base"].as_str().unwrap_or("").to_string(), modes)
}

pub fn default_prompts() -> (String, Vec<ModeDraft>) {
    parse_prompts(prompts::EMBEDDED)
}

pub fn load() -> Draft {
    let cfg = config::current();
    let map = config::read_map(&cfg.ini_path);
    let get = |k: &str, d: &str| -> String {
        map.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.clone()).unwrap_or_else(|| d.to_string())
    };
    let flag = |k: &str, d: bool| match get(k, "").as_str() {
        "true" | "1" => true,
        "false" | "0" => false,
        _ => d,
    };
    let num = |k: &str, d: i64| get(k, "").parse::<i64>().unwrap_or(d);
    let hotkey = get("hotkey", "ctrl+alt+space").to_ascii_lowercase();
    let (base, modes) = parse_prompts(&prompts::raw(&cfg.dir));
    Draft {
        auto_popup: flag("auto_popup", true),
        hotkey: if config::parse_hotkey(&hotkey).is_some() { hotkey } else { "ctrl+alt+space".into() },
        autostart: crate::autostart_enabled(),
        log: flag("log", false),
        server: get("server", r"runtime\llama\llama-server.exe"),
        model: get("model", ""),
        draft_model: get("draft_model", ""),
        gpu_layers: num("gpu_layers", 99),
        preload: flag("preload", true),
        idle_minutes: num("idle_minutes", 10).clamp(1, 1440),
        ctx: num("ctx", 8192).to_string(),
        threads: num("threads", 0).to_string(),
        port: num("port", 8723).to_string(),
        extra_args: get("extra_args", ""),
        base,
        modes,
    }
}

pub fn models(dir: &Path) -> Vec<ModelFile> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(dir.join("runtime").join("models")) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.to_ascii_lowercase().ends_with(".gguf") {
                continue;
            }
            out.push(ModelFile {
                path: format!(r"runtime\models\{name}"),
                size_mb: e.metadata().map(|m| m.len() / (1024 * 1024)).unwrap_or(0),
                draft: name.to_ascii_lowercase().starts_with("mtp-"),
                name: name[..name.len() - 5].to_string(),
            });
        }
    }
    out.sort_by_key(|m| m.name.to_ascii_lowercase());
    out
}

/// Nome do arquivo sem pasta nem extensão.
pub fn file_stem(path: &str) -> String {
    let f = path.rsplit(['\\', '/']).next().unwrap_or(path);
    f.strip_suffix(".gguf").unwrap_or(f).to_string()
}

/// O rascunho MTP que combina com o modelo (mtp-<nome>.gguf).
pub fn draft_for<'a>(models: &'a [ModelFile], model_path: &str) -> Option<&'a ModelFile> {
    let want = format!("mtp-{}", file_stem(model_path)).to_ascii_lowercase();
    models.iter().find(|m| m.draft && m.name.to_ascii_lowercase() == want)
}

/// Tira quebras de linha: um valor nunca vira outra chave no .ini.
fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ").trim().to_string()
}

fn int(s: &str, lo: i64, hi: i64, name: &str) -> Result<i64, String> {
    match s.trim().parse::<i64>() {
        Ok(v) if (lo..=hi).contains(&v) => Ok(v),
        _ => Err(format!("{name}: use um número de {lo} a {hi}.")),
    }
}

/// Valida e grava. Não aplica: quem chama relê a configuração depois.
pub fn save(d: &Draft) -> Result<(), String> {
    let cfg = config::current();
    if config::parse_hotkey(&d.hotkey).is_none() {
        return Err("Atalho inválido. Use Ctrl, Alt, Shift ou Win com uma letra, número, F1–F12 ou Espaço.".into());
    }
    if d.modes.is_empty() || d.modes.len() > 9 {
        return Err("Mantenha de 1 a 9 modos.".into());
    }
    if let Some((i, _)) = d.modes.iter().enumerate().find(|(_, m)| m.label.trim().is_empty() || m.instruction.trim().is_empty()) {
        return Err(format!("O modo {} precisa de nome e instrução.", i + 1));
    }
    if d.base.trim().is_empty() {
        return Err("As regras gerais não podem ficar vazias.".into());
    }
    let ctx = int(&d.ctx, 512, 32768, "Contexto")?;
    let threads = int(&d.threads, 0, 64, "Threads")?;
    let port = int(&d.port, 1024, 65535, "Porta")?;
    let yes = |b: bool| if b { "true" } else { "false" };

    let ini = format!(
        "# Configuração do Lapida. A janela de configurações (ícone na bandeja) edita este arquivo.\n\
         # Caminhos relativos partem desta pasta.\n\n\
         # Motor e modelo\n\
         server = {server}\n\
         model = {model}\n\
         # Rascunho MTP: acelera a geração ~20% na GPU. Vazio = desligado.\n\
         draft_model = {draft}\n\n\
         # Camadas na GPU integrada: 99 = todas (mais rápido), 0 = só CPU (mais leve).\n\
         gpu_layers = {gpu}\n\
         # Threads de CPU (0 = automático).\n\
         threads = {threads}\n\
         ctx = {ctx}\n\
         port = {port}\n\n\
         # Carregar o modelo ao abrir o app, para o primeiro uso não esperar.\n\
         preload = {preload}\n\
         # Minutos sem uso até descarregar o modelo da memória.\n\
         idle_minutes = {idle}\n\n\
         # Atalho para abrir a caixinha com o teclado (ctrl, alt, shift, win + tecla).\n\
         hotkey = {hotkey}\n\n\
         # Mostrar a caixinha sozinha ao selecionar texto com o mouse.\n\
         auto_popup = {auto}\n\n\
         # Argumentos extras para o llama-server.\n\
         extra_args = {extra}\n\n\
         # Grava tempos em lapida.log (útil para diagnosticar lentidão).\n\
         log = {log}\n",
        server = one_line(&d.server),
        model = one_line(&d.model),
        draft = one_line(&d.draft_model),
        gpu = d.gpu_layers.clamp(0, 999),
        preload = yes(d.preload),
        idle = d.idle_minutes.clamp(1, 1440),
        hotkey = one_line(&d.hotkey),
        auto = yes(d.auto_popup),
        extra = one_line(&d.extra_args),
        log = yes(d.log),
    );
    std::fs::write(&cfg.ini_path, ini).map_err(|e| format!("Não consegui gravar o lapida.ini: {e}"))?;

    // Modos iguais ao padrão: apaga o arquivo personalizado, para receber melhorias futuras.
    let custom = prompts::custom_path(&cfg.dir);
    let (def_base, def_modes) = default_prompts();
    if d.base == def_base && d.modes == def_modes {
        let _ = std::fs::remove_file(&custom);
    } else {
        let v = json!({
            "base": d.base,
            "modes": d.modes.iter().map(|m| json!({
                "key": m.key, "label": m.label.trim(), "instruction": m.instruction.trim()
            })).collect::<Vec<_>>(),
        });
        let text = serde_json::to_string_pretty(&v).unwrap_or_default();
        std::fs::write(&custom, text).map_err(|e| format!("Não consegui gravar os modos: {e}"))?;
    }

    if d.autostart != crate::autostart_enabled() {
        crate::set_autostart(d.autostart);
    }
    Ok(())
}
