# OwnTerm y el cliente de origen

[TODO.md](../TODO.md) es la lista única de trabajo pendiente. Ahí se mantienen las prioridades, los criterios de aceptación y las pruebas que faltan. Esta página resume las diferencias de producto para quien viene de Warp. Consulta la [arquitectura](ARCHITECTURE.md) para localizar cada componente.

OwnTerm es un fork independiente del cliente de Warp Services, Inc. Conserva el núcleo de terminal, el editor y las atribuciones del proyecto original. La aplicación gráfica se llama `ownterm` y la interfaz de consola `ownterm-tui`. Ambas se distribuyen en el canal OSS.

| Área | Comportamiento de OwnTerm | Evidencia y límites |
| --- | --- | --- |
| Terminal | La shell, el historial, los bloques y los workflows locales se usan sin cuenta ni modelo. | [Pruebas de shell](gui-shell-matrix.md), [workflows](workflow-format.md) y [TUI por SSH](TUI-SSH.md). |
| Cuenta, equipos y Drive | La sesión local prescinde del inicio de sesión, la facturación, la sincronización de Drive, los referidos y la colaboración alojada. | [Entradas de la interfaz](OSS-SURFACES.md). Aún se enlazan [dependencias heredadas](dependency-extraction.md). |
| Red | Los servicios alojados están desactivados en el canal OSS. Las órdenes de la shell, los hooks y MCP pueden usar la red por su cuenta. | [Inventario](SERVICES.md) y controles de aislamiento en CI. |
| Modelos | El usuario configura el destino. Se admiten OpenAI Chat Completions, OpenAI Responses y Anthropic Messages. Gemini usa la interfaz compatible. Auto se limita a los proveedores autorizados. | [Matriz por proveedor](provider-matrix.md) y [pruebas locales y simuladas](provider-contracts.md). |
| Credenciales | Se admiten referencias a variables de entorno y el llavero de macOS desde Ajustes. Se puede usar un servidor local sin clave. | [Precedencia y configuración](usage.md#choosing-credentials-and-profiles). |
| Agente | El adaptador local mantiene la conversación y gestiona las herramientas. El usuario puede excluir campos y herramientas. Las funciones de sugerencias que dependían del servidor de Warp siguen desactivadas. | [Revisión del contexto](usage.md#reviewing-agent-context), [reglas](usage.md#project-instructions) y [datos locales](local-storage.md). |
| Actualización | La aplicación no descarga actualizaciones. El instalador comprueba el manifiesto y su procedencia. La ruta heredada requiere una decisión explícita. | [Instalación](usage.md#install-or-update) y [verificación de versiones](release-verification.md). |
| Distribución | El flujo de publicación incluye empaquetado para Linux y manifiestos de WinGet. La firma de macOS y la atestación del manifiesto se verifican por separado. | [Flujo de publicación](../.github/workflows/release.yml). Las pruebas de paquetes de ejemplo no certifican una versión publicada. |

Para cambiar desde Warp, sigue la [guía de migración](MIGRATION.md). Los identificadores internos como `WARP_SESSION_ID` se conservan por compatibilidad con la integración de shell.
