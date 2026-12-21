# Lapida

Selecione um texto em qualquer programa, escolha um modo na caixinha, e um modelo local reescreve o texto no lugar. Feito para transformar ditado (voice-to-text) em mensagem pronta. Tudo roda neste computador, sem internet.

## Baixar e usar

1. Baixe `lapida.exe` e `lapida.ini` na [última release](https://github.com/maycondouglascc/lapida/releases/latest) e coloque os dois na mesma pasta.
2. Baixe o **motor** (`llama-server`, build `win-vulkan-x64`) dos [releases do llama.cpp](https://github.com/ggml-org/llama.cpp/releases) para `runtime/llama/`.
3. Baixe o **modelo** `gemma-4-E2B-it-Q4_0.gguf` e o rascunho opcional `mtp-gemma-4-E2B-it-Q4_0.gguf` (ggml-org, Hugging Face) para `runtime/models/`.
4. Abra `lapida.exe`. Ele fica na bandeja do Windows.

## Como usar

1. Abra `lapida.exe`. Ele fica na bandeja.
2. Selecione um texto com o mouse (arrastando ou com duplo clique). A caixinha aparece acima do cursor.
3. Clique no modo. Em ~3 s o texto é substituído. **Ctrl+Z** desfaz.

Selecionou pelo teclado (Ctrl+A, Shift+setas)? Use **Ctrl+Alt+Espaço** e depois as teclas **1–5**. **Esc** fecha a caixinha ou cancela.

| # | Modo | O que faz |
|---|---|---|
| 1 | Estruturar | Tira vícios de fala, corrige pontuação e organiza em parágrafos |
| 2 | Conciso | Encurta ao essencial |
| 3 | Profissional | Tom formal e educado |
| 4 | Amigável | Tom leve, de colega |
| 5 | PT ⇄ EN | Traduz para o outro idioma (detecta sozinho) |

Se você trocar de janela enquanto ele formata, o resultado não é colado: fica na área de transferência e a caixinha avisa.

## Configurações

**Clique no ícone da bandeja** (ou botão direito > **Configurações…**). Abrir o `lapida.exe` com ele já rodando também abre a janela. São quatro seções:

- **Geral:** caixinha automática, atalho de teclado (clique e pressione o novo atalho), iniciar com o Windows.
- **Modos:** renomeie, reordene, crie (até 9) e reescreva as instruções de cada modo, além das regras gerais que valem para todos. **Experimentar** testa o modo com o modelo antes de salvar.
- **Modelo:** escolha do modelo, placa de vídeo ou só processador, geração acelerada (MTP) e quando liberar a memória.
- **Avançado:** parâmetros do motor, log e atalhos para a pasta do app.

As mudanças valem ao salvar (**Ctrl+S**), sem reiniciar o app. Só mudanças de modelo ou motor recarregam o modelo. **Esc** fecha a janela e pergunta antes de perder alterações.

Por baixo, tudo fica em `lapida.ini` (opções) e `prompts.json` (modos personalizados; sem ele, valem os modos padrão de `src/prompts.default.json`).

## Stack

| Parte | Tecnologia | Por quê |
|---|---|---|
| App residente | **Rust** + Win32 direto ([`windows-sys`](https://crates.io/crates/windows-sys)), sem framework de UI | Exe de ~600 KB e ~4 MB de memória. Hooks globais de mouse e teclado |
| Pílula flutuante | **Direct2D** + **DirectWrite** (`WS_EX_LAYERED` / `UpdateLayeredWindow`) | Alfa pré-multiplicado sem serrilhado, sombra dupla, contraste WCAG AAA e animações suaves entre estados |
| Motor | [**llama.cpp**](https://github.com/ggml-org/llama.cpp) `llama-server`, build Vulkan | Usa a GPU integrada. Roda como processo filho, ligado só quando preciso |
| Modelo | **Gemma 4 E2B** Q4_0 + rascunho **MTP** | Melhor qualidade em PT e EN no benchmark; o MTP acelera ~20% |
| Janela de configurações | **Rust** + **Direct2D** e **DirectWrite** (crate [`windows`](https://crates.io/crates/windows)) | Nativa, no mesmo processo: sem navegador, sem servidor, sem WebView. Abre em ~70 ms. Campos de texto são `EDIT` do Windows |
| Visual | Tokens do [**Ant Design**](https://ant.design) v5 (`src/settings/mod.rs`) | Cores, raios e alturas do Ant Design, desenhados com antialiasing. Claro e escuro seguem o Windows |

## Desempenho medido nesta máquina

i7-1355U, Iris Xe, 32 GB, modelo **Gemma 4 E2B** na GPU integrada, com MTP:

- **App ocioso:** ~4 MB de memória.
- **Configurações:** abrem em ~70 ms e usam ~12 MB a mais enquanto abertas. Ao fechar, o app devolve a memória (~2 MB em uso).
- **Formatação:** 1,2–4,6 s; mediana ~2,6 s para mensagens de 1–4 frases.
- **Modelo carregado:** ~3,8 GB. Carrega ao abrir o app (~20 s) e sai da memória após 30 min sem uso.
- **Só processador:** ~2,7 GB, carrega em ~7 s, formata em ~4 s.

## Estrutura

```
lapida.exe, lapida.ini
src/              app em Rust (main, hooks, popup, selection, engine, prompts, config)
src/settings/     janela de configurações (mod: janela e eventos; view: páginas; gfx: Direct2D; data: .ini e modos)
runtime/llama/    llama.cpp (build Vulkan, b13569)        — não versionado
runtime/models/   arquivos .gguf                         — não versionado
bench/            amostras e script de benchmark
```

`lapida.exe --selftest` roda as amostras de `bench/samples.txt` em todos os modos e grava `selftest.md`.

## Compilar

Pré-requisitos: [Rust](https://rustup.rs/) (`stable`) e Build Tools for Visual Studio com o **Windows SDK**.

```powershell
cargo test
cargo build --release
Copy-Item target\release\lapida.exe .
```

O exe procura o `lapida.ini` na própria pasta e em até 4 pastas acima, por isso a cópia para a raiz.

**Motor e modelo** não estão no repositório (vários GB). Baixe para `runtime/`:

- `llama-server` (build `win-vulkan-x64`) dos [releases do llama.cpp](https://github.com/ggml-org/llama.cpp/releases) em `runtime/llama/`.
- `gemma-4-E2B-it-Q4_0.gguf` e `mtp-gemma-4-E2B-it-Q4_0.gguf` (ggml-org, Hugging Face) em `runtime/models/`.

## Contribuir

Contribuições são muito bem-vindas! Abra uma issue para relatar bugs ou sugerir melhorias, ou envie um pull request garantindo que `cargo test` e `cargo build --release` passem sem avisos.

## Licença

Distribuído sob a licença [MIT](LICENSE).

## Limites conhecidos

- A caixinha automática depende do cursor de texto (I-beam) no início da seleção. Em apps que desenham o próprio cursor, use o atalho.
- O VS Code copia a linha inteira com Ctrl+C sem seleção; nesse caso o modo age sobre a linha.
- A área de transferência é restaurada ~0,5 s depois de colar. Formatos especiais (imagens em GDI) podem não voltar.
- Para conferir o outro tema sem mudar o Windows, abra com `LAPIDA_THEME=light` ou `dark`.
