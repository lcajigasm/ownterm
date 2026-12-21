"""Generate deterministic terminal output, collect isolated runs and compare reports."""

import argparse
import hashlib
import json
import math
import os
import platform
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

VERSION = 1
RUNS = 30
MODES = ("cold", "warm")
FIELDS = (
    "machine",
    "cpu",
    "ram",
    "gpu",
    "driver",
    "os",
    "shell",
    "font",
    "resolution",
    "refresh",
    "power",
    "build_profile",
    "toolchain",
    "instrumentation",
    "layout",
)
METRICS = (
    "prompt_ms",
    "key_pixel_ms",
    "bulk_ms",
    "scroll_ms",
    "search_ms",
    "rss_mib",
    "gpu_pct",
    "idle_cpu_pct",
    "ten_rss_mib",
    "ten_gpu_pct",
    "ten_cpu_pct",
)
LINES = 100000


def require(condition, message):
    if not condition:
        raise ValueError(message)


def corpus():
    for index in range(LINES):
        text = {LINES - 800: "OWNTERM_NEEDLE", LINES - 100: "OWNTERM_NEEDLX"}.get(
            index, "terminal"
        )
        yield f"{index:06d} {text:16} {index * 2654435761 % (1 << 32):08x} abcdefghijklmnopqrstuvwxyz\n".encode()
    yield b"OWNTERM_BULK_DONE\n"


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def validate_sample(sample):
    require(
        isinstance(sample, dict) and set(sample) == set(METRICS), "Incorrect metric set"
    )
    for name, value in sample.items():
        require(
            type(value) in (float, int) and math.isfinite(value) and value >= 0,
            f"Invalid {name}",
        )
        require(name.endswith("_pct") or value > 0, f"Zero {name}")
        require("gpu" not in name or value <= 100, f"Invalid {name}")


def validate_setup(setup):
    require(
        set(setup) == set(FIELDS)
        and all(
            isinstance(v, str) and v.strip() for k, v in setup.items() if k != "layout"
        )
        and isinstance(setup["layout"], dict)
        and setup["layout"],
        "Missing environment details",
    )


def validate(document):
    require(document["schema"] == VERSION, "Unknown benchmark schema")
    require(document["source"] in ("measured", "fixture"), "Unknown evidence source")
    require(set(document["samples"]) == set(MODES), "Missing cold or warm runs")
    validate_setup(document["setup"])
    require(document["version"].strip(), "Missing application version")
    for field in ("corpus_sha256", "binary_sha256", "driver_sha256"):
        value = document[field]
        require(
            len(value) == 64 and all(c in "0123456789abcdef" for c in value),
            f"Invalid {field}",
        )
    for mode in MODES:
        samples = document["samples"][mode]
        require(len(samples) == RUNS, f"{mode}: expected {RUNS} samples")
        for sample in samples:
            validate_sample(sample)


def summary(samples, metric):
    ordered = sorted(row[metric] for row in samples)
    return statistics.median(ordered), ordered[math.ceil(0.95 * len(ordered)) - 1]


def change(before, after):
    if before == 0:
        return ("0.00%", False) if after == 0 else ("new > 0", True)
    delta = (after - before) / before * 100
    return f"{delta:+.2f}%", after > before * 1.10 and not math.isclose(
        after, before * 1.10, rel_tol=1e-12
    )


def report(candidate, baseline=None):
    validate(candidate)
    if baseline is not None:
        validate(baseline)
        for key in ("source", "setup", "corpus_sha256", "driver_sha256"):
            require(candidate[key] == baseline[key], f"Incomparable {key}")
    lines = [
        f"# OwnTerm benchmark · {candidate['source']}",
        "",
        f"Candidate `{candidate['version']}` · SHA-256 `{candidate['binary_sha256']}`",
    ]
    if baseline is not None:
        lines.append(
            f"Baseline `{baseline['version']}` · SHA-256 `{baseline['binary_sha256']}`"
        )
    for key in ("corpus_sha256", "driver_sha256"):
        lines.append(f"- {key} `{candidate[key]}`")
    lines.extend(
        f"- {key} {candidate['setup'][key]}" for key in FIELDS if key != "layout"
    )
    regressions = []
    for mode in MODES:
        lines.extend(
            [
                "",
                f"## {mode} · {RUNS} runs",
                "",
                "| Metric | Median | p95 | Δ median | Δ p95 | Review |",
                "|---|---:|---:|---:|---:|---|",
            ]
        )
        for metric in METRICS:
            median, p95 = summary(candidate["samples"][mode], metric)
            dm = dp = "—"
            review = False
            if baseline is not None:
                old_median, old_p95 = summary(baseline["samples"][mode], metric)
                dm, rm = change(old_median, median)
                dp, rp = change(old_p95, p95)
                review = rm or rp
            if review:
                regressions.append(f"{mode}/{metric}")
            lines.append(
                f"| {metric} | {median:.3f} | {p95:.3f} | {dm} | {dp} | {'yes' if review else ''} |"
            )
    return "\n".join(lines) + "\n", regressions


def collect(args):
    binary = args.binary.resolve(strict=True)
    driver = args.driver.resolve(strict=True)
    setup = json.loads(args.setup.read_text())
    require(not args.output.exists(), "Use a new output file to preserve the baseline")
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        data = root / "bulk.txt"
        data.write_bytes(b"".join(corpus()))
        locked_setup = root / "setup.json"
        locked_setup.write_text(json.dumps(setup))
        samples = {mode: [] for mode in MODES}
        doc = {
            "schema": VERSION,
            "source": "measured",
            "setup": setup,
            "version": args.version,
            "binary_sha256": sha256(binary),
            "driver_sha256": sha256(driver),
            "corpus_sha256": sha256(data),
            "samples": samples,
        }
        validate_setup(setup)
        require(setup["os"] == platform.platform(), "Unexpected OS")
        for number in range(RUNS):
            for mode in MODES if number % 2 == 0 else MODES[::-1]:
                home = root / f"{number}-{mode}"
                home.mkdir()
                env = {
                    k: os.environ[k]
                    for k in ("PATH", "DISPLAY", "XAUTHORITY", "LANG")
                    if k in os.environ
                }
                env.update(
                    HOME=str(home),
                    XDG_CONFIG_HOME=str(home / ".config"),
                    XDG_STATE_HOME=str(home / ".state"),
                    XDG_CACHE_HOME=str(home / ".cache"),
                    SHELL=setup["shell"].split()[0],
                    OWNTERM_LOCAL_ONLY="1",
                )
                result = subprocess.run(
                    [sys.executable, driver, binary, data, mode, locked_setup],
                    cwd=home,
                    env=env,
                    text=True,
                    capture_output=True,
                    check=False,
                )
                require(
                    result.returncode == 0, f"Driver failed: {result.stderr[-500:]}"
                )
                sample = json.loads(result.stdout)
                validate_sample(sample)
                samples[mode].append(sample)
                print(f"{mode} {number + 1}/{RUNS}", file=sys.stderr)
        require(
            sha256(binary) == doc["binary_sha256"]
            and sha256(driver) == doc["driver_sha256"]
            and sha256(data) == doc["corpus_sha256"],
            "Inputs changed during collection",
        )
        validate(doc)
        with args.output.open("x") as output:
            json.dump(doc, output, indent=2)
            output.write("\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    sub.add_parser("corpus")
    run = sub.add_parser("collect")
    for key in ("binary", "driver", "setup", "output"):
        run.add_argument("--" + key, required=True, type=Path)
    run.add_argument("--version", required=True)
    analysis = sub.add_parser("report")
    analysis.add_argument("candidate", type=Path)
    analysis.add_argument("--baseline", type=Path)
    args = parser.parse_args()
    if args.action == "corpus":
        sys.stdout.buffer.writelines(corpus())
    elif args.action == "collect":
        collect(args)
    else:
        text, regressions = report(
            json.loads(args.candidate.read_text()),
            json.loads(args.baseline.read_text()) if args.baseline else None,
        )
        print(text, end="")
        if regressions:
            print("Review: " + ", ".join(regressions), file=sys.stderr)
            return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
