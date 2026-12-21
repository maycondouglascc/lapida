//! Tela de configuração: um servidor HTTP local que só existe enquanto a tela está aberta.
//!
//! A página (ui/dist, React + UI SDK) abre numa janela de app do Edge. Ela manda um sinal
//! a cada poucos segundos; sem sinal por 90 s, o servidor fecha e libera a porta.
//! A API exige um token aleatório num cabeçalho próprio: outros sites abertos no navegador
//! não conseguem lê-lo nem enviar esse cabeçalho, então não alteram a configuração.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, SW_SHOWNORMAL};

use crate::{config, engine, hooks, prompts};

const IDLE_CLOSE: Duration = Duration::from_secs(90);
const MAX_BODY: usize = 1 << 20;

struct Ctx {
    port: u16,
    token: String,
    last: Mutex<Instant>,
}

struct Server {
    port: u16,
    token: String,
    alive: Arc<AtomicBool>,
}

static SERVER: Mutex<Option<Server>> = Mutex::new(None);

/// Abre a tela (liga o servidor, se preciso).
pub fn open() {
    let mut g = SERVER.lock().unwrap();
    if !g.as_ref().is_some_and(|s| s.alive.load(Relaxed)) {
        match start() {
            Ok(s) => *g = Some(s),
            Err(e) => return crate::log(&format!("configuração: {e}")),
        }
    }
    let s = g.as_ref().unwrap();
    let url = format!("http://127.0.0.1:{}/#k={}", s.port, s.token);
    crate::log(&format!("configuração: {url}"));
    // Para testes automatizados: só registra o endereço no log, sem abrir janela.
    if std::env::var_os("LAPIDA_SETTINGS_NO_WINDOW").is_none() {
        launch(&url);
    }
}

fn token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    (0..2u64)
        .map(|i| {
            let mut h = RandomState::new().build_hasher();
            h.write_u64(i);
            h.write_u128(nanos);
            h.write_u32(std::process::id());
            format!("{:016x}", h.finish())
        })
        .collect()
}

fn start() -> std::io::Result<Server> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let token = token();
    let alive = Arc::new(AtomicBool::new(true));
    let ctx = Arc::new(Ctx { port, token: token.clone(), last: Mutex::new(Instant::now()) });
    let flag = alive.clone();
    std::thread::spawn(move || {
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    *ctx.last.lock().unwrap() = Instant::now();
                    let c = ctx.clone();
                    std::thread::spawn(move || {
                        let _ = handle(stream, &c);
                    });
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if ctx.last.lock().unwrap().elapsed() > IDLE_CLOSE {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(_) => break,
            }
        }
        flag.store(false, Relaxed);
        main_send(crate::WM_HOTKEY_PAUSE, 0); // caso a tela tenha fechado capturando um atalho
    });
    Ok(Server { port, token, alive })
}

fn launch(url: &str) {
    let edge = ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .map(|d| PathBuf::from(d).join(r"Microsoft\Edge\Application\msedge.exe"))
        .find(|p| p.exists());
    if let Some(edge) = edge {
        let ok = std::process::Command::new(edge)
            .args([format!("--app={url}"), "--window-size=1000,780".into()])
            .spawn()
            .is_ok();
        if ok {
            return;
        }
    }
    shell_open(url, None);
}

fn shell_open(file: &str, args: Option<&str>) {
    let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let args = args.map(w);
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            w("open").as_ptr(),
            w(file).as_ptr(),
            args.as_ref().map_or(std::ptr::null(), |a| a.as_ptr()),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Envia uma mensagem para a janela principal e espera a resposta (roda na thread da UI).
fn main_send(msg: u32, w: usize) -> isize {
    let hwnd = hooks::MAIN_HWND.load(Relaxed) as HWND;
    if hwnd.is_null() {
        return 0;
    }
    unsafe { SendMessageW(hwnd, msg, w, 0) }
}

// ---------- HTTP ----------

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    fn json(&self) -> Result<Value, (u16, String)> {
        serde_json::from_slice(&self.body).map_err(|_| (400, "JSON inválido".into()))
    }
}

fn read_request(s: &mut TcpStream) -> std::io::Result<Request> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = s.read(&mut chunk)?;
        if n == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        if buf.len() > 64 * 1024 {
            return Err(ErrorKind::InvalidData.into());
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split_whitespace();
    let method = first.next().unwrap_or("").to_string();
    let path = first.next().unwrap_or("/").to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let len: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    if len > MAX_BODY {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let n = s.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    Ok(Request { method, path, headers, body })
}

fn send(s: &mut TcpStream, code: u16, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    write!(
        s,
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\
         Cache-Control: no-cache\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:\r\n\
         Connection: close\r\n\r\n",
        body.len()
    )?;
    s.write_all(body)?;
    s.flush()
}

fn handle(mut s: TcpStream, ctx: &Ctx) -> std::io::Result<()> {
    s.set_nonblocking(false)?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    let req = read_request(&mut s)?;
    // Só aceita o próprio endereço (bloqueia DNS rebinding).
    let host = req.header("host").unwrap_or("");
    if host != format!("127.0.0.1:{}", ctx.port) && host != format!("localhost:{}", ctx.port) {
        return send(&mut s, 403, "text/plain", b"forbidden");
    }
    if let Some(api_path) = req.path.strip_prefix("/api/") {
        if req.header("x-lapida-token") != Some(ctx.token.as_str()) {
            return send(&mut s, 403, "application/json", br#"{"error":"token"}"#);
        }
        let (code, v) = match api(&req.method, api_path, &req) {
            Ok(v) => (200, v),
            Err((code, msg)) => (code, json!({ "error": msg })),
        };
        return send(&mut s, code, "application/json; charset=utf-8", v.to_string().as_bytes());
    }
    if req.method != "GET" {
        return send(&mut s, 405, "text/plain", b"");
    }
    serve_static(&mut s, &config::current().dir, &req.path)
}

const MISSING_UI: &str = "<!doctype html><meta charset=utf-8><title>Lapida · Configurações</title>\
<body style=\"font:14px Segoe UI;padding:32px\"><h2>A tela de configuração ainda não foi compilada</h2>\
<p>Na pasta <code>ui</code>, rode <code>npm install</code> e <code>npm run build</code>.</p>";

fn serve_static(s: &mut TcpStream, dir: &Path, path: &str) -> std::io::Result<()> {
    let rel = path.split(['?', '#']).next().unwrap_or("").trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    let safe = !rel.contains("..") && rel.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c));
    if !safe {
        return send(s, 404, "text/plain", b"");
    }
    let file = dir.join("ui").join("dist").join(rel.replace('/', "\\"));
    let ctype = match file.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "json" => "application/json",
        _ => "application/octet-stream",
    };
    match std::fs::read(&file) {
        Ok(bytes) => send(s, 200, ctype, &bytes),
        Err(_) if rel == "index.html" => send(s, 200, ctype, MISSING_UI.as_bytes()),
        Err(_) => send(s, 404, "text/plain", b""),
    }
}

// ---------- API ----------

type ApiResult = Result<Value, (u16, String)>;

fn api(method: &str, path: &str, req: &Request) -> ApiResult {
    match (method, path) {
        ("GET", "settings") => Ok(settings_json()),
        ("PUT", "settings") => save(&req.json()?),
        ("GET", "status") => Ok(status_json()),
        ("POST", "try") => try_mode(&req.json()?),
        ("POST", "hotkey") => {
            let pause = req.json()?["pause"].as_bool().unwrap_or(false);
            Ok(json!({ "ok": main_send(crate::WM_HOTKEY_PAUSE, pause as usize) != 0 }))
        }
        ("POST", "engine") => {
            match req.json()?["action"].as_str() {
                Some("load") => crate::prewarm(),
                Some("unload") => engine::get().stop(),
                _ => return Err((400, "ação desconhecida".into())),
            }
            Ok(status_json())
        }
        ("POST", "open") => {
            let cfg = config::current();
            match req.json()?["what"].as_str() {
                Some("log") => shell_open("notepad.exe", Some(&format!("\"{}\"", cfg.dir.join("lapida.log").display()))),
                Some("folder") => shell_open(&cfg.dir.to_string_lossy(), None),
                _ => return Err((400, "item desconhecido".into())),
            }
            Ok(json!({ "ok": true }))
        }
        _ => Err((404, "rota desconhecida".into())),
    }
}

fn settings_json() -> Value {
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
    let hotkey = get("hotkey", "ctrl+alt+space");
    json!({
        "general": {
            "autoPopup": flag("auto_popup", true),
            "hotkey": if config::parse_hotkey(&hotkey).is_some() { hotkey } else { "ctrl+alt+space".into() },
            "autostart": crate::autostart_enabled(),
            "log": flag("log", false),
        },
        "engine": {
            "server": get("server", r"runtime\llama\llama-server.exe"),
            "model": get("model", ""),
            "draftModel": get("draft_model", ""),
            "gpuLayers": num("gpu_layers", 99),
            "preload": flag("preload", true),
            "idleMinutes": num("idle_minutes", 10).max(1),
            "ctx": num("ctx", 8192),
            "threads": num("threads", 0),
            "port": num("port", 8723),
            "extraArgs": get("extra_args", ""),
        },
        "prompts": serde_json::from_str::<Value>(&prompts::raw(&cfg.dir)).unwrap_or(Value::Null),
        "defaults": { "prompts": serde_json::from_str::<Value>(prompts::EMBEDDED).unwrap_or(Value::Null) },
        "models": list_models(&cfg.dir),
    })
}

fn list_models(dir: &Path) -> Value {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(dir.join("runtime").join("models")) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.to_ascii_lowercase().ends_with(".gguf") {
                continue;
            }
            let mb = e.metadata().map(|m| m.len() / (1024 * 1024)).unwrap_or(0);
            out.push(json!({
                "path": format!(r"runtime\models\{name}"),
                "name": name.trim_end_matches(".gguf"),
                "sizeMb": mb,
                "draft": name.to_ascii_lowercase().starts_with("mtp-"),
            }));
        }
    }
    Value::Array(out)
}

fn status_json() -> Value {
    let eng = engine::get();
    let state = if !eng.server_exists() {
        "missing"
    } else if eng.is_running() {
        if eng.ready_now() { "ready" } else { "loading" }
    } else {
        "sleeping"
    };
    json!({
        "engine": state,
        "engineMb": eng.memory_mb(),
        "appMb": engine::process_memory_mb(unsafe { GetCurrentProcess() }),
    })
}

/// Tira quebras de linha: um valor nunca vira outra chave no .ini.
fn one_line(v: &Value) -> String {
    v.as_str().unwrap_or("").replace(['\r', '\n'], " ").trim().to_string()
}

fn int(v: &Value, lo: i64, hi: i64, d: i64) -> i64 {
    v.as_i64().unwrap_or(d).clamp(lo, hi)
}

fn save(body: &Value) -> ApiResult {
    let cfg = config::current();
    let (g, e) = (&body["general"], &body["engine"]);
    let hotkey = one_line(&g["hotkey"]).to_ascii_lowercase();
    if config::parse_hotkey(&hotkey).is_none() {
        return Err((400, "Atalho inválido. Use Ctrl, Alt, Shift ou Win com uma letra, número, F1–F12 ou Espaço.".into()));
    }
    let prompts_text = serde_json::to_string_pretty(&body["prompts"]).unwrap_or_default();
    if prompts::parse(&prompts_text).is_none() {
        return Err((400, "Cada modo precisa de nome e instrução (de 1 a 9 modos).".into()));
    }
    let yes = |v: &Value| if v.as_bool().unwrap_or(false) { "true" } else { "false" };
    let ini = format!(
        "# Configuração do Lapida. A tela de configuração (ícone na bandeja) edita este arquivo.\n\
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
        server = one_line(&e["server"]),
        model = one_line(&e["model"]),
        draft = one_line(&e["draftModel"]),
        gpu = int(&e["gpuLayers"], 0, 999, 99),
        threads = int(&e["threads"], 0, 64, 0),
        ctx = int(&e["ctx"], 512, 32768, 4096),
        port = int(&e["port"], 1024, 65535, 8723),
        preload = yes(&e["preload"]),
        idle = int(&e["idleMinutes"], 1, 1440, 30),
        auto = yes(&g["autoPopup"]),
        extra = one_line(&e["extraArgs"]),
        log = yes(&g["log"]),
    );
    std::fs::write(&cfg.ini_path, ini).map_err(|err| (500, format!("Não consegui gravar o lapida.ini: {err}")))?;

    // Modos iguais ao padrão: apaga o arquivo personalizado, para receber melhorias futuras.
    let custom = prompts::custom_path(&cfg.dir);
    let default: Value = serde_json::from_str(prompts::EMBEDDED).unwrap_or(Value::Null);
    if body["prompts"] == default {
        let _ = std::fs::remove_file(&custom);
    } else {
        std::fs::write(&custom, prompts_text).map_err(|err| (500, format!("Não consegui gravar os modos: {err}")))?;
    }

    let autostart = g["autostart"].as_bool().unwrap_or(false);
    if autostart != crate::autostart_enabled() {
        crate::set_autostart(autostart);
    }
    let hotkey_ok = main_send(crate::WM_RELOAD, 0) != 0;
    Ok(json!({ "ok": true, "hotkeyOk": hotkey_ok, "settings": settings_json() }))
}

fn try_mode(body: &Value) -> ApiResult {
    let text: String = body["text"].as_str().unwrap_or("").chars().take(4000).collect();
    let base = body["base"].as_str().unwrap_or("");
    let instruction = body["instruction"].as_str().unwrap_or("");
    if text.trim().is_empty() || instruction.trim().is_empty() {
        return Err((400, "Escreva um texto e uma instrução para testar.".into()));
    }
    let eng = engine::get();
    eng.ensure_started().map_err(|e| (500, e))?;
    if !eng.wait_ready(Duration::from_secs(120)) {
        return Err((500, "O modelo não carregou. Confira o modelo e o motor.".into()));
    }
    let mode = prompts::Mode { label: "teste".into(), system: format!("{base}\n\n{instruction}") };
    let t = Instant::now();
    let max = (text.chars().count() as u32 / 2 + 160).min(3000);
    let out = eng
        .complete(&prompts::system_for(&mode, &text), &prompts::user_message(text.trim()), max)
        .map_err(|e| (500, e))?;
    Ok(json!({ "output": prompts::clean(&out, &text), "ms": t.elapsed().as_millis() as u64 }))
}
