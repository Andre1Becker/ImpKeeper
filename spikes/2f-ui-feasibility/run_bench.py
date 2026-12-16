#!/usr/bin/env python3
"""2f runner: start fixture server, run Chromium (Playwright) and Tauri/WebKitGTK 3x each, aggregate medians."""
import json
import os
import shutil
import statistics
import subprocess
import sys
import threading
import time
from pathlib import Path

from fixture_server import Handler
from http.server import ThreadingHTTPServer

HERE = Path(__file__).resolve().parent
REPORTS = HERE / "reports"
PORT = 18765
TAURI_BIN = HERE / "src-tauri" / "target" / "debug" / "synapbench-ui-spike"
RUNS = 3


def flatten(d, prefix=""):
    out = {}
    if isinstance(d, dict):
        for k, v in d.items():
            key = f"{prefix}.{k}" if prefix else k
            out.update(flatten(v, key))
    elif isinstance(d, (int, float)) and not isinstance(d, bool):
        out[prefix] = d
    return out


def median_dict(runs):
    keys = set()
    for r in runs:
        keys.update(flatten(r.get("metrics", {})).keys())
    med = {}
    for k in sorted(keys):
        vals = [flatten(r.get("metrics", {})).get(k) for r in runs]
        vals = [v for v in vals if isinstance(v, (int, float))]
        if vals:
            med[k] = round(statistics.median(vals), 3)
    return med


def run_chromium(i):
    out = REPORTS / f"chromium-run{i}.json"
    if out.exists():
        out.unlink()
    url = f"http://127.0.0.1:{PORT}/index.html?autorun=1&host=chromium"
    p = subprocess.run(["node", str(HERE / "run_browser.cjs"), url, str(out)], capture_output=True, text=True, timeout=120)
    if p.returncode != 0 or not out.exists():
        raise RuntimeError(f"chromium run {i} failed: {p.stderr[-800:]}")
    return json.loads(out.read_text())


def run_tauri(i):
    out = REPORTS / "tauri-webkitgtk.json"
    dest = REPORTS / f"tauri-run{i}.json"
    log = REPORTS / f"tauri-run{i}.log"
    if out.exists():
        out.unlink()
    env = dict(os.environ)
    env.update({
        "XDG_RUNTIME_DIR": "/run/user/1000",
        "WAYLAND_DISPLAY": "wayland-1",
        "DBUS_SESSION_BUS_ADDRESS": "unix:path=/run/user/1000/bus",
        "GDK_BACKEND": "wayland",
        "WEBKIT_DISABLE_COMPOSITING_MODE": "1",
    })
    with open(log, "w") as logf:
        proc = subprocess.Popen([str(TAURI_BIN)], env=env, stdout=logf, stderr=logf)
        try:
            deadline = time.time() + 45
            while time.time() < deadline and not out.exists():
                if proc.poll() is not None:
                    break
                time.sleep(0.25)
            if not out.exists():
                raise RuntimeError(f"tauri run {i} produced no report (rc={proc.poll()}); log: {log.read_text()[-600:]}")
            time.sleep(0.2)
            shutil.copyfile(out, dest)
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
    return json.loads(dest.read_text())


def main():
    REPORTS.mkdir(exist_ok=True)
    for f in REPORTS.glob("*"):
        f.unlink()
    srv = ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    try:
        data = {"runs": {"chromium": [], "tauri-webkitgtk": []}, "medians": {}, "comparison": {}}
        for i in range(1, RUNS + 1):
            r = run_chromium(i)
            data["runs"]["chromium"].append(r)
            print(f"chromium run {i}: ok, errors={r.get('console_errors', []) + r.get('page_errors', [])}")
            r = run_tauri(i)
            data["runs"]["tauri-webkitgtk"].append(r)
            print(f"tauri run {i}: ok, errors={r.get('page_errors', [])}")
        for host, runs in data["runs"].items():
            data["medians"][host] = median_dict(runs)
        cb = data["medians"]["chromium"]
        tw = data["medians"]["tauri-webkitgtk"]
        keys = [
            "stream.ttft_ms", "stream.total_ms", "stream.max_frame_gap_ms",
            "virtual_list.avg_update_ms", "virtual_list.p95_update_ms", "virtual_list.dom_nodes_in_list",
            "highlight_naive.ms", "diff_render.ms",
            "monaco.mount_ms", "monaco.set_value_ms", "monaco.dom_nodes",
            "codemirror.mount_ms", "codemirror.set_value_ms", "codemirror.dom_nodes",
            "resize_layout.avg_resize_layout_ms", "resize_layout.max_resize_layout_ms",
            "terminal_xterm.write_ms", "terminal_xterm.buffer_lines",
        ]
        for k in keys:
            if k in cb and k in tw:
                data["comparison"][k] = {
                    "chromium": cb[k],
                    "tauri_webkitgtk": tw[k],
                    "ratio_webkit_over_chromium": round(tw[k] / cb[k], 2) if cb[k] else None,
                }
        # record engine/browser identity and run metadata
        data["engines"] = {
            "chromium": data["runs"]["chromium"][0].get("user_agent"),
            "tauri-webkitgtk": data["runs"]["tauri-webkitgtk"][0].get("user_agent"),
        }
        data["page_errors_all_runs"] = {
            "chromium": [r.get("console_errors", []) + r.get("page_errors", []) for r in data["runs"]["chromium"]],
            "tauri-webkitgtk": [r.get("page_errors", []) for r in data["runs"]["tauri-webkitgtk"]],
        }
        (HERE / "observed-results.json").write_text(json.dumps(data, indent=2))
        print("\nMedians:")
        for k, v in data["comparison"].items():
            print(f"  {k}: chromium={v['chromium']} tauri={v['tauri_webkitgtk']} ratio={v['ratio_webkit_over_chromium']}")
    finally:
        srv.shutdown()
        srv.server_close()


if __name__ == "__main__":
    main()
