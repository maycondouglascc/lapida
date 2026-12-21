# Lapida

Selecione um texto em qualquer programa, escolha um modo na caixinha, e um modelo local reescreve o texto no lugar. Feito para transformar ditado (voice-to-text) em mensagem pronta. Tudo roda neste computador, sem internet.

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

**Clique no ícone da bandeja** (ou botão direito > **Configurações…**). A tela tem quatro seções:

- **Geral:** caixinha automática, atalho de teclado (clique e pressione o novo atalho), iniciar com o Windows.
- **Modos:** renomeie, reordene, crie (até 9) e reescreva as instruções de cada modo. O painel **Experimentar** testa um modo antes de salvar.
- **Modelo:** escolha do modelo, placa de vídeo ou só processador, geração acelerada (MTP) e quando liberar a memória.
- **Avançado:** instrução base, parâmetros do motor e log.

As mudanças valem ao salvar (**Ctrl+S**), sem reiniciar o app. Só mudanças de modelo ou motor recarregam o modelo.

Por baixo, tudo fica em `lapida.ini` (opções) e `prompts.json` (modos personalizados; sem ele, valem os modos padrão de `src/prompts.default.json`).

## Stack

| Parte | Tecnologia | Por quê |
|---|---|---|
| App residente | **Rust** + Win32 direto ([`windows-sys`](https://crates.io/crates/windows-sys)), sem framework de UI | Exe de ~480 KB e ~4 MB de memória. Hooks de mouse e teclado, caixinha desenhada com GDI e DWM |
| Motor | [**llama.cpp**](https://github.com/ggml-org/llama.cpp) `llama-server`, build Vulkan | Usa a GPU integrada. Roda como processo filho, ligado só quando preciso |
| Modelo | **Gemma 4 E2B** Q4_0 + rascunho **MTP** | Melhor qualidade em PT e EN no benchmark; o MTP acelera ~20% |
| Tela de configuração | **React 19** + **TypeScript** + **Vite** | Abre numa janela de app do Edge (WebView já presente no Windows) |
| Componentes | [**UI SDK**](https://ui-sdk.dev) (`@ui-sdk/react`, beta) | Comportamento e acessibilidade prontos, sem estilo imposto |
| Visual | Tokens do [**Ant Design**](https://ant.design) v5, em CSS puro (`ui/src/theme.css`) | Cores, raios, alturas e sombras do Ant Design, em versão enxuta. Claro e escuro seguem o Windows |

**Como a tela conversa com o app:** ao abrir as configurações, o `lapida.exe` liga um servidor HTTP em `127.0.0.1` numa porta aleatória e abre o Edge em modo app. A página manda um sinal a cada 3 s; sem sinal por 90 s, o servidor desliga. A API exige um token aleatório num cabeçalho próprio e confere o `Host`, então outros sites abertos no navegador não conseguem usá-la.

## Desempenho medido nesta máquina

i7-1355U, Iris Xe, 32 GB, modelo **Gemma 4 E2B** na GPU integrada, com MTP:

- **App ocioso:** ~4 MB de memória. A tela de configuração só ocupa memória enquanto está aberta.
- **Formatação:** 1,2–4,6 s; mediana ~2,6 s para mensagens de 1–4 frases.
- **Modelo carregado:** ~3,8 GB. Carrega ao abrir o app (~20 s) e sai da memória após 30 min sem uso.
- **Só processador:** ~2,7 GB, carrega em ~7 s, formata em ~4 s.

## Estrutura

```
lapida.exe, lapida.ini
src/              app em Rust (main, hooks, popup, selection, engine, prompts, config, settings)
ui/               tela de configuração (React + UI SDK); ui/dist é servido pelo app
runtime/llama/    llama.cpp (build Vulkan, b13569)        — não versionado
runtime/models/   arquivos .gguf                         — não versionado
bench/            amostras e script de benchmark
```

`lapida.exe --selftest` roda as amostras de `bench/samples.txt` em todos os modos e grava `selftest.md`.

## Compilar

```powershell
cd ui; npm install; npm run build; cd ..
cargo build --release
Copy-Item target\release\lapida.exe .
```

O exe procura o `lapida.ini` na própria pasta e em até 4 pastas acima, por isso a cópia para a raiz.

**Motor e modelo** não estão no repositório (vários GB). Baixe para `runtime/`:

- `llama-server` (build `win-vulkan-x64`) dos [releases do llama.cpp](https://github.com/ggml-org/llama.cpp/releases) em `runtime/llama/`.
- `gemma-4-E2B-it-Q4_0.gguf` e `mtp-gemma-4-E2B-it-Q4_0.gguf` (ggml-org, Hugging Face) em `runtime/models/`.

**Sem Windows SDK:** esta máquina não tem o SDK. Por isso, `.cargo/config.toml` aponta para o linker do MSVC e para bibliotecas geradas em `.sdkshim/`. Com o SDK instalado (Visual Studio Installer > "Windows 11 SDK"), apague `.cargo/` e `.sdkshim/`.

## Limites conhecidos

- A caixinha automática depende do cursor de texto (I-beam) no início da seleção. Em apps que desenham o próprio cursor, use o atalho.
- O VS Code copia a linha inteira com Ctrl+C sem seleção; nesse caso o modo age sobre a linha.
- A área de transferência é restaurada ~0,5 s depois de colar. Formatos especiais (imagens em GDI) podem não voltar.
- O UI SDK está em beta: uma atualização pode mudar APIs. A versão fica travada pelo `package-lock.json`.
