# Contratos de proveedores

La [matriz v1](provider-matrix.md) registra el alcance de una ejecución con datos sintéticos. Se puede ejecutar cada preset de forma independiente. Los nombres de modelo y las rutas de prueba no son recomendaciones de configuración.

## Reproducción

Compila desde la raíz con las dependencias de desarrollo de la plataforma instaladas.

```sh
cargo build --locked -p warp_tui --bin ownterm-tui
cargo test --locked -p warp --lib --no-run
```

Asigna a `ADAPTER` la ruta del ejecutable de pruebas que Cargo muestra en la línea `Executable unittests src/lib.rs`. El cliente de escritorio no sirve como ejecutable de pruebas.

```sh
python3 -B scripts/test-provider-contracts.py
python3 scripts/provider-contracts.py --preset ollama
python3 scripts/provider-contracts.py --preset anthropic --adapter "$ADAPTER"
python3 scripts/provider-contracts.py --adapter "$ADAPTER"
```

Sin `--adapter` solo se prueban los catálogos. Usa `--tui /ruta/a/ownterm-tui` si la compilación está en otro directorio. La prueba necesita permiso para escuchar en puertos efímeros de 127.0.0.1. No necesita acceso a Internet. Cada proceso se ejecuta en un directorio temporal con un entorno mínimo, `OWNTERM_LOCAL_ONLY=1`, sin proxies heredados ni variables de proveedor del usuario. Los catálogos reciben una credencial sintética por referencia explícita para evitar el acceso al llavero personal. No uses cuentas ni secretos reales.

Para publicar una nueva ejecución completa añade `--write` al último comando y revisa el cambio en Git. Una selección parcial, un test ausente o un error impiden publicar. El informe conserva fechas UTC, sistema y hashes de ambos ejecutables. Las ejecuciones anteriores permanecen en el historial Git. Registra pruebas reales en un informe separado con servidor, versión, modelo exacto, método de clave, OS y evidencia anonimizada por celda.

## Lectura de resultados

- **simulado** indica que el binario o el adaptador Rust obtuvo el resultado con una respuesta sintética. El script comprueba la salida, los headers de autenticación, el número de solicitudes y las rutas de catálogo. Los tests del adaptador comprueban las acciones de texto y herramientas recibidas en streaming. No ejecutan el comando propuesto por el modelo.
- **real** requiere probar el servidor y modelo indicados. Una prueba contra un mock no acredita compatibilidad real.
- **no soportado** requiere evidencia de la limitación en esa versión y modelo.
- **pendiente** significa que aún falta evidencia específica. Una prueba compartida de protocolo puede pasar sin que un proveedor acepte ese modelo o herramienta.

## Cobertura y pruebas que faltan

Todos los presets comprueban perfil, caché vacía sin red, GET con prefijo, autenticación, ID devuelto, error sin cuerpo sensible y conservación del último catálogo tras un fallo. Los dos perfiles personalizados usan procesos, directorios y servidores concurrentes independientes.

| Grupo | Simulación adicional | Pendiente por servidor real |
| --- | --- | --- |
| Ollama, LM Studio, llama.cpp, vLLM, MLX, LocalAI, Jan | Configuración sin clave, catálogo con token sintético, respuesta 401, parada del servidor y acceso a caché | Ejecutar sin clave ni Internet, servidor frío y reinicio, modelo pequeño sin herramientas y otro con herramientas cuando exista |
| OpenAI, Responses, Anthropic, Gemini y Azure | Adaptadores separados de Chat, Responses y Messages. Messages prueba catálogo por clave y OAuth. Azure conserva despliegue y api-version. Gemini usa Chat compatible | Verificar modelos, métodos admitidos, despliegue y versión con servicios reales |
| OpenRouter, xAI, Groq, DeepSeek, Mistral, Together, Fireworks, Perplexity | ID con ruta, respuesta 429 y cabeceras particulares de OpenRouter | Límites, errores específicos y capacidades por modelo |
| compatible y anthropic-compatible | Dos prefijos en paralelo y catálogo ausente con 404. Chat compartido sin clave | Autenticación opcional, aislamiento de perfiles en una misma instalación y catálogo realmente ausente |

Las pruebas del adaptador se seleccionan por nombre exacto en `scripts/provider-contracts.py`. Cada fila ejecuta las de su protocolo. Solo se atribuyen al preset que aparece en el test Rust. La cancelación comprobada interrumpe el flujo después del primer texto e impide herramientas y fallback. La reanudación tras cerrar la aplicación queda pendiente en todas las filas. Para verificarla, interrumpe una respuesta, cierra el cliente, vuelve a abrir la conversación y comprueba el historial y la ausencia de acciones duplicadas.

## Ejecución nativa separada de la matriz simulada

El 18 de diciembre de 2026, en macOS arm64, el binario de desarrollo de OwnTerm 0.13.5 obtuvo el catálogo de Ollama 0.40.23 por loopback sin clave. Con `qwen2.5:0.5b` hubo dos turnos y cuatro respuestas HTTP 200 de Chat Completions, incluidas las continuaciones de herramientas. El modelo intentó ejecutar las expresiones aritméticas como comandos, que terminaron con código 127. Dio 234 para 131 + 103 y 135 al pedirle sumar uno al resultado previo. La conectividad y la inferencia quedaron acreditadas. La segunda respuesta era incorrecta y se detectó una falta de confirmación previa en la TUI.

En la repetición con herramientas desactivadas el mismo modelo respondió 234 y 235. Hubo exactamente dos peticiones de inferencia con estado 200. Este resultado verifica el modo de chat. El permiso de ejecución se comprueba por separado con un proveedor simulado.

El ensayo de chat sin herramientas requiere Ollama y tmux instalados. Su ejecución explícita descarga el modelo de prueba en una carpeta temporal, inicia un servidor de loopback y borra los datos de ese ensayo al terminar. No forma parte de CI ni del arranque del producto.

```sh
python3 -B script/ci/ollama_local.py --download-temporary-model target/debug/ownterm-tui
```

El ensayo verifica dos turnos completos, sin repetición automática ni herramientas. Imprime las respuestas para poder evaluar por separado la calidad del modelo.

## Sesiones interactivas de 0.14.0

El [controlador de sesiones](../scripts/provider_sessions.py) usa una TUI real con tmux, un perfil temporal por ejecución y [respuestas sintéticas](../scripts/provider_streams.py). En macOS requiere sandbox-exec. En Linux debe ejecutarse dentro del espacio de red aislado que usa la integración continua.

```sh
python3 -B scripts/provider_sessions.py --preset ollama --preset lmstudio --preset anthropic --preset openai-responses --preset compatible
```

Durante la preparación de 0.14.0 en macOS ARM64, los cinco perfiles anteriores mostraron texto parcial, cerraron la conexión tras Ctrl+C, respondieron a una nueva consulta en la misma sesión y presentaron una orden para revisión. Escape la rechazó y no apareció el archivo de prueba. Ollama y LM Studio se probaron sin clave. Los otros perfiles usaron credenciales sintéticas. La recuperación abre un turno nuevo y no demuestra reanudación del flujo interrumpido. La matriz v1 conserva el alcance de su ejecución original.
