// Cliente da API local do lapida.exe. O token chega no endereço (#k=...) e vai num cabeçalho
// próprio em cada chamada: assim outros sites abertos no navegador não conseguem usar a API.

export type Mode = { key: string; label: string; instruction: string }
export type Prompts = { base: string; modes: Mode[] }

export type General = {
  autoPopup: boolean
  hotkey: string
  autostart: boolean
  log: boolean
}

export type Engine = {
  server: string
  model: string
  draftModel: string
  gpuLayers: number
  preload: boolean
  idleMinutes: number
  ctx: number
  threads: number
  port: number
  extraArgs: string
}

export type Model = { path: string; name: string; sizeMb: number; draft: boolean }

export type Draft = { general: General; engine: Engine; prompts: Prompts }

export type Settings = Draft & {
  defaults: { prompts: Prompts }
  models: Model[]
}

export type Status = {
  engine: "ready" | "loading" | "sleeping" | "missing"
  engineMb: number
  appMb: number
}

const KEY = "lapida-token"
const fromHash = new URLSearchParams(location.hash.slice(1)).get("k")
if (fromHash) {
  sessionStorage.setItem(KEY, fromHash)
  history.replaceState(null, "", location.pathname)
}
const token = sessionStorage.getItem(KEY) ?? ""

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(`/api/${path}`, {
    method,
    headers: { "X-Lapida-Token": token, "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  const data = await res.json().catch(() => ({}))
  if (!res.ok) throw new Error(data.error ?? `Erro ${res.status}`)
  return data as T
}

export const api = {
  settings: () => call<Settings>("GET", "settings"),
  save: (d: Draft) => call<{ ok: boolean; hotkeyOk: boolean; settings: Settings }>("PUT", "settings", d),
  status: () => call<Status>("GET", "status"),
  tryMode: (base: string, instruction: string, text: string) =>
    call<{ output: string; ms: number }>("POST", "try", { base, instruction, text }),
  pauseHotkey: (pause: boolean) => call<{ ok: boolean }>("POST", "hotkey", { pause }),
  engine: (action: "load" | "unload") => call<Status>("POST", "engine", { action }),
  open: (what: "log" | "folder") => call<{ ok: boolean }>("POST", "open", { what }),
}
