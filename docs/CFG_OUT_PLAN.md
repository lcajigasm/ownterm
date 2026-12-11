# Plan: Dead-Code Elimination (cfg-out cloud deps) para OSS

## Objetivo
Eliminar las dependencias cloud (`firebase`, `cloud_object_*`, `opentelemetry`, billing) del binario OSS para reducir compile time, superficie de ataque y tamaño de binario.

## Análisis de dependencias

### 1. Firebase (`crates/firebase`)
**Usado por:**
- `crates/warp_server_client` (auth/session.rs, auth/mod.rs) — refresh tokens Firebase
- `app/src/server/sync_queue_tests.rs` — test code

**Impacto OSS:** Nulo — el OSS no se conecta a ningún servidor Warp, no hay auth Firebase.

**Estrategia:**
1. Hacer `firebase` opcional en `app/Cargo.toml` y `warp_server_client/Cargo.toml`
2. Crear feature `cloud_objects` que active firebase
3. Gatear imports de firebase con `#[cfg(feature = "cloud_objects")]`

### 2. Cloud Object Crates (`crates/cloud_object_*`)
**Usados por:**
- `app/src/cloud_object/` — todo el sistema de objetos cloud (~50+ archivos)
- `app/src/server/cloud_objects/` — listener y update manager (~3 archivos)
- `app/src/settings/cloud_preferences.rs`, `cloud_preferences_syncer.rs`
- `app/src/settings/ai.rs` — re-exporta cloud object types
- `app/src/workflows/` — re-exporta cloud_object_models
- `app/src/server/server_api/object.rs` — ObjectClient
- `app/src/server/sync_queue.rs`
- `app/src/env_vars/` — re-exporta cloud object types
- `app/src/ai/cloud_environments/` — cloud envs (ya disabled en OSS)
- `app/src/ai/cloud_agent_config/` — cloud agent config (ya disabled en OSS)
- `app/src/tui_onboarding_markers.rs` — serializer
- `app/src/ai/agent_sdk/` — CodeForge, SourceRepo types (~6 archivos)
- `crates/mcp` — cloud_object_models

**Impacto OSS:** Alto — se compilan ~50+ archivos que nunca se usan en OSS.

**Estrategia:**
1. Hacer `cloud_object_*` crates opcionales en app/Cargo.toml
2. Gatear todo el `app/src/cloud_object/` módulo con `#[cfg(feature = "cloud_objects")]`
3. Gatear `app/src/server/cloud_objects/`
4. Gatear re-exports en `app/src/settings/`, `app/src/workflows/`, etc.
5. Para `crates/mcp`, hacer cloud_object_models opcional

### 3. OpenTelemetry
**Usado por:**
- `app/src/tracing/native.rs` — OpenTelemetry layer (~500 líneas)
- `app/src/tracing/child_process.rs` — tracing propagation

**Impacto OSS:** Alto — compila toda la infraestructura de tracing distribuido.

**Estrategia:**
1. Hacer opentelemetry crates opcionales
2. Gatear `app/src/tracing/native.rs` completo con `#[cfg(feature = "cloud_objects")]`
3. Simplificar `app/src/tracing/child_process.rs` sin otel para OSS

### 4. Crash Reporting (Sentry)
**Estado actual:** Ya es opcional con feature `crash_reporting`

**Impacto OSS:** Bajo — ya está gated.

### 5. Autoupdate
**Estado actual:** Ya es disabled en `OWNTERM_OSS_DISABLED_FEATURES`

**Impacto OSS:** Bajo — feature flag disabled, pero el código aún se compila.

---

## Implementación por fases

### Fase A: Firebase (P0)
- [ ] Hacer firebase opcional en app/Cargo.toml
- [ ] Hacer firebase opcional en warp_server_client/Cargo.toml
- [ ] Gatear auth/session.rs y auth/mod.rs de warp_server_client
- [ ] Gatear sync_queue_tests.rs de app
- [ ] Crear feature `cloud_objects` que active firebase
- [ ] Asegurar que warp_server_client compile sin firebase (stub/empty impls)

### Fase B: Cloud Object Crates (P0)

**Estado (2026-12-11):** la feature `cloud_objects` y las deps opcionales ya existen, pero el
gating de call sites sigue incompleto (~2k errores de compile con la feature off). Mientras
tanto `cloud_objects` permanece en `default` de `app/Cargo.toml` para que release/CI
compilen; quitarla de `default` es el siguiente paso tras terminar el checklist.

- [x] Hacer cloud_object_* crates opcionales en app/Cargo.toml
- [ ] Gatear `app/src/cloud_object/` módulo completo
- [ ] Gatear `app/src/server/cloud_objects/`
- [ ] Gatear re-exports en app/src/settings/
- [ ] Gatear re-exports en app/src/workflows/
- [ ] Gatear re-exports en app/src/env_vars/
- [ ] Gatear app/src/tui_onboarding_markers.rs
- [ ] Gatear cloud_environments y cloud_agent_config (ya disabled en OSS)
- [ ] Gatear agent_sdk CodeForge/SourceRepo usage
- [ ] Crear stub types para cuando cloud_objects no está activo

### Fase C: OpenTelemetry (P1)
- [ ] Hacer opentelemetry crates opcionales
- [ ] Gatear app/src/tracing/native.rs
- [ ] Simplificar app/src/tracing/child_process.rs
- [ ] Gatear tracing_opentelemetry integration

### Fase D: Cleanup (P1)
- [ ] Verificar que todo compila en OSS
- [ ] Verificar que todo compila con cloud_objects enabled
- [ ] Medir reducción de compile time
- [ ] Medir reducción de tamaño de binario
- [ ] Actualizar docs/ARCHITECTURE.md y docs/ROADMAP.md

---

## Archivos que necesitan cambios

### app/Cargo.toml (~10 cambios)
- Hacer firebase optional
- Hacer cloud_object_* optional
- Hacer opentelemetry optional
- Crear feature `cloud_objects`
- Actualizar default features si es necesario

### crates/warp_server_client/Cargo.toml
- Hacer firebase optional
- Hacer cloud_object_* optional
- Gatear auth/session.rs y auth/mod.rs

### crates/mcp/Cargo.toml
- Hacer cloud_object_models optional

### app/src/ (gatear módulos)
- cloud_object/ — ~20 archivos
- server/cloud_objects/ — ~3 archivos
- settings/cloud_preferences.rs — re-export
- settings/cloud_preferences_syncer.rs
- server/sync_queue.rs — re-export
- server/server_api/object.rs
- workflows/ — re-exports
- env_vars/ — re-exports
- ai/cloud_environments/ — ya disabled en OSS
- ai/cloud_agent_config/ — ya disabled en OSS
- ai/agent_sdk/ — varios archivos con CodeForge/SourceRepo
- tui_onboarding_markers.rs
- server/ids.rs — re-export cloud_objects::ids

### app/src/tracing/
- native.rs — completo (otel)
- child_process.rs — uso otel

---

## Riesgos
1. **warp_server_client sin cloud_objects**: el server client se usa en OSS para queries que no requieren auth. Necesitamos stubs.
2. **mcp crate sin cloud_object_models**: el MCP crate puede funcionar sin cloud objects si los types necesarios se stubbean.
3. **agent_sdk**: los tipos CodeForge/SourceRepo se usan en el agente local. Si se pueden mantener sin cloud_objects, mejor.

## Prioridad
El P0 de TODO.md es "Plan de cfg-out". Este documento ES el plan. La implementación (Fases A-D) puede seguir en PRs individuales.
