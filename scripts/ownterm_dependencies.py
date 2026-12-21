"""Audit Cargo's native release graphs and measure isolated builds."""

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from collections import defaultdict, deque
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BINARIES = {"ownterm": "warp", "ownterm-tui": "warp_tui"}
TARGETS = (
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
)
# These names are review boundaries. Several contain local data still used on disk.
REVIEW = (
    "cloud_object_models",
    "cloud_object_persistence",
    "cloud_objects",
    "cloud_object_client",
    "warp_graphql",
    "warp_graphql_schema",
    "graphql-ws-client",
    "firebase",
    "warp_server_auth",
    "warp_server_client",
    "warp_multi_agent_client",
    "session-sharing-protocol",
    "opentelemetry",
    "opentelemetry-otlp",
    "tracing-opentelemetry",
    "sentry",
    "sentry-log",
    "self_update",
)


def dependency_graph(lines):
    edges = defaultdict(set)
    features = defaultdict(set)
    stack = []
    for line in lines:
        depth, package, active = line.rstrip().removesuffix(" (*)").split("|", 2)
        depth = int(depth)
        if depth > len(stack) or (depth == 0 and stack):
            raise ValueError(f"Unexpected Cargo tree depth {depth}")
        package = package.replace(str(ROOT) + os.sep, "").replace("\\", "/")
        if depth:
            edges[stack[depth - 1]].add(package)
        stack[depth:] = [package]
        features[package].update(filter(None, active.split(",")))
    if not stack:
        raise ValueError("Cargo produced an empty tree")
    return stack[0], edges, features


def summarize(lines):
    root, edges, features = dependency_graph(lines)
    paths = {root: [root]}
    queue = deque([root])
    parents = defaultdict(set)
    while queue:
        node = queue.popleft()
        for child in sorted(edges[node]):
            parents[child].add(node)
            if child not in paths:
                paths[child] = paths[node] + [child]
                queue.append(child)
    return {
        "root": root,
        "package_count": len(paths),
        "direct_count": len(edges[root]),
        "edge_count": sum(map(len, edges.values())),
        "review": {
            node: {"path": paths[node], "parents": sorted(parents[node])}
            for node in sorted(paths)
            if node.split()[0] in REVIEW
        },
        "packages": {
            node: {
                "features": sorted(features[node]),
                "dependencies": sorted(edges[node]),
            }
            for node in sorted(paths)
        },
    }


def collect(target, package):
    with tempfile.TemporaryDirectory() as work:
        result = subprocess.run(
            [
                "cargo",
                "tree",
                "--frozen",
                "--color",
                "never",
                "-p",
                package,
                "--target",
                target,
                "--edges",
                "normal,no-proc-macro",
                "--prefix",
                "depth",
                "--format",
                "|{p}|{f}",
            ],
            check=True,
            stdout=subprocess.PIPE,
            text=True,
            cwd=ROOT,
            env={**os.environ, "CARGO_TARGET_DIR": work},
        )
    return summarize(result.stdout.splitlines())


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def inspect(path):
    data = {"size_bytes": path.stat().st_size, "sha256": digest(path)}
    if sys.platform == "win32":
        return data
    # Rust v0 symbols can mention multiple crate paths, including generic type arguments.
    names = {name.replace("-", "_"): name for name in REVIEW}
    pattern = re.compile(
        rb"C(?:s[0-9a-zA-Z]*_)?([0-9]+)("
        + b"|".join(name.encode() for name in sorted(names, key=len, reverse=True))
        + rb")"
    )
    references = set()
    args = [
        "nm",
        "-j",
        "-U" if sys.platform == "darwin" else "--defined-only",
        str(path.resolve()),
    ]
    with subprocess.Popen(args, stdout=subprocess.PIPE) as symbols:
        for line in symbols.stdout:
            for length, name in pattern.findall(line):
                if int(length) == len(name):
                    references.add(names[name.decode()])
        if symbols.wait():
            raise RuntimeError(f"Cannot inspect {path}")
    if digest(path) != data["sha256"]:
        raise RuntimeError("Binary changed while inspecting it")
    data["symbol_references"] = sorted(references)
    return data


def measure(binary, target):
    # A new target for each invocation prevents one front end warming the other.
    with tempfile.TemporaryDirectory(prefix="ownterm-release-") as work:
        env = {
            **os.environ,
            "CARGO_TARGET_DIR": work,
            "CARGO_BUILD_BUILD_DIR": work,
            "CARGO_PROFILE_RELEASE_DEBUG": "0",
            "CARGO_INCREMENTAL": "0",
            "RUSTC_WRAPPER": "",
            "RUSTC_WORKSPACE_WRAPPER": "",
        }
        start = time.monotonic()
        subprocess.run(
            [
                "cargo",
                "build",
                "--frozen",
                "--release",
                "--target",
                target,
                "-p",
                BINARIES[binary],
                "--bin",
                binary,
            ],
            env=env,
            cwd=ROOT,
            check=True,
            stdout=sys.stderr,
        )
        elapsed = time.monotonic() - start
        path = (
            Path(work)
            / target
            / "release"
            / (binary + (".exe" if "windows" in target else ""))
        )
        return {"elapsed_seconds": round(elapsed, 3), **inspect(path)}


def compare(before, after):
    if (before["binary"], before["target"]) != (after["binary"], after["target"]):
        raise ValueError("Baseline target or binary does not match")
    delta = {
        "packages_removed": sorted(
            before["packages"].keys() - after["packages"].keys()
        ),
        "packages_added": sorted(after["packages"].keys() - before["packages"].keys()),
        "edge_count": after["edge_count"] - before["edge_count"],
    }
    for kind in ("release_build", "existing_binary"):
        if (kind in before) != (kind in after):
            raise ValueError("Baseline and candidate need the same measurement mode")
        if kind in before:
            delta["size_bytes"] = after[kind]["size_bytes"] - before[kind]["size_bytes"]
            if kind == "release_build":
                delta["elapsed_seconds"] = round(
                    after[kind]["elapsed_seconds"] - before[kind]["elapsed_seconds"], 3
                )
    return delta


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", choices=TARGETS)
    parser.add_argument("--binary", choices=BINARIES)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--build", action="store_true", help="time one isolated release build"
    )
    mode.add_argument("--inspect", type=Path, help="inspect one existing native binary")
    parser.add_argument(
        "--forbid", action="append", default=[], help="fail if a package is present"
    )
    parser.add_argument(
        "--baseline", type=Path, help="compare against a previous JSON report"
    )
    args = parser.parse_args()
    if (args.build or args.inspect) and not (args.binary and args.target):
        parser.error("select one --target and --binary for measurements")
    compiler = subprocess.check_output(["rustc", "-vV"], text=True, cwd=ROOT)
    if (
        args.build or args.inspect
    ) and f"host: {args.target}" not in compiler.splitlines():
        parser.error("measurements require a native target")
    previous = {}
    if args.baseline:
        old = json.loads(args.baseline.read_text())
        if old["rustc"] != compiler:
            parser.error("use the same compiler and host as the baseline")
        previous = {(g["target"], g["binary"]): g for g in old["graphs"]}
    results = []
    lock = ROOT / "Cargo.lock"
    checksum = digest(lock)
    for target in [args.target] if args.target else TARGETS:
        for binary in [args.binary] if args.binary else BINARIES:
            graph = collect(target, BINARIES[binary])
            graph.update(target=target, binary=binary)
            graph["forbidden"] = sorted(
                set(args.forbid) & {p.split()[0] for p in graph["packages"]}
            )
            if args.build:
                graph["release_build"] = measure(binary, target)
            if args.inspect:
                graph["existing_binary"] = inspect(args.inspect)
            if args.baseline:
                if (target, binary) not in previous:
                    parser.error(f"missing baseline for {target}/{binary}")
                graph["delta"] = compare(previous[target, binary], graph)
            results.append(graph)
    if checksum != digest(lock):
        raise RuntimeError("Cargo.lock changed while collecting graphs")
    output = {"rustc": compiler, "lock_sha256": checksum, "graphs": results}
    if args.baseline:
        output["baseline_lock_sha256"] = old["lock_sha256"]
    print(json.dumps(output, sort_keys=True))
    return int(any(r["forbidden"] for r in results))


if __name__ == "__main__":
    sys.exit(main())
