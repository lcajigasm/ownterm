"""Offline catalog contracts and existing adapter tests. Never call vendor hosts."""
import argparse
import concurrent.futures
import contextlib
import datetime
import hashlib
import http.server
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[1]
MATRIX = ROOT / "docs/provider-matrix.md"
LOCAL = set("ollama lmstudio llamacpp vllm mlx localai jan".split())
GATEWAYS = set("openrouter xai groq deepseek mistral together fireworks perplexity".split())
CUSTOM = {"compatible", "anthropic-compatible"}
CHAT = "OpenAiChatCompletions"
MESSAGES = "AnthropicMessages"
RESPONSES = "OpenAiResponses"
TESTS = {
    CHAT: ["streams_text_and_a_tool_call_from_an_sse_endpoint",
           "retries_without_tools_when_the_model_rejects_them",
           "stopping_after_partial_text_never_dispatches_a_tool_or_falls_back",
           "provider_http_failures_never_finish_successfully"],
    MESSAGES: ["anthropic_messages_streams_text_and_tool_use_with_claude_oauth_token",
               "anthropic_stream_finishes_on_message_stop_event"],
    RESPONSES: ["openai_responses_streams_text_and_function_call"],
}
TEST_PREFIX = "ai::agent::api::ownterm_openai::tests::"


def check(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def presets():
    source = (ROOT / "crates/ownterm_provider/src/lib.rs").read_text()
    entries = source.split("const PRESETS:", 1)[1].split("\n];", 1)[0]
    result = dict(re.findall(r'id:\s*"([^"]+)"[^{}]+?protocol:\s*ApiProtocol::(\w+)', entries))
    check(result.keys() == LOCAL | GATEWAYS | CUSTOM |
          {"openai", "openai-responses", "anthropic", "gemini", "azure"},
          "Preset set changed. Review contract scenarios.")
    check(all(value in TESTS for value in result.values()), "Unrecognized protocol")
    return result


def isolated(home):
    return dict(PATH=os.environ["PATH"], TERM="xterm-256color", SHELL="/bin/bash",
                HOME=str(home), USERPROFILE=str(home), XDG_CONFIG_HOME=str(home / ".config"),
                XDG_STATE_HOME=str(home / ".state"), OWNTERM_LOCAL_ONLY="1",
                NO_PROXY="*", LANG="C.UTF-8")


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        fixture = self.server
        fixture.received.append((self.path, dict(self.headers.items())))
        body = json.dumps({"data": [{"id": fixture.model}]} if fixture.code == 200
                          else {"error": "SYNTHETIC_ERROR_BODY"}).encode()
        self.send_response(fixture.code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


@contextlib.contextmanager
def mock(model):
    with http.server.HTTPServer(("127.0.0.1", 0), Handler) as server:
        server.model = model
        server.received = []
        server.code = 200
        worker = threading.Thread(target=server.serve_forever, args=(0.02,), daemon=True)
        worker.start()
        try:
            yield server
        finally:
            server.shutdown()
            worker.join()


def auth(provider, protocol, key):
    if protocol == MESSAGES:
        headers = {"anthropic-version": "2023-06-01"}
        if key.startswith("sk-ant-oat"):
            headers.update({"authorization": f"Bearer {key}", "anthropic-beta": "oauth-2025-04-20"})
        else:
            headers["x-api-key"] = key
        return headers
    if provider == "azure":
        return {"api-key": key}
    headers = {"authorization": f"Bearer {key}"}
    if provider == "openrouter":
        headers.update({"x-title": "OwnTerm", "http-referer": "https://github.com/lcajigasm/ownterm"})
    return headers


def scenario(tui, provider, protocol, suffix="a"):
    model = ("org/" if provider in GATEWAYS else "") + f"mock-{provider}-{suffix}"
    prefix = f"/profiles/{suffix}/v1"
    if provider == "azure":
        prefix = f"/openai/deployments/{model}"
    query = "?api-version=2024-10-21" if provider == "azure" else ""
    key = f"synthetic-{provider}-{suffix}-credential"
    with tempfile.TemporaryDirectory() as work:
        home = Path(work)
        env = isolated(home)

        def run(*args, success=True):
            result = subprocess.run([tui, *args], env=env, cwd=home, capture_output=True,
                                    text=True, timeout=25)
            output = result.stdout + result.stderr
            check(key not in output and "SYNTHETIC_ERROR_BODY" not in output,
                  f"{provider}: credential or raw error body surfaced")
            check((result.returncode == 0) == success,
                  f"{provider} {args[0]}: unexpected status {result.returncode}: {output[:300]}")
            return output

        with mock(model) as server:
            base = f"http://127.0.0.1:{server.server_port}{prefix}{query}"
            run("configure-provider", "--provider", provider, "--model", model,
                "--base-url", base, "--api-key-env", "FIXTURE_TOKEN")
            profile = (home / ".ownterm/provider.env").read_text()
            check(f"model={model}\n" in profile and f"provider={provider}\n" in profile
                  and f"base_url={base}\n" in profile, f"{provider}: profile mismatch")
            command = ["models", "--provider", provider]
            check("# Built-in suggestions" in run(*command) and not server.received,
                  f"{provider}: cold cache must be offline")

            def fetch(code):
                env["FIXTURE_TOKEN"] = key
                server.code = code
                server.received.clear()
                output = run(*command, "--live", success=code == 200)
                check(len(server.received) == 1, f"{provider}: expected a single request")
                path, fields = server.received[0]
                check(path == f"{prefix}/models{query}", f"{provider}: unexpected path {path}")
                names = {"authorization", "api-key", "x-api-key", "anthropic-version",
                         "anthropic-beta", "http-referer", "x-title"}
                headers = {n.lower(): v for n, v in fields.items() if n.lower() in names}
                check(headers == auth(provider, protocol, key), f"{provider}: incorrect authentication")
                if code == 200:
                    check(model in output.splitlines(), f"{provider}: missing model ID")
                else:
                    check(str(code) in output, f"{provider}: missing error status {code}")

            fetch(200)
            if protocol == MESSAGES:
                key = "sk-ant-oat01-synthetic-fixture"
                fetch(200)
            fetch(404 if provider in CUSTOM else 429 if provider in GATEWAYS else 401)
            check(key not in (home / ".ownterm/models-cache.json").read_text(),
                  f"{provider}: key persisted")
        if provider in LOCAL:
            run(*command, "--live", success=False)
        cached = run(*command)
        check(model in cached.splitlines() and "# Cached" in cached,
              f"{provider}: cached IDs missing after failure")
    return model


def catalog(tui, provider, protocol):
    if provider in CUSTOM:
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            return ", ".join(pool.map(lambda s: scenario(tui, provider, protocol, s), ["a", "b"]))
    return scenario(tui, provider, protocol)


def adapter(binary, protocol):
    with tempfile.TemporaryDirectory() as home:
        tests = [TEST_PREFIX + name for name in TESTS[protocol]]
        result = subprocess.run([binary, "--exact", "--test-threads=1", *tests],
                                cwd=home, env=isolated(Path(home)), timeout=90,
                                capture_output=True, text=True)
        check(result.returncode == 0 and
              all(f"test {test} ... ok" in result.stdout for test in tests),
              f"{protocol}: incomplete adapter tests\n{result.stdout[-1400:]}\n{result.stderr[-400:]}")


def digest(path):
    result = hashlib.sha256()
    with path.open("rb") as binary:
        for chunk in iter(lambda: binary.read(1024 * 1024), b""):
            result.update(chunk)
    return result.hexdigest()


def generate(rows, tui, binary):
    date = datetime.datetime.now(datetime.timezone.utc).date()
    host = f"{platform.system()} {platform.release()} {platform.machine()}"
    lines = ["# Matriz de proveedores · v1", "",
             f"Ejecución UTC {date} en {host}. Servidor de catálogo OwnTerm Mock v1 sobre loopback.",
             "Consulta el [alcance y los casos pendientes](provider-contracts.md). "
             "Cada fila identifica el modelo del catálogo sintético. Las pruebas compartidas de "
             "adaptadores se publican aparte para evitar atribuir resultados a otros presets.", "",
             "| Preset | Modelo exacto | Método simulado | Catálogo | Chat | Streaming | Herramientas | Cancelación | Reanudación |",
             "|---|---|---|---|---|---|---|---|---|"]
    for provider, protocol, model in rows:
        key = ("x-api-key y OAuth" if protocol == MESSAGES else
               "api-key" if provider == "azure" else "Bearer")
        direct = provider in {"compatible", "anthropic", "openai-responses"}
        status = "simulado" if direct else "pendiente"
        stop = "simulado" if provider == "compatible" else "pendiente"
        lines.append(f"| `{provider}` | {model} | {key} | simulado | {status} | {status} | {status} | {stop} | pendiente |")
    lines += ["", "## Adaptadores que justifican las celdas simuladas de inferencia", "",
              "Servidor mockito sobre loopback, misma fecha y sistema. Los modelos siguientes son "
              "identificadores de prueba, sin conexión a los servicios comerciales.", "",
              "| Preset | Ruta | Modelo exacto | Credencial simulada |",
              "|---|---|---|---|",
              "| compatible | /v1/chat/completions | test-model | sin clave |",
              "| anthropic | /v1/messages | claude-sonnet-4-6 | OAuth |",
              "| openai-responses | /v1/responses | gpt-5 | Bearer |", "",
              "## Binarios de prueba", "", f"- TUI SHA-256 `{digest(tui)}`",
              f"- warp --lib SHA-256 `{digest(binary)}`", ""]
    MATRIX.write_text("\n".join(lines))


def main():
    definitions = presets()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tui", type=Path, default=ROOT / "target/debug/ownterm-tui")
    parser.add_argument("--adapter", type=Path, help="compiled Rust warp --lib test executable")
    parser.add_argument("--preset", choices=definitions)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    if args.write and (not args.adapter or args.preset):
        parser.error("--write requires all presets and --adapter")
    rows = []
    for provider, protocol in definitions.items():
        if args.preset and provider != args.preset:
            continue
        model = catalog(args.tui.resolve(), provider, protocol)
        if args.adapter:
            adapter(args.adapter.resolve(), protocol)
        rows.append((provider, protocol, model))
        print(f"{provider}: catalog OK" + (f", shared {protocol} OK" if args.adapter else ""), flush=True)
    if args.write:
        generate(rows, args.tui, args.adapter)


if __name__ == "__main__":
    main()
