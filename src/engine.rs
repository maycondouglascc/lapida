//! Ciclo de vida do `llama-server` e cliente HTTP mínimo (localhost, sem TLS).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::JobObjects::*;

use crate::config::Config;

/// Como o servidor é iniciado. Mudou `args`, `server` ou `port`: o motor reinicia.
#[derive(Clone, PartialEq)]
struct Spec {
    args: Vec<String>,
    server: std::path::PathBuf,
    port: u16,
    log_path: Option<std::path::PathBuf>,
    idle: Duration,
}

pub struct Engine {
    spec: Mutex<Spec>,
    child: Mutex<Option<Child>>,
    job: usize,
    epoch: Instant,
    last_used_ms: AtomicU64,
    current: Mutex<Option<TcpStream>>,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

fn spec(cfg: &Config) -> Spec {
    let mut args: Vec<String> = vec![
        "-m".into(), cfg.model.to_string_lossy().into(),
        "--host".into(), "127.0.0.1".into(),
        "--port".into(), cfg.port.to_string(),
        "-c".into(), cfg.ctx.to_string(),
        "-ngl".into(), cfg.gpu_layers.to_string(),
        "-fa".into(), "on".into(),
        "--no-webui".into(),
        "--reasoning".into(), "off".into(),
        "-np".into(), "1".into(),
    ];
    if let Some(d) = &cfg.draft_model {
        args.extend([
            "--spec-type".into(), "draft-mtp".into(),
            "-md".into(), d.to_string_lossy().into(),
            "-ngld".into(), cfg.gpu_layers.to_string(),
        ]);
    }
    if cfg.threads > 0 {
        args.extend(["-t".into(), cfg.threads.to_string()]);
    }
    args.extend(cfg.extra_args.iter().cloned());
    Spec {
        args,
        server: cfg.server.clone(),
        port: cfg.port,
        log_path: cfg.log.then(|| cfg.dir.join("llama-server.log")),
        idle: Duration::from_secs(cfg.idle_minutes * 60),
    }
}

pub fn init(cfg: &Config) {
    let job = unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        job as usize
    };
    let _ = ENGINE.set(Engine {
        spec: Mutex::new(spec(cfg)),
        child: Mutex::new(None),
        job,
        epoch: Instant::now(),
        last_used_ms: AtomicU64::new(0),
        current: Mutex::new(None),
    });
}

pub fn get() -> &'static Engine {
    ENGINE.get().expect("engine::init")
}

impl Engine {
    /// Aplica uma configuração nova. Devolve true se o motor precisou desligar.
    pub fn reconfigure(&self, cfg: &Config) -> bool {
        let new = spec(cfg);
        let mut g = self.spec.lock().unwrap();
        let restart = g.args != new.args || g.server != new.server || g.port != new.port;
        *g = new;
        drop(g);
        if restart && self.is_running() {
            self.stop();
            return true;
        }
        false
    }

    pub fn server_exists(&self) -> bool {
        self.spec.lock().unwrap().server.exists()
    }

    /// Memória do processo do modelo, em MB (0 se desligado).
    pub fn memory_mb(&self) -> u64 {
        let g = self.child.lock().unwrap();
        g.as_ref().map(|c| process_memory_mb(c.as_raw_handle() as _)).unwrap_or(0)
    }

    fn touch(&self) {
        self.last_used_ms
            .store(self.epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    pub fn is_running(&self) -> bool {
        let mut g = self.child.lock().unwrap();
        matches!(g.as_mut().map(|c| c.try_wait()), Some(Ok(None)))
    }

    /// Liga o servidor se estiver desligado. Não espera ficar pronto.
    pub fn ensure_started(&self) -> Result<(), String> {
        self.touch();
        let mut g = self.child.lock().unwrap();
        if let Some(c) = g.as_mut() {
            if let Ok(None) = c.try_wait() {
                return Ok(());
            }
        }
        let spec = self.spec.lock().unwrap().clone();
        if !spec.server.exists() {
            return Err("llama-server não encontrado".into());
        }
        let stderr = match &spec.log_path {
            Some(p) => std::fs::File::create(p).map(Stdio::from).unwrap_or(Stdio::null()),
            None => Stdio::null(),
        };
        let child = Command::new(&spec.server)
            .args(&spec.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn()
            .map_err(|e| format!("falha ao iniciar o motor: {e}"))?;
        unsafe {
            AssignProcessToJobObject(self.job as _, child.as_raw_handle() as _);
        }
        *g = Some(child);
        Ok(())
    }

    pub fn stop(&self) {
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// Desliga o motor se ficou ocioso além do limite. Chamado por um timer.
    pub fn stop_if_idle(&self) {
        let last = self.last_used_ms.load(Ordering::Relaxed);
        let now = self.epoch.elapsed().as_millis() as u64;
        let idle = self.spec.lock().unwrap().idle;
        if now.saturating_sub(last) > idle.as_millis() as u64
            && self.current.lock().unwrap().is_none()
        {
            self.stop();
        }
    }

    pub fn ready_now(&self) -> bool {
        matches!(self.open("GET", "/health", ""), Ok((_, 200)))
    }

    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if !self.is_running() {
                return false;
            }
            if let Ok((_, status)) = self.open("GET", "/health", "") {
                if status == 200 {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        false
    }

    fn open(&self, method: &str, path: &str, body: &str) -> std::io::Result<(BufReader<TcpStream>, u16)> {
        let port = self.spec.lock().unwrap().port;
        let addr = ([127, 0, 0, 1], port).into();
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(300))?;
        s.set_nodelay(true)?;
        s.set_read_timeout(Some(Duration::from_secs(90)))?;
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
        let mut r = BufReader::new(s);
        let mut line = String::new();
        r.read_line(&mut line)?;
        let status = line.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        Ok((r, status))
    }

    /// Interrompe a geração em andamento (Esc).
    pub fn cancel(&self) {
        if let Some(s) = self.current.lock().unwrap().as_ref() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    /// Gera a resposta completa (streaming por baixo, para permitir cancelar).
    pub fn complete(&self, system: &str, user: &str, max_tokens: u32) -> Result<String, String> {
        self.touch();
        let body = serde_json::json!({
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user}
            ],
            "stream": true,
            "temperature": 0.3,
            "max_tokens": max_tokens,
            "cache_prompt": true
        })
        .to_string();
        let (mut r, status) = self
            .open("POST", "/v1/chat/completions", &body)
            .map_err(|e| format!("motor indisponível: {e}"))?;
        *self.current.lock().unwrap() = r.get_ref().try_clone().ok();
        let result = read_stream(&mut r, status);
        *self.current.lock().unwrap() = None;
        self.touch();
        result
    }
}

/// Memória privada (commit) de um processo, em MB.
pub fn process_memory_mb(handle: windows_sys::Win32::Foundation::HANDLE) -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(handle, &mut c, c.cb) == 0 {
            return 0;
        }
        (c.PagefileUsage / (1024 * 1024)) as u64
    }
}

fn read_stream(r: &mut BufReader<TcpStream>, status: u16) -> Result<String, String> {
    let io = |e: std::io::Error| format!("conexão interrompida: {e}");
    let mut chunked = false;
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line).map_err(io)? == 0 {
            return Err("resposta vazia".into());
        }
        let l = line.trim();
        if l.is_empty() {
            break;
        }
        if l.to_ascii_lowercase().starts_with("transfer-encoding:") && l.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
    }
    let mut sse = Sse::default();
    if chunked {
        loop {
            line.clear();
            r.read_line(&mut line).map_err(io)?;
            let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or(""), 16).unwrap_or(0);
            if size == 0 {
                break;
            }
            let mut buf = vec![0u8; size + 2];
            r.read_exact(&mut buf).map_err(io)?;
            buf.truncate(size);
            if sse.feed(&buf) {
                break;
            }
        }
    } else {
        let mut buf = [0u8; 4096];
        loop {
            let n = r.read(&mut buf).map_err(io)?;
            if n == 0 || sse.feed(&buf[..n]) {
                break;
            }
        }
    }
    if status != 200 {
        return Err(format!("motor respondeu {status}: {}", String::from_utf8_lossy(&sse.pending)));
    }
    Ok(sse.out)
}

#[derive(Default)]
struct Sse {
    pending: Vec<u8>,
    out: String,
}

impl Sse {
    /// Processa bytes; devolve true quando chega `[DONE]`.
    fn feed(&mut self, bytes: &[u8]) -> bool {
        self.pending.extend_from_slice(bytes);
        while let Some(pos) = self.pending.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim().strip_prefix("data: ") else { continue };
            if data == "[DONE]" {
                return true;
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(data) {
                if let Some(c) = v["choices"][0]["delta"]["content"].as_str() {
                    self.out.push_str(c);
                }
            }
        }
        false
    }
}
