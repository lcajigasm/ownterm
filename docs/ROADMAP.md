# OwnTerm — matriz de huecos

OwnTerm es un fork del cliente Warp (Warp Services, Inc.). El núcleo del terminal sigue bajo AGPL-3.0 y MIT. OwnTerm no está afiliado a Warp. Esta matriz compara bloques del cliente upstream con el binario `ownterm` (`Channel::Oss`) en este repositorio. Dónde vive cada mecanismo está en [ARCHITECTURE.md](ARCHITECTURE.md).

El CI de pull request audita la privacidad, prueba el instalador sin red, cubre `ownterm_provider`, ejecuta `cargo check` de `ownterm` y `ownterm-tui` en Linux, macOS y Windows, y corre los tests del agente local, de la política de flags y del arranque del TUI. El workflow de tag publica binarios para macOS (arm64, x86_64 y DMG universal), Linux (x86_64 y arm64) y Windows (x86_64).

## Matriz

| Pri. | Bloque | En OwnTerm ahora | Hueco |
| :--- | :--- | :--- | :--- |
| P0 | Agente local | `ownterm_openai` hace el papel del servicio de agentes: crea la tarea, registra la consulta y los resultados de herramientas, y reconstruye el historial en cada petición. Expone las 5 herramientas locales (`run_shell_command`, `read_files`, `grep`, `file_glob`, `apply_file_diffs`) y las herramientas de servidores MCP locales configurados | No se ha probado contra cada proveedor real. Sin búsqueda web, subagentes ni comandos interactivos de larga duración |
| P0 | Proveedores de IA | Protocolos nativos: OpenAI Chat Completions, OpenAI Responses y Anthropic Messages (API key + OAuth/setup token). Presets locales/abiertos: Ollama, LM Studio, vLLM, llama.cpp, MLX, LocalAI, Jan; cloud BYOK: OpenAI, Anthropic, Gemini (vía OpenAI-compat), OpenRouter, xAI, Groq, DeepSeek, Mistral, Together, Fireworks, Perplexity, Azure. `model=auto` elige por catálogo; «Fetch models» / `models --live` persiste `~/.ownterm/models-cache.json` | Falta adaptador nativo de Google Gemini (`streamGenerateContent`); tests de contrato reales por proveedor |
| P0 | Clave de API | Variable de entorno (`OWNTERM_API_KEY` / `api_key_env`) o Llavero del sistema (macOS Keychain desde Ajustes → Local provider), unificado con `ApiKeyManager` y los endpoints personalizados de Ajustes. Nunca se escribe la clave en `provider.env` | — |
| P0 | Telemetría y crashes | Los macros no evalúan el evento si el canal no puede transmitir. Sentry no arranca sin DSN. El CI ejecuta `script/test_network_denied.sh` con la red denegada | Quedan los tipos y los literales en el fuente |
| P1 | Cuenta, Drive, equipos, billing | Servidor, RTC y Oz apuntan a `127.0.0.1:9`. Los flags de nube, compartir sesión, actualizador, changelog e indexado remoto están apagados. Los menús, la paleta y los Ajustes omiten cuenta, Drive, equipos, referidos, feedback y Slack. El modal de login no se abre. El menú contextual **Share block** está oculto en `Channel::Oss` | El código de esas pantallas sigue en el binario. La lista de conversaciones del panel izquierdo sigue apagada |
| P1 | IA respaldada por servidor | Sugerencia de siguiente comando, sugerencias de prompt, búsqueda de comandos con IA, mensajes de commit, títulos de bloque y voz están apagados porque llamaban al servidor de Warp y sus interruptores se ocultan en Ajustes y la paleta. Renombrar una conversación es local | Ninguna de esas funciones se ha reimplementado sobre el modelo local |
| P1 | Marca | Título de ventana, menús, Ajustes, textos del agente, TUI, primeros pasos y enlaces de ayuda dicen OwnTerm y apuntan a este repositorio | Quedan unos 300 enlaces «Learn more» a `docs.warp.dev`, el texto `--help` de `crates/warp_cli`, y los nombres `TERM_PROGRAM=WarpTerminal` y `WARP_*`, que se mantienen por compatibilidad |
| P2 | Actualizaciones | `script/install-ownterm.sh` baja el archivo de GitHub Releases y comprueba `SHA256SUMS`. La app no descarga nada | No hay updater dentro de la app |
| P3 | Linux y Windows | `.github/workflows/release.yml` compila y publica `ownterm-linux-x86_64.tar.gz`, `ownterm-linux-arm64.tar.gz`, `ownterm-windows-x86_64.zip` y `ownterm-windows-x86_64.tar.gz`, y `ci.yml` verifica los tres sistemas. Scaffolding propio: `script/package-linux-pkg.sh`, `script/generate-winget-manifest.sh`, AppStream metadata y workflow reutilizable `package-linux-and-winget.yml` | Falta cablear el workflow reutilizable en `release.yml`, completar `.rpm`/AppImage/Flatpak y firmas Windows (Scoop/Chocolatey/MSIX) |
| P2 | Licencias de terceros | Los archivos y `OwnTerm.app` incluyen `LICENSE-AGPL`, `LICENSE-MIT` y `THIRD_PARTY_LICENSES.txt` generado con `cargo-about`. «Acerca de» enlaza el repositorio | — |
| P2 | Firma y notarización | Release firma con Developer ID, notoriza y grapa el ticket en `OwnTerm.app` y en el DMG. El tap rechaza bumps sin staple en la `.app` | Los `.tar.gz` / `.zip` de macOS, Linux y Windows no van firmados |

## Siguientes huecos

1. Adaptador nativo de Google Gemini (`streamGenerateContent`); Anthropic Messages y OpenAI Responses ya están en el cliente.
2. Matriz de tests de contrato reales por proveedor (tool-calling, streaming, rate-limit).
3. Limpiar código muerto heredado de pantallas de nube y enlaces `docs.warp.dev` restantes.
4. Terminar empaquetado Linux/Windows (integrar scaffolding en release, Flatpak/AppImage, winget firmado).
