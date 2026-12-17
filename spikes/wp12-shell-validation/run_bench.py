#!/usr/bin/env python3
"""Run the WP12 shell-validation measurements in Chromium and Tauri/WebKitGTK."""
import argparse
import gzip
import hashlib
import json
import os
import shutil
import statistics
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
WEB = HERE / "web"
DIST = WEB / "dist"
REPORTS = HERE / "reports"
RAW = REPORTS / "raw"
TAURI_BIN = HERE / "src-tauri" / "target" / "release" / "synapbench-wp12-shell-validation"
MODE_SET = "monaco-editor/esm/vs/editor/editor.api"
RUNS = 3


def log(message):
    print(message, flush=True)


def start_server(port):
    proc = subprocess.Popen(
        [sys.executable, str(HERE / "fixture_server.py"), "--port", str(port)],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    deadline = time.time() + 10
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=1) as response:
                if response.status == 200:
                    return proc
        except Exception:
            time.sleep(0.1)
    proc.terminate()
    raise RuntimeError("fixture server did not start")


def manifest_bundles():
    manifest = json.loads((DIST / ".vite" / "manifest.json").read_text())
    by_file = {path: name for name, entry in manifest.items() for path in [entry["file"]]}

    def resolve(key):
        entry = manifest[key]
        return entry

    def collect(key, seen=None):
        seen = seen or set()
        if key in seen:
            return set()
        seen.add(key)
        entry = manifest[key]
        files = {entry["file"]}
        files.update(entry.get("css", []))
        for imported in entry.get("imports", []):
            files.update(collect(imported, seen))
        return files

    def info(key, base_files=None, extra_files=()):
        files = collect(key)
        if base_files is not None:
            files = files - base_files
        files.update(extra_files)
        files = sorted(files)
        raw = 0
        gz = 0
        items = []
        for rel in files:
            path = DIST / rel
            data = path.read_bytes()
            gz_data = gzip.compress(data, compresslevel=9)
            raw += len(data)
            gz += len(gz_data)
            items.append({"file": Path(rel).name, "raw": len(data), "gzip": len(gz_data)})
        return {"files": items, "raw": raw, "gzip": gz}

    main_key = next(k for k, v in manifest.items() if v.get("isEntry"))
    monaco_key = next(k for k, v in manifest.items() if k.endswith("src/editors/monaco.ts"))
    codemirror_key = next(k for k, v in manifest.items() if k.endswith("src/editors/codemirror.ts"))
    worker_files = {
        v["file"]
        for v in manifest.values()
        if "editor.worker" in v.get("file", "")
    }
    js_language_files = {
        v["file"]
        for k, v in manifest.items()
        if k.startswith("node_modules/monaco-editor/esm/vs/languages/definitions/javascript/")
    }
    main_files = collect(main_key)
    monaco_extra = collect(monaco_key) - main_files | worker_files | js_language_files
    codemirror_extra = collect(codemirror_key) - main_files
    return {
        "main": info(main_key),
        "monaco": info(monaco_key, main_files, worker_files | js_language_files),
        "codemirror": info(codemirror_key, main_files),
        "isolation": {
            "main_initial_contains_monaco_chunk": manifest[monaco_key]["file"] in main_files,
            "main_initial_contains_codemirror_chunk": manifest[codemirror_key]["file"] in main_files,
            "monaco_extra_contains_codemirror_chunk": manifest[codemirror_key]["file"] in monaco_extra,
            "codemirror_extra_contains_monaco_chunk": manifest[monaco_key]["file"] in codemirror_extra,
            "monaco_extra_files": sorted(Path(f).name for f in monaco_extra),
            "codemirror_extra_files": sorted(Path(f).name for f in codemirror_extra),
        },
        "manifest_keys": sorted(manifest.keys()),
    }


def run_chromium(port, name, query, out_file, reduced=False):
    url = f"http://127.0.0.1:{port}/?{query}&host=chromium&autorun=1&api=http://127.0.0.1:{port}&name={name}"
    env = dict(os.environ)
    env["NODE_PATH"] = str(WEB / "node_modules")
    if reduced:
        env["REDUCED"] = "1"
    proc = subprocess.run(
        ["node", str(HERE / "run_browser.cjs"), url, str(out_file)],
        cwd=WEB,
        env=env,
        capture_output=True,
        text=True,
        timeout=240,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"chromium run failed: {proc.stderr[-600:]}")
    return json.loads(out_file.read_text())


def run_tauri(port, name, mode, editor, view, out_file, timeout=120):
    server_report = REPORTS / f"{name}.json"
    for path in (server_report, out_file):
        if path.exists():
            path.unlink()
    env = dict(os.environ)
    env.update(
        {
            "XDG_RUNTIME_DIR": "/run/user/1000",
            "WAYLAND_DISPLAY": "wayland-1",
            "DBUS_SESSION_BUS_ADDRESS": "unix:path=/run/user/1000/bus",
            "GDK_BACKEND": "wayland",
            "WEBKIT_DISABLE_COMPOSITING_MODE": "1",
            "SPIKE_MODE": mode,
            "SPIKE_EDITOR": editor or "monaco",
            "SPIKE_VIEW": view or "edit",
            "SPIKE_API": f"http://127.0.0.1:{port}",
            "SPIKE_NAME": name,
        }
    )
    log_path = REPORTS / f"{name}-tauri.log"
    with open(log_path, "w") as log_file:
        proc = subprocess.Popen([str(TAURI_BIN)], env=env, stdout=log_file, stderr=log_file)
        try:
            deadline = time.time() + timeout
            while time.time() < deadline and not server_report.exists():
                if proc.poll() is not None:
                    break
                time.sleep(0.25)
            if not server_report.exists():
                raise RuntimeError(
                    f"tauri run {name} produced no report (rc={proc.poll()}): {log_path.read_text()[-600:]}"
                )
            time.sleep(0.2)
            shutil.copyfile(server_report, out_file)
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
    return json.loads(server_report.read_text())


def median(values):
    return statistics.median(values) if values else None


def summarize(runs):
    timings = {}
    for key in sorted({k for run in runs for k in run.get("timings", {})}):
        values = [run["timings"][key] for run in runs if key in run.get("timings", {})]
        if values and all(isinstance(v, (int, float)) for v in values):
            timings[key] = {"median": median(values), "runs": values}
    dom_nodes = [run.get("checks", {}).get("domNodes") for run in runs]
    dom_nodes = [v for v in dom_nodes if isinstance(v, (int, float))]
    return {
        "timings": timings,
        "domNodesMedian": median(dom_nodes) if dom_nodes else None,
        "axeViolationCounts": [run.get("axe", {}).get("violationCount") for run in runs],
        "axeViolations": runs[0].get("axe", {}).get("violations", []) if runs else [],
        "pageErrors": [len(run.get("pageErrors", [])) for run in runs],
        "consoleErrors": [len(run.get("consoleErrors", [])) for run in runs],
        "checksFirstRun": runs[0].get("checks", {}) if runs else {},
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=18766)
    parser.add_argument("--only", default="", help="comma-separated config filter")
    parser.add_argument("--engine", default="both", choices=["both", "chromium", "tauri"])
    args = parser.parse_args()

    RAW.mkdir(parents=True, exist_ok=True)
    bundles = manifest_bundles()
    log(f"bundle main raw={bundles['main']['raw']} gzip={bundles['main']['gzip']}")
    log(f"bundle monaco raw={bundles['monaco']['raw']} gzip={bundles['monaco']['gzip']}")
    log(f"bundle codemirror raw={bundles['codemirror']['raw']} gzip={bundles['codemirror']['gzip']}")
    log(f"isolation={bundles['isolation']}")

    configs = [
        ("stack", "stack", "", ""),
        ("monaco-edit", "editor", "monaco", "edit"),
        ("monaco-diff", "editor", "monaco", "diff"),
        ("codemirror-edit", "editor", "codemirror", "edit"),
        ("codemirror-diff", "editor", "codemirror", "diff"),
    ]
    if args.only:
        wanted = set(args.only.split(","))
        configs = [c for c in configs if c[0] in wanted]

    server = start_server(args.port)
    results = {"engines": {}, "bundles": bundles, "runs": {}}
    try:
        for name, mode, editor, view in configs:
            query = f"mode={mode}"
            if mode == "editor":
                query += f"&editor={editor}&view={view}"
            engines = ["chromium", "tauri-webkitgtk"]
            if args.engine == "chromium":
                engines = ["chromium"]
            elif args.engine == "tauri":
                engines = ["tauri-webkitgtk"]
            for engine in engines:
                runs = []
                for index in range(1, RUNS + 1):
                    report_name = f"{name}-{engine}-run{index}"
                    out_file = RAW / f"{report_name}.json"
                    if engine == "chromium":
                        run = run_chromium(args.port, report_name, query, out_file)
                    else:
                        if not TAURI_BIN.exists():
                            raise RuntimeError(f"missing Tauri binary {TAURI_BIN}")
                        run = run_tauri(args.port, report_name, mode, editor, view, out_file)
                    runs.append(run)
                    log(
                        f"{report_name}: errors={len(run.get('pageErrors', []))}/"
                        f"{len(run.get('consoleErrors', []))} "
                        f"timings={ {k: round(v, 1) if isinstance(v, float) else v for k, v in run.get('timings', {}).items()} }"
                    )
                results["runs"][f"{name}:{engine}"] = runs
                results["engines"].setdefault(engine, runs[0].get("userAgent"))
        if "stack" in {c[0] for c in configs}:
            reduced_runs = []
            for index in range(1, RUNS + 1):
                report_name = f"stack-reduced-chromium-run{index}"
                out_file = RAW / f"{report_name}.json"
                run = run_chromium(args.port, report_name, "mode=stack", out_file, reduced=True)
                reduced_runs.append(run)
                log(f"{report_name}: reducedMotion={run.get('reducedMotion')} checks={run.get('checks')}")
            results["runs"]["stack-reduced:chromium"] = reduced_runs

        results["medians"] = {
            key: summarize(runs) for key, runs in results["runs"].items()
        }
        (HERE / "observed-results.json").write_text(json.dumps(results, indent=2))
        log("wrote observed-results.json")
    finally:
        server.terminate()
        try:
            server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            server.kill()


if __name__ == "__main__":
    main()
