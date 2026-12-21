# Matriz de proveedores · v1

Ejecución UTC 2026-12-18 en Darwin 27.3.0 arm64. Servidor de catálogo OwnTerm Mock v1 sobre loopback.
Consulta el [alcance y los casos pendientes](provider-contracts.md). Cada fila identifica el modelo del catálogo sintético. Las pruebas compartidas de adaptadores se publican aparte para evitar atribuir resultados a otros presets.

| Preset | Modelo exacto | Método simulado | Catálogo | Chat | Streaming | Herramientas | Cancelación | Reanudación |
|---|---|---|---|---|---|---|---|---|
| `anthropic` | mock-anthropic-a | x-api-key y OAuth | simulado | simulado | simulado | simulado | pendiente | pendiente |
| `openai` | mock-openai-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `gemini` | mock-gemini-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `openrouter` | org/mock-openrouter-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `xai` | org/mock-xai-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `groq` | org/mock-groq-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `deepseek` | org/mock-deepseek-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `mistral` | org/mock-mistral-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `together` | org/mock-together-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `fireworks` | org/mock-fireworks-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `perplexity` | org/mock-perplexity-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `azure` | mock-azure-a | api-key | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `ollama` | mock-ollama-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `lmstudio` | mock-lmstudio-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `llamacpp` | mock-llamacpp-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `vllm` | mock-vllm-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `mlx` | mock-mlx-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `localai` | mock-localai-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `jan` | mock-jan-a | Bearer | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `compatible` | mock-compatible-a, mock-compatible-b | Bearer | simulado | simulado | simulado | simulado | simulado | pendiente |
| `anthropic-compatible` | mock-anthropic-compatible-a, mock-anthropic-compatible-b | x-api-key y OAuth | simulado | pendiente | pendiente | pendiente | pendiente | pendiente |
| `openai-responses` | mock-openai-responses-a | Bearer | simulado | simulado | simulado | simulado | pendiente | pendiente |

## Adaptadores que justifican las celdas simuladas de inferencia

Servidor mockito sobre loopback, misma fecha y sistema. Los modelos siguientes son identificadores de prueba, sin conexión a los servicios comerciales.

| Preset | Ruta | Modelo exacto | Credencial simulada |
|---|---|---|---|
| compatible | /v1/chat/completions | test-model | sin clave |
| anthropic | /v1/messages | claude-sonnet-4-6 | OAuth |
| openai-responses | /v1/responses | gpt-5 | Bearer |

## Binarios de prueba

- TUI SHA-256 `4b7b8e7822562413bb28cc1f23af8ee6fc136344ec50f83c42d675ddd3998011`
- warp --lib SHA-256 `da14d5a1f8dacfd99e48d433779ca8a891e76a0b44b28b9f752d4f8a4d35a890`
