# OwnTerm — plan para ser nº 1

Documento generado tras revisar competidores (dic 2026) y auditar el árbol fuente de OwnTerm. Actualizado **2026-12-11** contra `v0.13.5` (master) tras auditar el trabajo de proveedores / pesos abiertos (`v0.13.0`–`v0.13.3`) y el scaffolding de empaquetado (`#20`).

**Categoría objetivo:** terminal agentic de escritorio, multiplataforma, con IA de primer nivel **sin cuenta obligatoria**, **sin telemetría** y **BYOK / modelo local** (Ollama, LM Studio, vLLM, endpoints OpenAI/Anthropic/Responses).

**Posicionamiento actual:** fork OSS del cliente Warp (`Channel::Oss`) con agente local (`ownterm_openai`), proveedores en `crates/ownterm_provider`, privacidad auditada en CI. Ya supera a Warp/Mel en “cero cuenta / cero telemetría construida / tráfico solo al endpoint que eliges”. Pierde en profundidad agentic (orquestación, web, voz, memoria de proyecto), workspace visual (Wave), rendimiento puro de emulación (Ghostty) y madurez de empaquetado Linux/Windows.

**Norte de producto:** ser el terminal que un desarrollador elige cuando quiere *el agente de Warp/Mel* con *la soberanía de Ghostty/Wave local* y *la UX de bloques* — y que gane benchmarks de confianza, no solo de features.

Fuentes internas: [README.md](README.md), [docs/ROADMAP.md](docs/ROADMAP.md), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/usage.md](docs/usage.md), [docs/upstream-review.md](docs/upstream-review.md).  
Fuentes externas consultadas: Warp (producto/pricing/privacidad), Wave Terminal (docs AI/widgets/SSH), Mel (features/agent), Ghostty 1.4, iTerm2 3.7 AI, WezTerm/kitty/Tabby/comparativas 2026, Amazon Q CLI (ex-Fig).

---

## 0. Cómo usar este documento

| Prefijo | Significado |
| :--- | :--- |
| **P0** | Bloqueante para reclamar liderazgo en la categoría AI-local/privada |
| **P1** | Necesario para empatar o superar al líder actual de cada eje |
| **P2** | Diferenciador / excelencia |
| **P3** | Deuda, pulido, mantenimiento |
| `[COMP]` | Motivado por un competidor |
| `[CODE]` | Hallazgo de auditoría del código propio |
| `[DOC]` | Documentación o messaging |

Marca ítems con `- [ ]` / `- [x]` al implementar. No borres secciones: reescribe el estado.

### Estado auditado 2026-12-11 — proveedores y pesos abiertos

| Trabajo | Estado real | Evidencia |
| :--- | :--- | :--- |
| Protocolos Anthropic Messages + OpenAI Responses + Chat Completions | **Hecho** (shipped) | `ApiProtocol` en `crates/ownterm_provider`, agente en `ownterm_openai.rs`, docs en `docs/usage.md` |
| Presets locales / open-weight (Ollama, LM Studio, vLLM, llama.cpp, MLX, LocalAI, Jan) + DeepSeek/Mistral/… | **Hecho** (shipped) | presets en `lib.rs`, entradas free en `catalog.json` |
| Fetch `/models` vivo + caché + picker del agente | **Hecho** (shipped `v0.13.3`) | `models_cache.rs`, Settings «Fetch models» |
| Cambio de modelo mid-session + Escape sale del agente | **Hecho** (shipped `v0.13.2`) | |
| Docs `ROADMAP` / `ARCHITECTURE` alineados con protocolos reales | **Hecho** (este commit) | antes mentían «no hay adaptadores nativos Anthropic» |
| Adaptador Gemini nativo | **Pendiente** | solo OpenAI-compat |
| Suite de tests de contrato reales por proveedor | **Pendiente** | |
| cfg-out `cloud_objects` (Phase B) | **A medias / revertido** | ramas `eager-sailor` / `integrate/…` rompían compile; plan en `docs/CFG_OUT_PLAN.md` |
| Empaquetado `.deb`/winget | **A medias** | scaffolding en `#20`; no cableado a `release.yml`; workflow reutilizable falla si se dispara solo |
| Share block / links `docs.warp.dev` | **Parcial** | Share oculto en OSS (este commit); tips/links residuales siguen |

---

## 1. Matriz competitiva (dic 2026)

| Eje | OwnTerm hoy | Warp | Mel | Wave | Ghostty | iTerm2 3.7 | WezTerm / kitty |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Cuenta / login | No | Obligatoria en producto | Backend Mel (créditos o BYOK vía su servidor) | No | No | No | No |
| Telemetría | No se construye (OSS) | On por defecto, opt-out | Producto comercial | On por defecto, opt-out | Ninguna | Opcional | Ninguna |
| Agente integrado | Sí, local → tu endpoint | Sí, metered + cloud | Sí, orquestación multi-agente | Chat AI + tools ficheros; **ejecución de comandos “coming soon”** | No (pares con CLIs) | AI Chat + orquestación de sesiones | No nativo |
| BYOK / local | Fuerte (presets + Anthropic Messages + Responses + Ollama…) | Limitado / enterprise BYOLLM | Free = tu key **pero** inferencia vía backend Mel | Excelente (waveai.json, Gemini nativo, Responses) | N/A | Sí (chat) | N/A |
| Bloques / UX moderna | Heredada de Warp | Referencia | Bloques + review + editor | Widgets, preview, web, editor | Prompt del shell | Clásica + AI overlay | Clásica / scriptable |
| SSH / remoto | Shell + TUI SSH; sin host manager rico | Warpify / cloud agents | SSH + agente en sesión | Durable SSH + editor remoto + `wsh` | Shell integration | Maduro + tmux-CC | SSH domains / mux |
| Multi-agente | No (flags cloud apagados) | Cloud/local agents, Factories | `/orchestrate-agent`, CLI workers | No al nivel Mel | No | Orquestación multi-sesión | Automatización CLI |
| Web search agente | No | Sí (producto) | Sí | Vía contexto/web widget | N/A | Según modelo/tools | N/A |
| Performance VT | WarpUI/GPU (pesado) | Similar | — | — | **Líder 2026** (parser, scrollback comprimido) | Muy bueno macOS | Muy bueno |
| Empaquetado | DMG notarizado, brew, tar.gz Linux/Win | Instaladores maduros | Desktop 3 OS | 3 OS | macOS/Linux (Win WIP) | Solo macOS | 3 OS + BSD |
| Código abierto cliente | Sí (AGPL/MIT fork) | Cliente AGPL; servicios cerrados | “Open source: planned” | Sí | Sí MIT | Sí | Sí |

### Lectura estratégica

1. **Warp** es el líder de “agente en el terminal” (precio, compliance, Drive, Factories). OwnTerm ya gana en privacidad y coste recurrente; debe empatar en *calidad del agente* y en features de productividad que hoy están apagadas porque eran cloud.
2. **Mel** es el rival más cercano en *ambición agentic* (equipo de agentes, approvals, memoria, review, MCP-as-server). Su debilidad: el cerebro pasa por su backend. OwnTerm debe ofrecer **orquestación 100 % local**.
3. **Wave** gana en *workspace* (preview, web, SSH durable, `wsh`) y en configuración AI flexible; pierde si quieres un agente que ejecute shell con el rigor de Warp. OwnTerm debe absorber lo mejor del workspace **sin** traicionar el modelo de bloques.
4. **Ghostty / WezTerm / kitty** ganan en emulación, peso y scriptabilidad. OwnTerm no los derrota siendo “más ligero mañana”; los derrota siendo el mejor *agente + terminal* y cerrando gaps de VT/protocolos/imágenes.
5. **iTerm2** en macOS ya tiene orquestación AI de sesiones. OwnTerm debe igualar “ver y controlar paneles” en las tres plataformas.
6. **Termius / Amazon Q CLI / Tabby** atacan nichos (SSH sync, autocomplete overlay, host manager). Cubrir autocomplete de calidad y un gestor SSH local evita fugas de usuarios.

---

## 2. Cambios de producto para ser nº 1

### 2.1 Agente local de clase mundial — P0 / P1 `[COMP:Warp,Mel,iTerm2]`

- [ ] **P0** Suite de pruebas de integración reales por proveedor: Anthropic Messages, OpenAI Chat, OpenAI Responses, Gemini (vía OpenAI-compat y nativo si se añade), Ollama, LM Studio, vLLM, OpenRouter, Groq, Azure. Cobertura de tool-calling, streaming, errores, rate-limit y retry-without-tools. (`docs/ROADMAP.md` lo marca abierto.)
- [ ] **P0** Herramienta de **búsqueda web opcional y explícita** (opt-in, URL allowlist, sin telemetría OwnTerm): el usuario elige provider (Brave/Serper/local proxy) o la desactiva. Mel/Warp la tienen; OwnTerm no.
- [ ] **P0** **Comandos interactivos / de larga duración**: PTY interactivo, REPLs, servidores de desarrollo, seguimiento de logs — paridad con el agente Warp (“run, monitor, manage long-running commands”).
- [ ] **P0** **Subagentes / orquestación local**: un lead agent que abre paneles/workers, reparte tareas y agrega resultados **sin** cloud (`/orchestrate` estilo Mel, orquestación de sesiones estilo iTerm2 3.7). Hoy `OWNTERM_OSS_DISABLED_FEATURES` apaga vistas y cloud agents.
- [ ] **P1** Modo autónomo con políticas de aprobación configurables (lectura libre / escritura y shell con ask / deny; comandos irreversibles siempre ask) — paridad Mel.
- [ ] **P1** Memoria de proyecto local (`~/.ownterm/memory/<project>/`) que el system prompt inyecta; sin sync cloud.
- [ ] **P1** Adjuntos de imagen / visión end-to-end en el agente (modelos con `vision` en el catálogo `auto`). Wave ya declara `images`/`pdfs` en capabilities.
- [ ] **P1** Compacción / resumen de conversaciones largas (hoy hay trim por `OWNTERM_MAX_HISTORY_CHARS`, no “compact intelligently”).
- [ ] **P1** Reimplementar sobre el modelo local las features AI apagadas por ser server-backed: next-command, prompt suggestions, AI command search, mensajes de commit, títulos de bloque, voz (`docs/ROADMAP.md` P1).
- [ ] **P1** Computer Use / captura de pantalla local opt-in (upstream existe; OSS lo desactiva vía flags).
- [ ] **P2** OwnTerm como **servidor MCP** (exponer el agente a Cursor/VS Code/otros) — Mel ya lo anuncia.
- [ ] **P2** Panel de code review con diffs acumulados + comentarios → agente (Mel/Warp).
- [ ] **P2** Skills/rules locales de primer nivel (AGENT.md, CLAUDE.md, `.cursor/hooks.json` ya parcialmente; UX de descubrimiento y validación).
- [ ] **P2** Fallback multi-proveedor automático ante 429/5xx (Mel “cross-provider fallback”).
- [ ] **P2** Routing `auto` más inteligente: calidad vs precio, preferencia local-first, preferencia “reasoning”/`code`, actualización viva del `catalog.json` desde `/models` + precios OpenRouter.
- [ ] **P3** Límites configurables UI para `MAX_TOOL_OUTPUT_CHARS`, `MAX_ATTACHMENT_CHARS`, timeout idle (hoy constantes en `ownterm_openai.rs`).

### 2.2 Proveedores y protocolos — P0 / P1 `[COMP:Wave,Mel]` `[CODE]`

- [x] **P0** Actualizar [docs/ROADMAP.md](docs/ROADMAP.md) y [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): el código **ya** tiene `ApiProtocol::AnthropicMessages` y `OpenAiResponses` (`crates/ownterm_provider`, `docs/usage.md`). ✅ Alineados 2026-12-11; Gemini nativo sigue como hueco.
- [x] **P0** Presets y protocolos para modelos de **pesos abiertos / locales** y BYOK multi-proveedor. ✅ Shipped `v0.13.0`–`v0.13.3`: Anthropic (API + OAuth/setup token), OpenAI Chat/Responses, Ollama/LM Studio/vLLM/llama.cpp/MLX/LocalAI/Jan, DeepSeek, Mistral, OpenRouter, Groq, xAI, Gemini-compat, Azure, Together, Fireworks, Perplexity; caché live `/models`; selector de agente con catálogo real.
- [ ] **P1** Adaptador **Google Gemini nativo** (`streamGenerateContent`), no solo el proxy OpenAI-compat — Wave lo ofrece como `google-gemini`.
- [ ] **P1** Capabilidades por modelo anunciadas al UI y al agente (`tools`, `vision`, `reasoning`, `pdfs`) como Wave `ai:capabilities`.
- [ ] **P1** Thinking / reasoning levels configurables (`low|medium|high`) en el form de provider.
- [ ] **P1** Almacenamiento seguro de secretos en **Linux (Secret Service / libsecret) y Windows (Credential Manager)** con la misma UX que Keychain; hoy el copy habla casi solo de Keychain macOS.
- [ ] **P1** Perfiles AI múltiples conmutables (como modos de `waveai.json`), no un solo `provider.env`.
- [ ] **P2** Presets NanoGPT, Together, Fireworks, Perplexity ya listados en usage — verificar tool-calling y documentar límites reales.
- [ ] **P2** Test de conexión + latencia + tokens/s en Settings (métricas locales, nunca enviadas).
- [ ] **P3** Validación estricta de que claves nunca se loguean (redacción ya mejorada en sync upstream; tests de regresión).

### 2.3 Privacidad y confianza (moat) — P0 `[COMP:todos]`

- [ ] **P0** Página pública “Privacy by construction”: qué NO se envía, diagrama de red, enlace al audit script y al workflow `audit-services.yml`.
- [ ] **P0** Network log local opcional (estilo Warp Network Log) que muestre **solo** destinos de este proceso — prueba social de soberanía.
- [ ] **P0** Mantener y endurecer `scripts/audit-ownterm-privacy.sh` + `script/test_network_denied.sh` (nuevos anclajes si aparecen rutas).
- [x] **P1** Eliminar o enmascarar en OSS el menú contextual **Share block** y cualquier UI de Drive/equipos/billing que aún se renderice (`docs/ROADMAP.md`). ✅ Share block oculto en OSS (`app/src/terminal/view.rs`, 2026-12-11). Drive/billing/cuentas ya gated por flags OSS + auth state; pantallas muertas siguen en el binario (ver §3.1).
- [ ] **P1** Sustituir ~cientos de enlaces "Learn more" a `docs.warp.dev` por docs OwnTerm o ocultarlos en OSS (auditoría ~745 hits relacionados marca/servidor en app/tui). ✅ **Parcial**: Settings/Privacy/About y varios flujos OSS ya omiten cuenta/Drive/billing. ❌ `app/src/ai/agent_tips.rs` **sigue** con URLs `docs.warp.dev` sin filtro OSS (claim anterior era incorrecto). Queda barrido sistemático + sustitución por docs OwnTerm.
- [ ] **P1** Política clara de redacción de secretos **on by default** para prompts al modelo (upstream: redaction mejorada; OwnTerm debe default-on en OSS).
- [ ] **P2** Modo “airgap”: deny-list de DNS/hosts no loopback excepto el `base_url` del provider.
- [ ] **P2** SBOM + firma de artefactos Linux/Windows; provenance SLSA en releases.
- [ ] **P3** Limpiar literales/tipos de telemetría muertos del binario (roadmap: “quedan tipos y literales”).

### 2.4 Terminal UX y workspace — P1 / P2 `[COMP:Warp,Wave,Mel]`

- [ ] **P1** Rehabilitar **lista de conversaciones** del panel (hoy apagada en OSS) con almacenamiento **solo local**.
- [ ] **P1** Workflows / notebooks / prompts / env-sets locales con UX Drive-like **sin nube** (Mel Drive / Warp Drive offline). Ya hay `~/.ownterm/workflows`; falta notebooks, env sets, team-less sharing vía git/carpeta.
- [ ] **P1** Gestor SSH local: hosts, keys, reconnect durable (Wave). No reintroducir `SshRemoteServer` cloud.
- [ ] **P1** Preview inline de markdown/imagen/PDF/CSV y editor de ficheros (Wave) reutilizando `crates/editor` / markdown ya en el árbol.
- [ ] **P2** Widget/web embebido opt-in (Wave) detrás de flag, sin analytics.
- [ ] **P2** Launch configurations / tab configs (Mel `.toml`, Warp launch configs) — verificar paridad OSS.
- [ ] **P2** Broadcast input a paneles (kitty/WezTerm/Warp synced inputs).
- [ ] **P2** Clickable paths → abrir en editor del sistema o panel (Mel/Warp).
- [ ] **P2** Chips de contexto (git, runtime, cwd) pulidos y documentados.
- [ ] **P3** Importadores: temas Ghostty/Alacritty/WezTerm (ya hay algo de Alacritty flags), keybindings iTerm2.

### 2.5 Emulación, rendimiento, protocolos — P1 / P2 `[COMP:Ghostty,kitty,WezTerm]`

- [ ] **P1** Benchmarks públicos vs Ghostty 1.4 / WezTerm / kitty (throughput `cat`, resize con scrollback, idle RSS, cold start). Publicar números honestos.
- [ ] **P1** Scrollback grande eficiente (compresión o paging; Ghostty comprime 70–90 %).
- [ ] **P1** Kitty graphics protocol + imágenes iTerm2/Sixel donde falte paridad.
- [ ] **P2** Mejor convivencia con tmux/zellij (documentar límites de blocks/hooks; Ghostty gana aquí al no secuestrar el prompt).
- [ ] **P2** Ligatures, emoji, fractional scaling crisp en Linux (Ghostty 1.4 EGL).
- [ ] **P2** Quick terminal / hotkey window (iTerm2/Ghostty).
- [ ] **P3** Reducir peso del binario: features cloud compiladas fuera del OSS (`firebase`, `cloud_objects`, billing) vía `cfg` / workspace features.

### 2.6 Autocomplete y “smart terminal” — P1 `[COMP:Warp,Amazon Q,Termius]`

- [ ] **P1** Completions de flags/args offline de alta calidad (specs estilo fig/autocomplete, 100 % local).
- [ ] **P1** Corrección de typos / missing flags sin servidor.
- [ ] **P2** History search rico (exit code, cwd, branch, timestamp) — Warp Rich History, local DB.
- [ ] **P2** PageUp/PageDown en menús de sugerencias (TODOs en `app/src/terminal/input.rs`).

### 2.7 Distribución y plataformas — P0 / P1 `[CODE]` `[COMP:Wave,Ghostty]`

- [ ] **P0** Paquetes **`.deb` / `.rpm` / AppImage / Flatpak** propios (sin repos/claves Warp). Roadmap P3 hoy; para liderazgo Linux es P0/P1.
  ✅ **Progreso**: `packaging/appdata/dev.ownterm.OwnTerm.appdata.xml` creado (AppStream metadata). `script/package-linux-pkg.sh` creado (genera .deb + .rpm). `.github/workflows/package-linux-and-winget.yml` creado (CI job para .deb/winget). Falta: .rpm build con dependencias, AppImage/Flatpak, integración en release.yml.
- [ ] **P0** **winget / Scoop / Chocolatey / MSIX** firmado en Windows.
  ✅ **Progreso**: `script/generate-winget-manifest.sh` creado (genera winget YAML). `.github/workflows/package-linux-and-winget.yml` incluye job `winget` para CI. Falta: Scoop/Chocolatey/MSIX, firma de código.
- [ ] **P1** Updater in-app **opt-in** que solo hable con GitHub Releases + verificación `SHA256SUMS` (hoy deliberadamente ausente).
- [ ] **P1** Firma de `.tar.gz`/`.zip` o al menos attestations; roadmap: solo DMG/app stapled.
- [ ] **P1** Homebrew Linux / nix flake / AUR oficiales.
- [ ] **P2** CI de “smoke GUI” mínimo en macOS/Linux además del TUI.
- [ ] **P2** Instalador Windows con PATH y asociar como terminal por defecto.
- [ ] **P3** Universal Linux arm64 desktop packaging (además del tar.gz).

### 2.8 Marca, docs, comunidad — P1 `[DOC]`

- [ ] **P1** Landing que compare OwnTerm vs Warp/Mel/Wave en privacidad con tabla verificable.
- [ ] **P1** Docs de migración desde Warp, Wave, iTerm2, Ghostty+Claude Code.
- [ ] **P1** Galería de screenshots GUI (hoy el README enfatiza TUI bajo Xvfb).
- [ ] **P1** Changelog orientado a usuario (no solo tags).
- [ ] **P2** Discord/Forum + plantillas de bug con checklist de privacy.
- [ ] **P2** Demostraciones “agent offline” reproducibles.
- [ ] **P3** i18n real (comparativa Softwr señala falta de i18n en Warp; oportunidad).

### 2.9 Equipos sin traicionar el modelo — P2 `[COMP:Warp,Mel]`

- [ ] **P2** Colaboración **vía git/carpeta compartida** (workflows, rules, memory) en lugar de Warp Drive cloud.
- [ ] **P2** Session sharing local (LAN/Tailscale) cifrado, opt-in — no servidores OwnTerm.
- [ ] **P3** No construir billing propio; el “precio” es el del provider del usuario (mensaje claro vs Warp $20/$200 y Mel Pro/Max).

---

## 3. Auditoría de código — mejoras internas

### 3.1 Deuda estructural del fork — P0 / P1 `[CODE]`

- [ ] **P0** Plan de **cfg-out / dead-code elimination** para módulos cloud en el binario OSS: `firebase`, `cloud_object_*`, billing UI, shared sessions, Oz/Factories. Hoy siguen en `app/Cargo.toml` y engordan compile times y superficie de ataque. ✅ **Intento Phase B (2026-12-10/11) revertido**: gating incompleto en `eager-sailor` rompía compile aunque `cloud_objects` estuviera en `default`. Hoja de ruta viva en [docs/CFG_OUT_PLAN.md](docs/CFG_OUT_PLAN.md); no reaplicar sin compilar OSS **sin** el feature.
- [ ] **P0** Revisar `OWNTERM_OSS_DISABLED_FEATURES` (`app/src/features.rs`): muchas features útiles podrían **reimplementarse localmente** en vez de quedar apagadas para siempre (AgentView conversation list, AmbientAgents sin RTC, etc.).
- [ ] **P1** Dividir `app/src/ai/agent/api/ownterm_openai.rs` (~2572 líneas) en módulos: protocols (chat/anthropic/responses), history, tools, streaming, config. Extraer a `crates/ownterm_agent` para tests sin levantar toda `app`.
- [x] **P1** Alinear docs (`ROADMAP`, `ARCHITECTURE`) con la realidad de protocolos Anthropic/Responses. ✅ 2026-12-11.
- [ ] **P1** Inventario y eliminación de UI muerta: `share_block_modal`, pantallas Drive, login modal paths, resource center Warp.
- [ ] **P2** Sustituir `TERM_PROGRAM=WarpTerminal` / env `WARP_*` solo donde la compatibilidad lo exija; documentar la matriz de compatibilidad.
- [ ] **P2** `crates/warp_cli` `--help` y branding OwnTerm.
- [ ] **P3** Sincronización upstream (`upstream-sync.yml`): playbook para adoptar mejoras de agente **sin** reabrir cloud; checklist en cada PR de sync.

### 3.2 Calidad, tests, CI — P1 `[CODE]`

- [ ] **P1** Ampliar `ownterm_openai_tests.rs` con fixtures SSE reales (Anthropic, Responses) y property tests de historial/tool pairing.
- [ ] **P1** Tests de `auto` router con catálogo mock y fallos de red (`crates/ownterm_provider/src/auto.rs`).
- [ ] **P1** Golden tests del form Settings provider (`ownterm_provider_form.rs` ~1100 líneas).
- [ ] **P1** Job CI “provider contract” opcional (secrets) semanal contra APIs reales.
- [ ] **P2** Reducir `#[ignore]` / TODO de Windows en `input_tests.rs` (`CORE-3626`).
- [ ] **P2** Métricas de tiempo de `cargo check -p ownterm` / nextest en CI para detectar regresiones de compile.
- [ ] **P3** Coverage selectivo de `crates/ownterm_provider` al 90 %+ en líneas críticas (resolve URL, key never on disk).

### 3.3 Seguridad y robustez del agente — P0 / P1 `[CODE]`

- [ ] **P0** Matriz de approvals por herramienta (shell/edit/MCP) con defaults seguros; auditar que MCP write tools siempre confirman.
- [ ] **P0** Sandbox / working-directory jail opcional para el agente (no escribir fuera del project root sin ask).
- [ ] **P1** Timeouts y cancelación cooperativa en todas las tool calls; probar cancel mid-stream.
- [ ] **P1** Manejo uniforme de tool calls malformados / truncados (ya hay notices; unificar telemetría local de errores).
- [ ] **P1** Límites de profundidad de tool loop y de tokens para evitar runaway costs en APIs de pago.
- [ ] **P2** Policy pack enterprise-local (JSON) para empresas air-gapped sin SaaS.
- [ ] **P2** Fuzz del parser de tool arguments (`agent_tools.rs`).

### 3.4 Performance y arquitectura UI — P1 / P2 `[CODE]`

- [ ] **P1** Profiling de arranque OSS (cold start vs Ghostty/Wave); lazy-load de settings/AI.
- [ ] **P1** Revisar deadlocks documentados de `TerminalModel::lock` en rutas del agente OSS.
- [ ] **P2** Reducir trabajo en hot path de render cuando Agent Mode está idle.
- [ ] **P2** Evaluar feature `minimalist_ui` / zen mode como default OSS para sensación “ligera”.
- [ ] **P3** Limpiar TODOs heredados no aplicables (session sharing, credits purchase, voltron) en paths OSS o guardarlos con `cfg`.

### 3.5 Empaquetado y supply chain — P1 `[CODE]`

- [ ] **P1** Reemplazar scripts de `.deb`/`.rpm` que aún asumen repo Warp.
  ✅ **Progreso**: Scripts propios creados en `script/package-linux-pkg.sh` (sin repos Warp, sin claves de terceros). CI workflow `.github/workflows/package-linux-and-winget.yml` genera .deb y winget manifest. Falta: integración en release.yml, `.rpm` con build-deps.
- [ ] **P1** Attestations GitHub + cosign en release.yml.
- [ ] **P2** Reproducible builds documentados.
- [ ] **P2** `cargo deny` / audit en CI además del privacy audit.
- [ ] **P3** Separar binarios `ownterm` (GUI) y `ownterm-tui` en crates features más finas para distros headless.

### 3.6 DX del propio repo — P2 `[CODE]`

- [ ] **P2** `CONTRIBUTING` OwnTerm-first (hoy mezcla herencia Warp): cómo añadir preset, tool, test de privacy.
- [ ] **P2** Ejemplo mínimo “añade una tool local” en docs.
- [ ] **P2** Skill/agent docs internas alineadas con el fork (no asumir Warp servers).
- [ ] **P3** Catalogar crates que OwnTerm nunca usará y marcarlas `publish = false` / excluir del default members si es viable.

---

## 4. Backlog priorizado (secuencia sugerida)

### Fase A — Credibilidad nº 1 en privacidad + agente usable (4–8 semanas)

1. Docs honestas (roadmap/architecture vs Anthropic/Responses). ✅
2. Matriz de tests de proveedores reales + contratos CI.
3. Ocultar Share/Drive/billing residual; sustituir links warp.dev críticos. ✅ Share OSS; links tips aún pendientes.
4. Approvals + jail de proyecto + web search opt-in.
5. Long-running / interactive commands.
6. Secret store Linux/Windows.
7. Landing + privacy page + network log local.

### Fase B — Paridad agentic con Mel/Warp sin nube (2–4 meses)

1. Subagentes / orquestación multi-panel local.
2. Conversation list + memoria de proyecto + compactación.
3. Reimplementar next-command / suggestions / commit messages / voice sobre modelo local.
4. Vision/PDF attachments.
5. MCP server mode + review panel.
6. `auto` router local-first + multi-provider fallback.
7. Extraer `ownterm_agent` crate; cfg-out cloud deps.

### Fase C — Superar Wave/Ghostty en su terreno (paralelo)

1. SSH durable + file preview/editor.
2. Workflows/notebooks/env sets locales tipo Drive.
3. Benchmarks + scrollback + Kitty graphics.
4. Completions offline clase Fig/Warp.
5. deb/rpm/flatpak/winget + updater opt-in firmado.

### Fase D — Moats

1. Airgap mode + policy packs.
2. Colaboración git-native / LAN share.
3. i18n + onboarding impecable.
4. Programa de bug bounty privacy.
5. Demostrar en public benchmarks “same agent quality, zero account”.

---

## 5. Criterios de “somos nº 1” (definición de hecho)

No basta con más checkboxes. OwnTerm es nº 1 en su categoría cuando se cumplan **todos**:

1. **Agente:** en tareas de coding terminal típicas, calidad ≥ Warp Agent / Mel en BYOK, con orquestación local documentada.
2. **Privacidad:** cero cuenta, cero telemetría construida, audit CI verde, network log demuestra solo endpoint del usuario; review externo independiente citado.
3. **Plataformas:** macOS (notarizado), Linux (deb/rpm/flatpak), Windows (winget) con instalación en < 3 minutos.
4. **Workspace:** SSH + preview/editor + workflows locales cubren el 80 % de lo que Wave usa a diario.
5. **Emulación:** no ser el más lento del grupo GPU en benchmarks públicos (top-3 throughput/RSS).
6. **Trust:** docs alineadas con el código; roadmap no miente; upstream sync no reintroduce cloud.
7. **Adopción:** evidencia cualitativa (migraciones Warp/Mel/Wave) y cuantitativa (releases, issues, brew installs) — meta de producto a instrumentar **solo localmente** o vía GitHub stars/downloads, nunca telemetría de producto.

---

## 6. No-objetivos (para no diluir el moat)

- No reconstruir Warp Drive cloud, billing, SSO SaaS ni Factories alojadas.
- No reactivar telemetría “anónima” por presión de product analytics.
- No depender de un backend OwnTerm para inferencia (eso nos convertiría en Mel).
- No perseguir feature-paridad con IDE agents (Cursor/Codex) fuera del terminal; sí interoperar vía MCP.
- No romper compatibilidad de bloques/hooks sin migración clara.

---

## 7. Índice rápido de archivos tocados por esta estrategia

| Área | Rutas clave |
| :--- | :--- |
| Agente local | `app/src/ai/agent/api/ownterm_openai.rs`, `ownterm_openai_tests.rs`, `app/src/ai/agent/api/impl.rs` |
| Proveedores | `crates/ownterm_provider/**`, `app/src/settings_view/ownterm_provider_form.rs` |
| Flags OSS | `app/src/features.rs` |
| Privacidad | `scripts/audit-ownterm-privacy.sh`, `app/src/bin/oss.rs`, `crates/warp_tui/src/bin/oss.rs`, `crates/warp_core/src/channel/` |
| Workflows | `crates/ownterm_provider/src/workflows.rs` |
| Release | `.github/workflows/release.yml`, `script/install-ownterm.sh`, `script/package-macos-dmg.sh` |
| Docs a corregir | `docs/ROADMAP.md`, `docs/ARCHITECTURE.md`, `README.md` |

---

*Fin del plan. Actualizar este fichero conforme se cierren ítems; la verdad operativa sigue viviendo también en `docs/ROADMAP.md` (huecos vs upstream) — este TODO.md es la visión competitiva + auditoría interna para liderazgo de categoría.*
