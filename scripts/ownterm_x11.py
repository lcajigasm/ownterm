"""OwnTerm benchmark driver for a disposable Linux/X11 workstation with AMDGPU."""

import hashlib
import json
import os
import shlex
import signal
import statistics
import subprocess
import sys
import time
from contextlib import contextmanager
from pathlib import Path


def xdo(*args):
    return subprocess.check_output(["xdotool", *args], text=True, timeout=5).strip()


def frame(rect):
    from PIL import ImageGrab

    image = ImageGrab.grab(bbox=tuple(rect), xdisplay=os.environ["DISPLAY"])
    return hashlib.sha256(image.convert("RGB").tobytes()).hexdigest()


def wait_frame(label, layout, process):
    rect, expected = layout["targets"][label]
    deadline = time.monotonic() + 40
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"OwnTerm exited awaiting {label}")
        if frame(rect) == expected:
            return
        time.sleep(0.002)
    raise RuntimeError(f"Missing visual evidence: {label}")


def process_usage(pid):
    # /proc/pid/stat: comm may contain spaces and closing parentheses.
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (
        (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK"),
        int(fields[21]) * os.sysconf("SC_PAGE_SIZE") / 1048576,
    )


def idle(pid, layout):
    time.sleep(3)
    start_cpu, _ = process_usage(pid)
    start = time.monotonic()
    gpu, rss = [], []
    for _ in range(50):
        time.sleep(0.1)
        gpu.append(int(Path(layout["gpu_busy_percent"]).read_text()))
        cpu, mib = process_usage(pid)
        rss.append(mib)
    return {
        "idle_cpu_pct": 100 * (cpu - start_cpu) / (time.monotonic() - start),
        "gpu_pct": statistics.mean(gpu),
        "rss_mib": statistics.median(rss),
    }


@contextmanager
def launch(binary, layout):
    start = time.monotonic_ns()
    proc = subprocess.Popen(
        [binary],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    try:
        deadline = time.monotonic() + 30
        while proc.poll() is None and time.monotonic() < deadline:
            try:
                window = xdo(
                    "search", "--onlyvisible", "--pid", str(proc.pid)
                ).splitlines()[-1]
                break
            except (subprocess.CalledProcessError, IndexError):
                time.sleep(0.01)
        else:
            raise RuntimeError("No visible OwnTerm window")
        xdo("windowactivate", "--sync", window)
        wait_frame("prompt", layout, proc)
        yield proc, window, (time.monotonic_ns() - start) / 1e6
    finally:
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()


def validate_layout(layout):
    if len(layout["splits"]) != 9 or not all(layout["splits"]):
        raise RuntimeError("Expected nine split sequences")
    if not Path(layout["gpu_busy_percent"]).is_file():
        raise RuntimeError("Missing GPU counter")
    for label in ("prompt", "key", "bulk", "scroll", "find", "prefix", "search", "ten"):
        rect, digest = layout["targets"][label]
        left, top, right, bottom = rect
        if not (
            0 <= left < right
            and 0 <= top < bottom
            and len(digest) == 64
            and all(c in "0123456789abcdef" for c in digest)
        ):
            raise RuntimeError(f"Uncalibrated target: {label}")


def measure(binary, data, mode, setup):
    layout = setup["layout"]
    if sys.platform != "linux" or xdo("getdisplaygeometry") != setup["resolution"]:
        raise RuntimeError("Expected calibrated Linux display")
    validate_layout(layout)
    if mode == "warm":
        with launch(binary, layout):
            time.sleep(2)
    with launch(binary, layout) as (proc, window, prompt):

        def send(*args):
            if xdo("getactivewindow") != window:
                raise RuntimeError("OwnTerm lost focus")
            xdo(*args)

        def timed(label, *args):
            rect, expected = layout["targets"][label]
            if frame(rect) == expected:
                raise RuntimeError(f"{label} visible before trigger")
            if xdo("getactivewindow") != window:
                raise RuntimeError("OwnTerm lost focus")
            start = time.monotonic_ns()
            xdo(*args)
            wait_frame(label, layout, proc)
            return (time.monotonic_ns() - start) / 1e6

        result = {"prompt_ms": prompt, **idle(proc.pid, layout)}
        result["key_pixel_ms"] = timed("key", "key", "x")
        send("key", "BackSpace")
        send("type", "--delay", "1", "--", "cat " + shlex.quote(data))
        result["bulk_ms"] = timed("bulk", "key", "Return")
        result["scroll_ms"] = timed("scroll", "key", layout["scroll"])
        send("key", layout["find"])
        wait_frame("find", layout, proc)
        send("type", "--delay", "10", "--", "OWNTERM_NEEDL")
        wait_frame("prefix", layout, proc)
        result["search_ms"] = timed("search", "key", "shift+e")
        send("key", "Escape")
        for keys in layout["splits"]:
            send("key", *keys)
            time.sleep(0.5)
        wait_frame("ten", layout, proc)
        ten = idle(proc.pid, layout)
        result.update(
            ten_rss_mib=ten["rss_mib"],
            ten_cpu_pct=ten["idle_cpu_pct"],
            ten_gpu_pct=ten["gpu_pct"],
        )
        return result


if __name__ == "__main__":
    if sys.argv[1] == "frame":
        print(frame(list(map(int, sys.argv[2:6]))))
    else:
        _, binary, data, mode, config = sys.argv

        def abort(signum, pending):
            raise TimeoutError("Driver exceeded five minutes")

        signal.signal(signal.SIGALRM, abort)
        signal.alarm(300)
        print(
            json.dumps(
                measure(binary, data, mode, json.loads(Path(config).read_text()))
            )
        )
