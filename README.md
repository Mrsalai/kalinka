# 🇧🇷 CACHAÇA — Brazilian Performance Lab

Laboratório brasileiro de compatibilidade, desempenho e estabilidade para Windows x64, derivado do [VODKA](https://github.com/skuza-oss/vodka), de **skuza**, e da camada `larp`. O objetivo é melhorar a experiência com uma cópia do título fornecida pelo próprio usuário, preservando os saves e a qualidade visual.

> **Experimental.** A base de trabalho do laboratório é VODKA v0.7.3 (`8ae22b02f19c15bf0da60a8f0d4fb076004e88f7`). Os patches R3 ainda não foram compilados nem validados em gameplay. Esta documentação não significa que o motor do fork já incorpora os patches. Não há release brasileira validada nem promessa de FPS.

[Documentação original em inglês](README.en.md) · [Painel do laboratório](docs/cachaca/index.html) · [Plano de validação](docs/cachaca/VALIDACAO.md) · [Licença](LICENSE)

## Objetivos e estado atual

| Área | Estado |
| --- | --- |
| VRAM, DirectStorage, buffers e perda de dispositivo | Patches experimentais preparados no kit local |
| Frame pacing e reserva de disco | Patches experimentais preparados no kit local |
| Sombra/rastro de veículos com FG | Investigação; PR upstream #1604 apresenta conflitos |
| HUD F9/F10 | Localização parcial, sem acentos no HUD ASCII |
| Launcher em português | O upstream já possui `pt-BR`; revisão da identidade pendente |
| Compilação, testes e benchmarks próprios | Pendentes |

## Requisitos

- Windows 10/11 x64 e CPU x86-64-v3 com AVX2.
- GPU Direct3D 12 com Shader Model 6.6, Resource Binding Tier 3, enhanced barriers e ondas de 32 lanes. DXR para ray tracing por hardware.
- NVIDIA GeForce RTX é a configuração Windows testada pelo upstream. Radeon RDNA 2 ou mais recente tem suporte experimental; Intel permanece sem validação. Alguns modelos Radeon desativam o shader de vidro do carro por incompatibilidades de compilação.
- Direct3D 12 Agility SDK 1.620.2 junto ao executável; demais runtimes conforme recursos selecionados.
- Armazenamento gravável. No nosso kit experimental, 40 GiB livres para a compilação completa e 15 GiB para jogar são margens preventivas, não requisitos oficiais.
- Linux é experimental; veja [o guia original](linux/README.md).

## Instalação e início rápido

**Não incluímos arquivos originais do jogo, assets, saves, caches nem SDKs proprietários.** Forneça sua própria cópia autorizada do título. O projeto é independente da desenvolvedora e da distribuidora do jogo.

Enquanto não houver release validada do CACHAÇA, os nomes de arquivos abaixo são os do projeto original. Obtenha o instalador `VODKA-Setup.exe` ou o ZIP portátil `vodka-win64.zip` e `SHA256SUMS.txt` da mesma release oficial. Compare o SHA-256 antes de executar. Para a versão portátil, extraia em uma pasta separada do jogo, com permissão de escrita.

```powershell
Get-FileHash -Algorithm SHA256 .\vodka-win64.zip
```

Mantenha `vodka-launcher.exe` e `vodka.exe` juntos. Abra o launcher, selecione a pasta do título, instale os runtimes recomendados e configure os gráficos e controles. Para manter as configurações do launcher junto ao executável, crie `vodka-portable.txt` antes da primeira execução; saves existentes não são movidos por isso. O launcher acompanha o idioma do Windows e permite mudar para português em Configurações → Jogo e caminhos → Idioma do launcher. O idioma do jogo é independente.

Se WebView2 estiver ausente, instale/repare o runtime Evergreen. A CLI funciona sem WebView2. Para ver os vídeos de abertura, desligue a opção de ignorar as introduções. O launcher original também permite voltar a releases estáveis elegíveis (a partir de v0.4.15); preserve configurações e shaders personalizados antes de qualquer migração. Não use atualização automática do upstream sobre uma build experimental modificada.

### Linha de comando

Exemplo original adaptado para o perfil experimental de 30 FPS; use uma pasta isolada de dados e cache, fora do repositório e do perfil estável. O script oficial de runtimes verifica hashes e guarda os termos de licença.

```powershell
.\scripts\get-runtimes.ps1 -Components D3D12,FSR,SDL3
$env:LARP_FSR_PATH = Join-Path $PWD.Path 'fsr'
$env:LARP_DATA_DIR = 'C:\git\cachaca-073-portable\lab-data'
$env:LARP_CACHE_DIR = 'C:\git\cachaca-073-portable\lab-cache'
$env:LARP_RESOLUTION = '1920x1080'
$env:LARP_FRAME_RATE = '30'
$env:LARP_UPSCALER = 'fsr'
$env:LARP_UPSCALER_SCALE = 'quality'
$env:LARP_FRAME_GENERATOR = 'fsr'
$env:LARP_FRAME_GENERATION = '2x'
$env:LARP_REFLEX = 'off'
$env:LARP_NO_MODS = '1'
.\vodka.exe config
.\vodka.exe run 'F:\Games\Xbox Series Title\game_scarlett_master.exe' --execute --console series-s
```

Por padrão, o upstream usa `%LOCALAPPDATA%\larp\data` e `%LOCALAPPDATA%\larp\cache`; pastas `data` e `cache` ao lado do executável têm precedência no modo portátil. As variáveis acima isolam o laboratório. Nunca copie um cache antigo para uma versão nova sem conferir compatibilidade; não sobrescreva saves.

### Upscaling e geração de quadros

| Perfil de referência do laboratório | Valor |
| --- | --- |
| Saída / render interno | 1920×1080 / 1280×720 |
| Console | Series S |
| Upscaling | FSR Quality |
| Geração | FSR 2x |
| FPS reais / exibidos (meta) | 30 / aproximadamente 60 |
| Reflex / desfoque de movimento | Desligados |
| Mods e DLSS 5 experimental | Desligados |

FSR e DLSS oferecem upscaling; o upstream também oferece XeSS. Os modos são `native`, `ultra quality`, `quality`, `balanced`, `performance`, `ultra performance`. TAAU original usa 1280×720 em saída Full HD. DLSS Quality usa a mesma resolução interna; DLAA usa resolução nativa quando suportada (experimental em Series S). Pressione F9 para conferir as resoluções efetivas e a estabilidade dos tempos de quadro.

**Teste alternativo:** em RTX compatível, compare DLSS Quality e DLSS FG 2x com Reflex. O upstream integra NVIDIA Streamline e MFG-Unlocker; revise a procedência dos runtimes antes de instalar. XeSS FG 2x também é uma alternativa em NVIDIA/AMD, com reinício. Não altere várias opções no mesmo teste. FG não aumenta o FPS renderizado pelo motor e pode introduzir artefatos ou latência.

### Configuração do PC e mods

A página de configuração do PC do upstream verifica arquivo de paginação, cache NVIDIA, GPU selecionada, HAGS, driver, integridade dos arquivos, remapeadores, overlays, RAM, VRAM e disco. Não aplique alterações globais automaticamente no laboratório. Diagnostique primeiro; não desative o Defender.

Mods `.dll` e `.asi` executam código com as permissões do usuário. Mantenha-os desativados nos testes de referência; `LARP_NO_MODS=1` desabilita mods nativos, mas VISE deve ser desabilitado separadamente. Para ultrawide, o VI-Ultrawide integrado ajusta proporção e HUD; resoluções 16:10 e 21:9 possuem ajustes próprios. Em 16:9, mantenha a configuração padrão.

### Controles e HUD

O upstream oferece mouse nativo 1:1, direção por teclado, controles por veículo, suporte a controles PlayStation e editor em tempo real. Se o controle não responder, confira SDL3 e o modo de entrada; múltiplos remapeadores podem produzir entradas duplicadas. A câmera em primeira pessoa e seu FOV dependem da versão suportada do título.

| Tecla | Função |
| --- | --- |
| F5 | Alternar modo a pé |
| F6 | Bloquear/liberar cursor |
| F7 | Primeira pessoa |
| F8 | Centralização da câmera do veículo |
| F9 | Painel de desempenho |
| F10 | Ajustes gráficos e controles |
| Alt+Enter | Tela cheia sem bordas |

Ajustes detalhados de teclado, pressão parcial de gatilhos e aeronaves permanecem descritos no [README original](README.en.md#native-pc-keyboard--mouse-controls). O HUD F9 permite escalas de 75% a 200% no upstream. A tradução do HUD do CACHAÇA usa inicialmente caracteres ASCII para respeitar o atlas de fontes.

### Pós-processamento

No F10 ou em configurações gráficas, o upstream oferece desfoque de movimento (`motion_blur`), profundidade de campo (`depth_of_field`), vinheta (`vignette`), vinheta de mira/velocidade (`aim_vignette`), bordas escuras (`dark_edges`) e distorção térmica (`heat_haze`). Vários desses ajustes são experimentais e dependem da versão do título. Mantenha os efeitos originais, exceto o desfoque no perfil de referência, até comparar capturas A/B. A vinheta de velocidade não é a mesma coisa que a sombra duplicada do veículo produzida pelo FG.

## Desempenho e diagnóstico

Os benchmarks históricos do VODKA foram medidos pelo upstream em RTX 3070 8 GB + Ryzen 5 7600, Series S, Full HD, DLSS Quality, ray tracing e FG desligado. [Tabelas originais completas](README.en.md#performance). Não são resultados do CACHAÇA, nem previsões para outro computador.

Use F9 para separar FPS reais, FPS apresentados (quando medidos), frametime, 1% low e VRAM. Reproduza a mesma rota em cidade, com cache aquecido, depois compare FSR FG desligado e 2x. Para crashes, preserve `.err`, `.log`, código de saída, eventos do Windows e a configuração exata. Falhas de DirectStorage, zlib ou BCPack podem exigir verificação dos arquivos de origem; não esconda erros de decodificação.

O upstream permite preparar shaders previamente com `vodka.exe prepare-shaders <pasta-do-jogo> --pipelines` e opções `--prepare-mode full`, `balanced` ou `fast`. Não force a preparação em disco com pouco espaço. O primeiro boot pode ser mais longo; preserve o cache compatível.

Para investigação específica de GPU, `LARP_D3D12_DRED=hw` pode acrescentar detalhes de falhas em dispositivos compatíveis, com custo de diagnóstico. Variáveis de tuning e explicação dos relatórios de hitch estão no [guia original](README.en.md#diagnosing-long-frames). Não habilite todos os ajustes simultaneamente.

## Compilação a partir do código-fonte

Instale Rust via rustup, Visual Studio Build Tools com C++ x64, Windows SDK, DXC x64, Node.js 24, pnpm 11 e WebView2. NSIS é necessário somente para o instalador. O toolchain está fixado em `rust-toolchain.toml`. Execute no PowerShell de desenvolvimento:

```powershell
.\scripts\check.ps1 -Scope Runtime
.\scripts\check.ps1 -Scope Launcher
.\scripts\tests\build-release.ps1
.\scripts\build-release.ps1 -SkipInstaller
```

Mantenha os diretórios `target` separados por checkout e os shaders `shader-replace` junto ao executável. O script upstream empacota runtime, launcher e shaders e gera checksums em `dist`. Para teste local com alterações ainda não commitadas, o upstream oferece `-AllowDirty`. O CACHAÇA ainda usa os nomes internos `vodka.exe`, crates `larp-*` e variáveis `LARP_*` por compatibilidade. Não distribua um binário experimental sem código correspondente e validação.

## Comunidade, licença e créditos

Projeto upstream: [VODKA por skuza](https://github.com/skuza-oss/vodka) · [Fluxer do VODKA](https://fluxer.gg/KWtkSeP9) · [Ko-fi do autor original](https://ko-fi.com/skuza) · [Espelho upstream](https://git.gtahub.st/skuza/vodka).

O código derivado é licenciado sob **GPL-3.0-or-later**; preserve a licença e os avisos de terceiros. Se distribuir uma build, disponibilize o código-fonte correspondente completo, scripts de build, shaders e fontes do launcher quando aplicável, conforme a GPL. O nome CACHAÇA identifica apenas o laboratório derivado, não a autoria do motor original. Todos os créditos detalhados dos contribuidores (VIctory, XCL, larp, LarpCity, Darner, GIMZZY, VI-Ultrawide, OceanDrive e demais projetos) estão preservados no [README original](README.en.md#license-and-credits).
