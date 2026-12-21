import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { Tabs, TabsIndicator, TabsList, TabsPanel, TabsTab } from "@ui-sdk/react/tabs"
import { Radio, RadioGroup, RadioIndicator } from "@ui-sdk/react/radio"
import { Slider, SliderControl, SliderIndicator, SliderThumb, SliderTrack } from "@ui-sdk/react/slider"
import { Toast, ToastAction, ToastClose, ToastDescription, ToastRegion, ToastTitle, createToaster } from "@ui-sdk/react/toast"

import { api, type Draft, type Mode, type Model, type Settings, type Status } from "./api"
import { Btn, Card, Kbd, Row, Segmented, Tag, TextArea, TextInput, Toggle } from "./ui"
import {
  IconAdvanced, IconDown, IconGeneral, IconModel, IconModes, IconPlay, IconPlus, IconTrash, IconUndo, IconUp, Logo,
} from "./icons"

const toaster = createToaster()

const SAMPLE =
  "então tipo eu queria ver com você se dá pra gente marcar aquela reunião né pra semana que vem " +
  "porque assim eu preciso fechar o orçamento até sexta e aí eu preciso da sua aprovação antes"

type Page = "general" | "modes" | "model" | "advanced"

// ---------- utilidades ----------

const gb = (mb: number) =>
  mb >= 1024 ? `${(mb / 1024).toLocaleString("pt-BR", { maximumFractionDigits: 1 })} GB` : `${mb} MB`

const seconds = (ms: number) => `${(ms / 1000).toLocaleString("pt-BR", { maximumFractionDigits: 1 })} s`

const duration = (min: number) =>
  min < 60 ? `${min} min` : `${Math.floor(min / 60)} h${min % 60 ? ` ${min % 60} min` : ""}`

const fileName = (path: string) => path.split(/[\\/]/).pop()?.replace(/\.gguf$/i, "") ?? path

/** Rascunho MTP que combina com o modelo (mtp-<nome do modelo>.gguf). */
const draftFor = (models: Model[], modelPath: string) =>
  models.find((m) => m.draft && m.name.toLowerCase() === `mtp-${fileName(modelPath)}`.toLowerCase())

/** Nome amigável e o que medimos com cada modelo nesta máquina. */
function describeModel(name: string): { title: string; note: string; tag?: string } {
  const n = name.toLowerCase()
  if (n.includes("gemma-4-e2b"))
    return { title: "Gemma 4 E2B", note: "Melhor qualidade em PT e EN. ~2,6 s por texto.", tag: "Recomendado" }
  if (n.includes("qwen3.5-2b"))
    return { title: "Qwen 3.5 2B", note: "Mais leve, mas erra traduções." }
  if (n.includes("qwen3.5-4b"))
    return { title: "Qwen 3.5 4B", note: "Boa qualidade, mas lento: ~7,5 s por texto." }
  return { title: name, note: "Modelo GGUF na pasta runtime\\models." }
}

const HOTKEY_LABEL: Record<string, string> = { ctrl: "Ctrl", alt: "Alt", shift: "Shift", win: "Win", space: "Espaço", enter: "Enter" }
const hotkeyParts = (s: string) => s.split("+").map((p) => HOTKEY_LABEL[p] ?? p.toUpperCase())

function hotkeyFromEvent(e: React.KeyboardEvent): string | null {
  const mods = [e.ctrlKey && "ctrl", e.altKey && "alt", e.shiftKey && "shift", e.metaKey && "win"].filter(Boolean)
  let key: string | null = null
  if (/^Key[A-Z]$/.test(e.code)) key = e.code.slice(3).toLowerCase()
  else if (/^Digit\d$/.test(e.code)) key = e.code.slice(5)
  else if (/^F([1-9]|1[0-2])$/.test(e.code)) key = e.code.toLowerCase()
  else if (e.code === "Space") key = "space"
  else if (e.code === "Enter") key = "enter"
  if (!key || mods.length === 0) return null
  return [...mods, key].join("+")
}

const pick = (s: Settings): Draft => ({ general: s.general, engine: s.engine, prompts: s.prompts })

// ---------- app ----------

export function App() {
  const [settings, setSettings] = useState<Settings | null>(null)
  const [draft, setDraft] = useState<Draft | null>(null)
  const [status, setStatus] = useState<Status | null>(null)
  const [page, setPage] = useState<Page>("general")
  const [saving, setSaving] = useState(false)
  const [loadError, setLoadError] = useState<string | null>(null)

  useEffect(() => {
    api.settings().then((s) => {
      setSettings(s)
      setDraft(pick(s))
    }, (e: Error) => setLoadError(e.message))
  }, [])

  // O status também serve de sinal de vida: sem ele, o app fecha o servidor da tela.
  useEffect(() => {
    const tick = () => api.status().then(setStatus, () => {})
    tick()
    const id = setInterval(tick, 3000)
    return () => clearInterval(id)
  }, [])

  const dirty = useMemo(
    () => !!settings && !!draft && JSON.stringify(pick(settings)) !== JSON.stringify(draft),
    [settings, draft],
  )

  useEffect(() => {
    const warn = (e: BeforeUnloadEvent) => { if (dirty) e.preventDefault() }
    window.addEventListener("beforeunload", warn)
    return () => window.removeEventListener("beforeunload", warn)
  }, [dirty])

  const save = useCallback(async () => {
    if (!draft || !settings || saving) return
    setSaving(true)
    try {
      // Só estas opções fazem o motor recarregar; o resto vale na hora.
      const reloadKeys = ["server", "model", "draftModel", "gpuLayers", "ctx", "threads", "port", "extraArgs"] as const
      const engineChanged = reloadKeys.some((k) => draft.engine[k] !== settings.engine[k])
      const res = await api.save(draft)
      setSettings(res.settings)
      setDraft(pick(res.settings))
      toaster.success("Configurações salvas", {
        description: engineChanged ? "O modelo recarrega com as novas opções." : "Já estão valendo.",
        duration: 3000,
      })
      if (!res.hotkeyOk)
        toaster.warning("Atalho indisponível", {
          description: `${hotkeyParts(draft.general.hotkey).join(" + ")} já é usado por outro programa. Escolha outro.`,
          duration: 7000,
        })
      api.status().then(setStatus, () => {})
    } catch (e) {
      toaster.error("Não deu para salvar", { description: (e as Error).message, duration: 7000 })
    } finally {
      setSaving(false)
    }
  }, [draft, settings, saving])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault()
        save()
      }
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [save])

  if (loadError)
    return (
      <div className="center">
        <Card title="Não consegui abrir as configurações">
          <p className="muted">{loadError}. Feche esta janela e abra de novo pelo ícone do Lapida na bandeja.</p>
        </Card>
      </div>
    )
  if (!settings || !draft) return <div className="center muted">Carregando…</div>

  const set = <K extends keyof Draft>(k: K, v: Partial<Draft[K]>) =>
    setDraft((d) => (d ? { ...d, [k]: { ...d[k], ...v } } : d))

  return (
    <div className="layout">
      <Tabs
        className="tabs"
        orientation="vertical"
        value={page}
        onValueChange={(v) => {
          if (!v) return
          setPage(v as Page)
          document.querySelector(".content")?.scrollTo(0, 0)
        }}
      >
        <aside className="sider">
          <div className="brand">
            <Logo />
            <div>
              <div className="brand-name">Lapida</div>
              <div className="brand-sub">Configurações</div>
            </div>
          </div>
          <TabsList className="menu" aria-label="Seções">
            <TabsIndicator className="menu-indicator" />
            <TabsTab className="menu-item" value="general"><IconGeneral />Geral</TabsTab>
            <TabsTab className="menu-item" value="modes"><IconModes />Modos</TabsTab>
            <TabsTab className="menu-item" value="model"><IconModel />Modelo</TabsTab>
            <TabsTab className="menu-item" value="advanced"><IconAdvanced />Avançado</TabsTab>
          </TabsList>
          <EngineStatus status={status} onChange={setStatus} />
        </aside>

        <main className="content">
          <TabsPanel value="general" className="panel">
            <GeneralPage draft={draft} set={set} />
          </TabsPanel>
          <TabsPanel value="modes" className="panel">
            <ModesPage draft={draft} settings={settings} status={status} setDraft={setDraft} />
          </TabsPanel>
          <TabsPanel value="model" className="panel">
            <ModelPage draft={draft} settings={settings} set={set} />
          </TabsPanel>
          <TabsPanel value="advanced" className="panel">
            <AdvancedPage draft={draft} set={set} />
          </TabsPanel>

          <div className="savebar" data-visible={dirty || undefined} aria-hidden={!dirty}>
            <span className="savebar-text">Você tem alterações não salvas</span>
            <Btn onClick={() => setDraft(pick(settings))} disabled={!dirty}>Descartar</Btn>
            <Btn variant="primary" onClick={save} loading={saving} disabled={!dirty} title="Ctrl+S">
              Salvar alterações
            </Btn>
          </div>
        </main>
      </Tabs>

      <ToastRegion toaster={toaster} side="top" align="end" expanded className="toast-region">
        {() => (
          <Toast className="toast">
            <span className="toast-icon" aria-hidden />
            <div className="toast-text">
              <ToastTitle className="toast-title" />
              <ToastDescription className="toast-desc" />
            </div>
            <ToastAction className="btn toast-action" data-variant="link" data-size="small" />
            <ToastClose className="toast-close" aria-label="Fechar">×</ToastClose>
          </Toast>
        )}
      </ToastRegion>
    </div>
  )
}

// ---------- status do motor ----------

function EngineStatus({ status, onChange }: { status: Status | null; onChange: (s: Status) => void }) {
  const [busy, setBusy] = useState(false)
  if (!status) return <div className="engine" />
  const label = {
    ready: "Modelo pronto",
    loading: "Carregando modelo…",
    sleeping: "Modelo em repouso",
    missing: "Motor não encontrado",
  }[status.engine]
  const act = async (a: "load" | "unload") => {
    setBusy(true)
    try { onChange(await api.engine(a)) } finally { setBusy(false) }
  }
  return (
    <div className="engine">
      <div className="engine-head">
        <span className="dot" data-state={status.engine} />
        <span className="engine-label">{label}</span>
      </div>
      <div className="engine-meta">
        {status.engineMb > 0 && <span>Modelo: {gb(status.engineMb)}</span>}
        <span>App: {gb(Math.max(1, status.appMb))}</span>
      </div>
      {status.engine === "sleeping" && (
        <Btn size="small" onClick={() => act("load")} loading={busy}>Carregar agora</Btn>
      )}
      {(status.engine === "ready" || status.engine === "loading") && (
        <Btn size="small" onClick={() => act("unload")} loading={busy}>Liberar memória</Btn>
      )}
    </div>
  )
}

// ---------- páginas ----------

type SetFn = <K extends keyof Draft>(k: K, v: Partial<Draft[K]>) => void

function PageHead({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <header className="page-head">
      <h1>{title}</h1>
      <p className="muted">{children}</p>
    </header>
  )
}

function GeneralPage({ draft, set }: { draft: Draft; set: SetFn }) {
  const g = draft.general
  const n = draft.prompts.modes.length
  return (
    <>
      <PageHead title="Geral">Quando a caixinha aparece e como você a chama.</PageHead>
      <Card title="Caixinha">
        <Row
          title="Abrir ao selecionar com o mouse"
          description="Arraste sobre um texto ou dê duplo clique numa palavra, e a caixinha aparece sobre o cursor."
        >
          <Toggle checked={g.autoPopup} onChange={(v) => set("general", { autoPopup: v })} />
        </Row>
        <Row
          title="Atalho de teclado"
          description={<>Para textos selecionados pelo teclado. Com a caixinha aberta, as teclas <Kbd>1</Kbd>–<Kbd>{n}</Kbd> escolhem o modo e <Kbd>Esc</Kbd> fecha.</>}
        >
          <HotkeyInput value={g.hotkey} onChange={(v) => set("general", { hotkey: v })} />
        </Row>
      </Card>
      <Card title="Sistema">
        <Row title="Iniciar com o Windows" description="O Lapida abre sozinho quando você entra no Windows.">
          <Toggle checked={g.autostart} onChange={(v) => set("general", { autostart: v })} />
        </Row>
      </Card>
    </>
  )
}

function HotkeyInput({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [recording, setRecording] = useState(false)
  const ref = useRef<HTMLDivElement>(null)
  const start = () => {
    setRecording(true)
    api.pauseHotkey(true).catch(() => {}) // senão o próprio atalho atual não chega até aqui
  }
  const stop = () => {
    if (!recording) return
    setRecording(false)
    api.pauseHotkey(false).catch(() => {})
  }
  return (
    <div
      ref={ref}
      role="button"
      tabIndex={0}
      className="hotkey"
      data-recording={recording || undefined}
      aria-label={`Atalho: ${hotkeyParts(value).join(" + ")}. Clique para trocar.`}
      onClick={() => !recording && start()}
      onBlur={stop}
      onKeyDown={(e) => {
        if (!recording) {
          if (e.key === "Enter" || e.key === " ") { e.preventDefault(); start() }
          return
        }
        e.preventDefault()
        if (e.key === "Escape") return stop()
        const combo = hotkeyFromEvent(e)
        if (combo) {
          onChange(combo)
          stop()
        }
      }}
    >
      {recording ? (
        <span className="hotkey-hint">Pressione o novo atalho…</span>
      ) : (
        hotkeyParts(value).map((p, i) => (
          <span key={i} className="hotkey-part">
            {i > 0 && <span className="plus">+</span>}
            <Kbd>{p}</Kbd>
          </span>
        ))
      )}
    </div>
  )
}

function ModesPage(props: {
  draft: Draft
  settings: Settings
  status: Status | null
  setDraft: React.Dispatch<React.SetStateAction<Draft | null>>
}) {
  const { draft, settings, setDraft } = props
  const modes = draft.prompts.modes
  const setModes = (next: Mode[]) =>
    setDraft((d) => (d ? { ...d, prompts: { ...d.prompts, modes: next } } : d))
  const update = (i: number, v: Partial<Mode>) => setModes(modes.map((m, j) => (j === i ? { ...m, ...v } : m)))
  const move = (i: number, dir: -1 | 1) => {
    const next = [...modes]
    ;[next[i], next[i + dir]] = [next[i + dir], next[i]]
    setModes(next)
  }
  const isDefault = JSON.stringify(draft.prompts) === JSON.stringify(settings.defaults.prompts)

  return (
    <>
      <PageHead title="Modos">
        Os botões da caixinha. Cada modo é uma instrução para o modelo, escrita em linguagem comum.
      </PageHead>

      <div className="modes">
        {modes.map((m, i) => (
          <section className="card mode" key={m.key}>
            <div className="mode-head">
              <span className="mode-num" title={`Tecla ${i + 1}`}>{i + 1}</span>
              <TextInput
                value={m.label}
                maxLength={24}
                placeholder="Nome do botão"
                aria-label={`Nome do modo ${i + 1}`}
                onChange={(v) => update(i, { label: v })}
              />
              <div className="mode-actions">
                <Btn variant="text" size="small" icon={<IconUp />} aria-label="Subir" disabled={i === 0} onClick={() => move(i, -1)}>{""}</Btn>
                <Btn variant="text" size="small" icon={<IconDown />} aria-label="Descer" disabled={i === modes.length - 1} onClick={() => move(i, 1)}>{""}</Btn>
                <Btn
                  variant="text" size="small" danger icon={<IconTrash />} aria-label="Remover"
                  disabled={modes.length === 1}
                  onClick={() => {
                    const removed = m
                    setModes(modes.filter((_, j) => j !== i))
                    toaster(`Modo “${removed.label}” removido`, {
                      duration: 5000,
                      action: {
                        label: "Desfazer",
                        onAction: () => setDraft((d) => {
                          if (!d) return d
                          const next = [...d.prompts.modes]
                          next.splice(i, 0, removed)
                          return { ...d, prompts: { ...d.prompts, modes: next } }
                        }),
                      },
                    })
                  }}
                >{""}</Btn>
              </div>
            </div>
            <TextArea
              value={m.instruction}
              rows={2}
              placeholder="Ex.: Reescreva em tom formal, em no máximo três frases."
              aria-label={`Instrução do modo ${m.label}`}
              onChange={(v) => update(i, { instruction: v })}
            />
          </section>
        ))}
      </div>

      <div className="modes-foot">
        <Btn
          variant="dashed"
          icon={<IconPlus />}
          disabled={modes.length >= 9}
          onClick={() => setModes([...modes, { key: `modo-${Date.now()}`, label: "Novo modo", instruction: "" }])}
        >
          {modes.length >= 9 ? "Limite de 9 modos" : "Adicionar modo"}
        </Btn>
        <Btn
          variant="text"
          icon={<IconUndo />}
          disabled={isDefault}
          onClick={() => setDraft((d) => (d ? { ...d, prompts: settings.defaults.prompts } : d))}
        >
          Restaurar modos padrão
        </Btn>
      </div>
      <p className="hint muted">
        Dica: em <b>{"{target}"}</b> o Lapida põe o idioma de destino (inglês para textos em português, e vice-versa).
      </p>

      <TryPanel draft={draft} status={props.status} />
    </>
  )
}

function TryPanel({ draft, status }: { draft: Draft; status: Status | null }) {
  const modes = draft.prompts.modes
  const [text, setText] = useState(SAMPLE)
  const [key, setKey] = useState(modes[0]?.key ?? "")
  const [result, setResult] = useState<{ output: string; ms: number } | null>(null)
  const [running, setRunning] = useState(false)
  const mode = modes.find((m) => m.key === key) ?? modes[0]

  const run = async () => {
    if (!mode) return
    setRunning(true)
    setResult(null)
    try {
      setResult(await api.tryMode(draft.prompts.base, mode.instruction, text))
    } catch (e) {
      toaster.error("O teste falhou", { description: (e as Error).message, duration: 6000 })
    } finally {
      setRunning(false)
    }
  }

  return (
    <Card title="Experimentar" extra={<span className="muted small">Usa o texto atual dos modos, mesmo sem salvar.</span>}>
      <div className="try">
        <TextArea value={text} rows={3} onChange={setText} aria-label="Texto de teste" />
        <div className="try-controls">
          <Segmented
            label="Modo para testar"
            value={mode?.key ?? ""}
            options={modes.map((m) => ({ value: m.key, label: m.label || "Sem nome" }))}
            onChange={setKey}
          />
          <Btn variant="primary" icon={<IconPlay />} loading={running} onClick={run} disabled={!text.trim()}>
            {running ? (status?.engine === "sleeping" || status?.engine === "loading" ? "Carregando modelo…" : "Formatando…") : "Experimentar"}
          </Btn>
        </div>
        {result && (
          <div className="try-result">
            <div className="try-result-head">
              <Tag color="green">Pronto em {seconds(result.ms)}</Tag>
            </div>
            <p>{result.output}</p>
          </div>
        )}
      </div>
    </Card>
  )
}

function ModelPage({ draft, settings, set }: { draft: Draft; settings: Settings; set: SetFn }) {
  const e = draft.engine
  const models = settings.models.filter((m) => !m.draft)
  const known = models.some((m) => m.path.toLowerCase() === e.model.toLowerCase())
  const draftModel = draftFor(settings.models, e.model)
  const gpu = e.gpuLayers > 0

  return (
    <>
      <PageHead title="Modelo">O modelo de linguagem que reescreve seus textos. Tudo roda neste computador.</PageHead>

      <Card title="Qual modelo usar">
        <RadioGroup
          className="model-list"
          aria-label="Modelo"
          value={e.model}
          onValueChange={(v) => {
            if (typeof v !== "string") return
            const d = draftFor(settings.models, v)
            set("engine", { model: v, draftModel: e.draftModel && d ? d.path : "" })
          }}
        >
          {!known && e.model && (
            <ModelOption value={e.model} title={fileName(e.model)} note="Caminho definido no lapida.ini." />
          )}
          {models.map((m) => {
            const info = describeModel(m.name)
            return (
              <ModelOption key={m.path} value={m.path} title={info.title} note={info.note} tag={info.tag} size={m.sizeMb} />
            )
          })}
        </RadioGroup>
        {models.length === 0 && (
          <p className="muted">Nenhum modelo em <code>runtime\models</code>. Baixe um arquivo .gguf para essa pasta.</p>
        )}
      </Card>

      <Card title="Desempenho">
        <Row
          title="Onde rodar"
          description={gpu
            ? "Mais rápido: ~3 s por texto. Carrega em ~20 s e ocupa ~3,8 GB enquanto carregado."
            : "Mais leve: ~4 s por texto. Carrega em ~7 s e ocupa ~2,7 GB enquanto carregado."}
        >
          <Segmented
            label="Onde rodar"
            value={gpu ? "gpu" : "cpu"}
            options={[{ value: "gpu", label: "Placa de vídeo" }, { value: "cpu", label: "Só processador" }]}
            onChange={(v) => set("engine", { gpuLayers: v === "gpu" ? 99 : 0 })}
          />
        </Row>
        <Row
          title="Geração acelerada (MTP)"
          description={draftModel
            ? `Gera ~20% mais rápido com um modelo auxiliar de ${gb(draftModel.sizeMb)}.`
            : "Indisponível: este modelo não tem o arquivo auxiliar mtp-*.gguf."}
        >
          <Toggle
            checked={!!e.draftModel && !!draftModel}
            disabled={!draftModel}
            onChange={(v) => set("engine", { draftModel: v && draftModel ? draftModel.path : "" })}
          />
        </Row>
      </Card>

      <Card title="Memória">
        <Row
          title="Carregar ao abrir o app"
          description="O primeiro uso fica instantâneo. Desligado, o modelo só carrega quando você escolhe um modo."
        >
          <Toggle checked={e.preload} onChange={(v) => set("engine", { preload: v })} />
        </Row>
        <Row
          stacked
          title={<>Liberar memória após <b className="value">{duration(e.idleMinutes)}</b> sem uso</>}
          description="Depois disso, o modelo sai da memória e o Lapida volta a ocupar só alguns MB."
        >
          <Slider
            className="slider"
            min={5}
            max={120}
            step={5}
            value={Math.max(5, e.idleMinutes)}
            onValueChange={(v) => set("engine", { idleMinutes: v as number })}
          >
            <SliderControl className="slider-control">
              <SliderTrack className="slider-track">
                <SliderIndicator className="slider-indicator" />
                <SliderThumb className="slider-thumb" aria-label="Minutos sem uso" />
              </SliderTrack>
            </SliderControl>
            <div className="slider-marks" aria-hidden>
              {[[5, "5 min"], [30, "30"], [60, "1 h"], [90, "90"], [120, "2 h"]].map(([v, l]) => (
                <span key={v} style={{ left: `${(((v as number) - 5) / 115) * 100}%` }}>{l}</span>
              ))}
            </div>
          </Slider>
        </Row>
      </Card>
    </>
  )
}

function ModelOption(props: { value: string; title: string; note: string; tag?: string; size?: number }) {
  return (
    <label className="model-option">
      <Radio value={props.value} className="radio">
        <RadioIndicator className="radio-indicator" />
      </Radio>
      <span className="model-text">
        <span className="model-title">
          {props.title}
          {props.tag && <Tag color="blue">{props.tag}</Tag>}
        </span>
        <span className="muted small">{props.note}</span>
      </span>
      {props.size !== undefined && <span className="model-size">{gb(props.size)}</span>}
    </label>
  )
}

function AdvancedPage({ draft, set }: { draft: Draft; set: SetFn }) {
  const e = draft.engine
  const num = (v: string, d: number) => (v.trim() === "" || Number.isNaN(Number(v)) ? d : Math.round(Number(v)))
  return (
    <>
      <PageHead title="Avançado">Ajustes finos. O padrão funciona bem na maioria dos casos.</PageHead>

      <Card title="Instrução base">
        <Row stacked title="Regras que valem para todos os modos" description="Vai antes da instrução de cada modo.">
          <TextArea
            value={draft.prompts.base}
            onChange={(v) => set("prompts", { base: v })}
            aria-label="Instrução base"
          />
        </Row>
      </Card>

      <Card title="Motor">
        <Row title="Contexto" description="Tamanho máximo, em tokens, de texto + resposta.">
          <TextInput value={String(e.ctx)} onChange={(v) => set("engine", { ctx: num(v, e.ctx) })} aria-label="Contexto" />
        </Row>
        <Row title="Threads do processador" description="0 = automático.">
          <TextInput value={String(e.threads)} onChange={(v) => set("engine", { threads: num(v, 0) })} aria-label="Threads" />
        </Row>
        <Row title="Porta local" description="Porta do llama-server em 127.0.0.1.">
          <TextInput value={String(e.port)} onChange={(v) => set("engine", { port: num(v, e.port) })} aria-label="Porta" />
        </Row>
        <Row stacked title="Argumentos extras do llama-server">
          <TextInput mono value={e.extraArgs} placeholder="--temp 0.2" onChange={(v) => set("engine", { extraArgs: v })} aria-label="Argumentos extras" />
        </Row>
        <Row stacked title="Caminho do llama-server">
          <TextInput mono value={e.server} onChange={(v) => set("engine", { server: v })} aria-label="Caminho do llama-server" />
        </Row>
      </Card>

      <Card title="Diagnóstico">
        <Row title="Registrar tempos" description="Grava cada formatação em lapida.log, para investigar lentidão.">
          <Toggle checked={draft.general.log} onChange={(v) => set("general", { log: v })} />
        </Row>
        <div className="actions">
          <Btn onClick={() => api.open("log")}>Abrir log</Btn>
          <Btn onClick={() => api.open("folder")}>Abrir pasta do app</Btn>
        </div>
      </Card>
    </>
  )
}
