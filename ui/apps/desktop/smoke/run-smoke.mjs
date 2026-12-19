#!/usr/bin/env node
/*
 * SynapBench desktop smoke harness.
 *
 * Launches the release Tauri 2 / WebKitGTK wrapper once per run with the
 * parity smoke driver injected, waits for the boot marker and the final JSON
 * report, samples process-tree memory, measures wall-clock startup and writes
 * the labelled local fixture/build measurements to observed-results.json.
 *
 * Usage (from ui/):
 *   node apps/desktop/smoke/run-smoke.mjs [--runs 3] [--out <path>]
 *     [--binary <path>] [--timeout-ms 180000] [--keep-temp]
 */
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const uiRoot = path.resolve(here, '../../..');

function parseArgs(argv) {
  const options = {
    runs: 3,
    out: path.join(here, 'observed-results.json'),
    binary: path.join(uiRoot, 'apps/desktop/src-tauri/target/release/synapbench-desktop'),
    timeoutMs: 180000,
    keepTemp: false,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === '--runs') options.runs = Number.parseInt(argv[++index], 10);
    else if (arg === '--out') options.out = path.resolve(argv[++index]);
    else if (arg === '--binary') options.binary = path.resolve(argv[++index]);
    else if (arg === '--timeout-ms') options.timeoutMs = Number.parseInt(argv[++index], 10);
    else if (arg === '--keep-temp') options.keepTemp = true;
    else throw new Error(`Unknown argument: ${arg}`);
  }
  if (!Number.isInteger(options.runs) || options.runs < 1) {
    throw new Error('--runs must be a positive integer');
  }
  return options;
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function round(value, digits = 1) {
  const factor = 10 ** digits;
  return Math.round(value * factor) / factor;
}

function median(values) {
  const present = values.filter((value) => typeof value === 'number' && Number.isFinite(value));
  if (present.length === 0) return null;
  const sorted = [...present].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 0 ? (sorted[middle - 1] + sorted[middle]) / 2 : sorted[middle];
}

function directoryBytes(directory) {
  let total = 0;
  for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
    const full = path.join(directory, entry.name);
    if (entry.isDirectory()) total += directoryBytes(full);
    else if (entry.isFile()) total += fs.statSync(full).size;
  }
  return total;
}

function readProcStatus(pid) {
  const status = fs.readFileSync(`/proc/${pid}/status`, 'utf8');
  const rss = status.match(/^VmRSS:\s+(\d+) kB/m);
  const hwm = status.match(/^VmHWM:\s+(\d+) kB/m);
  let pssKiB = 0;
  try {
    const rollup = fs.readFileSync(`/proc/${pid}/smaps_rollup`, 'utf8');
    const pss = rollup.match(/^Pss:\s+(\d+) kB/m);
    pssKiB = pss ? Number(pss[1]) : 0;
  } catch {
    // smaps_rollup is optional; RSS still works without it.
  }
  return {
    pid,
    rssKiB: rss ? Number(rss[1]) : 0,
    pssKiB,
    hwmKiB: hwm ? Number(hwm[1]) : 0,
  };
}

function childPids(pid) {
  const children = [];
  let tasks = [];
  try {
    tasks = fs.readdirSync(`/proc/${pid}/task`);
  } catch {
    return children;
  }
  for (const task of tasks) {
    try {
      const raw = fs.readFileSync(`/proc/${pid}/task/${task}/children`, 'utf8').trim();
      if (raw) children.push(...raw.split(/\s+/).map(Number));
    } catch {
      // The task or child list can disappear between reads.
    }
  }
  return children;
}

function sampleProcessTree(rootPid) {
  const seen = new Set();
  const queue = [rootPid];
  const processes = [];
  while (queue.length > 0) {
    const pid = queue.shift();
    if (seen.has(pid)) continue;
    seen.add(pid);
    try {
      processes.push(readProcStatus(pid));
    } catch {
      continue;
    }
    for (const child of childPids(pid)) queue.push(child);
  }
  return {
    processCount: processes.length,
    rssKiB: processes.reduce((sum, entry) => sum + entry.rssKiB, 0),
    pssKiB: processes.reduce((sum, entry) => sum + entry.pssKiB, 0),
    hwmKiB: processes.reduce((sum, entry) => sum + entry.hwmKiB, 0),
    rootRssKiB: processes[0]?.rssKiB ?? 0,
    rootPssKiB: processes[0]?.pssKiB ?? 0,
    rootHwmKiB: processes[0]?.hwmKiB ?? 0,
  };
}

function displayEnvironment() {
  const env = { ...process.env, WEBKIT_DISABLE_COMPOSITING_MODE: '1' };
  const requested = process.env.SYNAPBENCH_DESKTOP_SMOKE_BACKEND;
  if (requested === 'wayland' && !process.env.WAYLAND_DISPLAY) {
    throw new Error('SYNAPBENCH_DESKTOP_SMOKE_BACKEND=wayland requires WAYLAND_DISPLAY.');
  }
  const useWayland =
    requested === 'wayland' || (!requested && Boolean(process.env.WAYLAND_DISPLAY));
  if (useWayland) {
    env.GDK_BACKEND = env.GDK_BACKEND || 'wayland';
    if (!env.XDG_RUNTIME_DIR && typeof process.getuid === 'function') {
      env.XDG_RUNTIME_DIR = `/run/user/${process.getuid()}`;
    }
    if (!env.DBUS_SESSION_BUS_ADDRESS && env.XDG_RUNTIME_DIR) {
      env.DBUS_SESSION_BUS_ADDRESS = `unix:path=${env.XDG_RUNTIME_DIR}/bus`;
    }
    return { env, backend: 'wayland' };
  }
  if (process.env.DISPLAY) {
    env.GDK_BACKEND = env.GDK_BACKEND || 'x11';
    // Virtual X servers (xvfb-run in CI) have no DMA-BUF device; the
    // rendering fallback avoids a blank WebKitGTK window.
    env.WEBKIT_DISABLE_DMABUF_RENDERER = env.WEBKIT_DISABLE_DMABUF_RENDERER || '1';
    return { env, backend: 'x11' };
  }
  throw new Error(
    'No display available: run under a Wayland session or wrap the harness with xvfb-run.',
  );
}

function signalGroup(child, signal) {
  try {
    process.kill(-child.pid, signal);
  } catch {
    try {
      child.kill(signal);
    } catch {
      // The process already exited.
    }
  }
}

async function terminate(child) {
  if (child.exitCode === null && child.signalCode === null) {
    signalGroup(child, 'SIGTERM');
    const deadline = Date.now() + 5000;
    while (Date.now() < deadline && child.exitCode === null && child.signalCode === null) {
      await sleep(25);
    }
    if (child.exitCode === null && child.signalCode === null) {
      signalGroup(child, 'SIGKILL');
      const killDeadline = Date.now() + 3000;
      while (Date.now() < killDeadline && child.exitCode === null && child.signalCode === null) {
        await sleep(25);
      }
    }
  }
  // Reap any WebKit network/web children left in the detached process group.
  signalGroup(child, 'SIGKILL');
}

async function runOnce(index, options, baseEnv, backend) {
  const runDir = fs.mkdtempSync(path.join(os.tmpdir(), 'synapbench-desktop-smoke-'));
  const reportPath = path.join(runDir, 'report.json');
  const readyPath = `${reportPath}.ready`;
  const env = {
    ...baseEnv,
    XDG_DATA_HOME: path.join(runDir, 'data'),
    XDG_CACHE_HOME: path.join(runDir, 'cache'),
    XDG_CONFIG_HOME: path.join(runDir, 'config'),
    XDG_STATE_HOME: path.join(runDir, 'state'),
    SYNAPBENCH_DESKTOP_SMOKE_DRIVER: path.join(here, 'driver.js'),
    SYNAPBENCH_DESKTOP_SMOKE_AXE: path.join(uiRoot, 'node_modules/axe-core/axe.min.js'),
    SYNAPBENCH_DESKTOP_SMOKE_REPORT: reportPath,
  };
  let stdout = '';
  let stderr = '';
  const started = process.hrtime.bigint();
  const elapsedMs = () => Number(process.hrtime.bigint() - started) / 1e6;
  let spawnError = null;
  const child = spawn(options.binary, [], {
    env,
    stdio: ['ignore', 'pipe', 'pipe'],
    detached: true,
  });
  child.on('error', (error) => {
    spawnError = String(error?.message || error);
  });
  child.stdout.on('data', (chunk) => {
    stdout += String(chunk);
  });
  child.stderr.on('data', (chunk) => {
    stderr += String(chunk);
  });
  const exit = { code: null, signal: null };
  child.on('exit', (code, signal) => {
    exit.code = code;
    exit.signal = signal;
  });

  const result = {
    run: index,
    displayBackend: backend,
  };
  let readyInfo = null;
  let spawnToReadyMs = null;
  let startupMemory = null;
  let reportMemory = null;
  let idleMemory = null;
  let report = null;
  let timedOut = false;
  try {
    const deadline = Date.now() + options.timeoutMs;
    while (Date.now() < deadline && spawnError === null) {
      if (spawnToReadyMs === null && fs.existsSync(readyPath)) {
        spawnToReadyMs = round(elapsedMs());
        startupMemory = sampleProcessTree(child.pid);
      }
      if (readyInfo === null && spawnToReadyMs !== null) {
        try {
          readyInfo = JSON.parse(fs.readFileSync(readyPath, 'utf8'));
        } catch {
          readyInfo = null;
        }
      }
      if (readyInfo !== null && fs.existsSync(reportPath)) {
        try {
          report = JSON.parse(fs.readFileSync(reportPath, 'utf8'));
        } catch {
          report = null;
        }
        if (report !== null) break;
      }
      if (exit.code !== null || exit.signal !== null) break;
      await sleep(10);
    }
    timedOut = report === null && exit.code === null && exit.signal === null && spawnError === null;
    if (report !== null) {
      reportMemory = sampleProcessTree(child.pid);
      await sleep(1000);
      idleMemory = sampleProcessTree(child.pid);
    }
  } finally {
    await terminate(child);
    if (!options.keepTemp) fs.rmSync(runDir, { recursive: true, force: true });
  }

  result.host = report?.host ?? null;
  result.userAgent = report?.userAgent ?? null;
  result.viewport = report?.viewport ?? null;
  const readyMatchesReport =
    readyInfo !== null &&
    report?.boot !== undefined &&
    readyInfo.shellRootMs === report.boot.shellRootMs &&
    readyInfo.readyMs === report.boot.readyMs;
  result.spawnToReadyMs = spawnToReadyMs;
  result.boot = {
    ...report?.boot,
    readySignal: readyInfo,
    readySignalMatchesReport: readyMatchesReport,
  };
  result.memory = {
    startupKiB: startupMemory,
    atReportKiB: reportMemory,
    afterIdleKiB: idleMemory,
  };
  result.timings = report?.timings ?? {};
  result.checks = report?.summary ?? null;
  result.failedChecks = (report?.checks ?? [])
    .filter((entry) => !entry.ok)
    .map((entry) => ({ id: entry.id, detail: entry.detail ?? null }));
  result.axeTotalViolations = report?.axe?.totalViolations ?? null;
  result.axeIncomplete = (report?.axe?.themes ?? []).map((theme) => ({
    label: theme.label,
    incomplete: theme.incomplete,
    rules: (theme.incompleteDetails ?? []).map((item) => item.id),
  }));
  result.privacy = report?.privacy
    ? {
        externalRequests: report.privacy.externalRequests,
        hiddenReasoningAbsentFromText: !report.checks.some(
          (entry) => entry.id === 'privacy.hiddenReasoningAbsentFromText' && entry.ok === false,
        ),
        hiddenReasoningAbsentFromDom: !report.checks.some(
          (entry) => entry.id === 'privacy.hiddenReasoningAbsentFromDom' && entry.ok === false,
        ),
      }
    : null;
  result.errors = {
    pageErrors: report?.errors?.errors ?? null,
    consoleErrors: report?.errors?.consoleErrors ?? null,
    fatal: report?.fatal ?? null,
  };
  result.exit = exit;
  result.ok =
    report !== null &&
    report.ok === true &&
    spawnToReadyMs !== null &&
    readyInfo !== null &&
    readyMatchesReport &&
    spawnError === null;
  if (!result.ok) {
    result.failure = {
      reportReceived: report !== null,
      readySignalReceived: readyInfo !== null,
      readySignalMatchesReport: readyMatchesReport,
      timedOut,
      spawnError,
      exitCode: exit.code,
      exitSignal: exit.signal,
      stderrTail: stderr.slice(-800),
      stdoutTail: stdout.slice(-400),
    };
  }
  return result;
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  if (!fs.existsSync(options.binary)) {
    throw new Error(
      `Missing desktop binary at ${options.binary}. Build it with: npm run desktop:build`,
    );
  }
  const webIndex = path.join(uiRoot, 'dist/web/index.html');
  if (!fs.existsSync(webIndex)) {
    throw new Error('Missing ui/dist/web build. Run: npm run build');
  }
  const axePath = path.join(uiRoot, 'node_modules/axe-core/axe.min.js');
  if (!fs.existsSync(axePath)) {
    throw new Error('Missing axe-core. Run: npm ci');
  }
  const { env, backend } = displayEnvironment();

  const runs = [];
  for (let index = 1; index <= options.runs; index += 1) {
    const run = await runOnce(index, options, env, backend);
    runs.push(run);
    const startup = run.memory.startupKiB;
    const idle = run.memory.afterIdleKiB;
    console.log(
      `run ${index}: ok=${run.ok} spawnToReadyMs=${run.spawnToReadyMs} ` +
        `inPageReadyMs=${run.boot.readyMs ?? 'n/a'} ` +
        `rssStartupMiB=${startup ? round(startup.rssKiB / 1024) : 'n/a'} ` +
        `rssIdleMiB=${idle ? round(idle.rssKiB / 1024) : 'n/a'} ` +
        `processes=${idle?.processCount ?? 'n/a'} ` +
        `checks=${run.checks ? `${run.checks.total - run.checks.failed}/${run.checks.total}` : 'n/a'} ` +
        `axeViolations=${run.axeTotalViolations ?? 'n/a'}`,
    );
    if (!run.ok) {
      console.log(`run ${index} failure: ${JSON.stringify(run.failure)}`);
      for (const failed of run.failedChecks.slice(0, 12)) {
        console.log(`  failed check ${failed.id}: ${failed.detail ?? ''}`);
      }
    }
  }

  const pick = (selector) => runs.map(selector);
  const binaryBytes = fs.statSync(options.binary).size;
  const distBytes = directoryBytes(path.join(uiRoot, 'dist/web'));
  const results = {
    schema: 'synapbench.desktop-smoke.results.v1',
    evidence:
      'Local fixture/build measurements: release Tauri 2 / WebKitGTK wrapper over the ' +
      'fixture-backed shell, headless compositing-disabled WebKitGTK on the recorded ' +
      'machine, per run with fresh XDG data/cache/config/state dirs (other environment ' +
      'variables are inherited); not live provider, OS-input, assistive-technology or ' +
      'release-hardware-matrix evidence.',
    environment: {
      os: process.platform,
      arch: process.arch,
      cpuModel: os.cpus()[0]?.model?.trim() ?? 'unknown',
      cpuCount: os.cpus().length,
      totalMemoryMiB: Math.round(os.totalmem() / (1024 * 1024)),
      node: process.version,
      displayBackend: backend,
      engineUserAgent: runs[0]?.userAgent ?? null,
    },
    artifacts: {
      binary: {
        label: 'ui/apps/desktop/src-tauri/target/release/synapbench-desktop',
        bytes: binaryBytes,
        mib: round(binaryBytes / (1024 * 1024), 2),
      },
      webDist: {
        label: 'ui/dist/web',
        bytes: distBytes,
        mib: round(distBytes / (1024 * 1024), 2),
      },
    },
    runs,
    medians: {
      spawnToReadyMs: median(pick((run) => run.spawnToReadyMs)),
      inPageReadyMs: median(pick((run) => run.boot.readyMs)),
      startupTotalRssKiB: median(pick((run) => run.memory.startupKiB?.rssKiB)),
      startupRootRssKiB: median(pick((run) => run.memory.startupKiB?.rootRssKiB)),
      idleTotalRssKiB: median(pick((run) => run.memory.afterIdleKiB?.rssKiB)),
      idleTotalPssKiB: median(pick((run) => run.memory.afterIdleKiB?.pssKiB)),
      idleRootRssKiB: median(pick((run) => run.memory.afterIdleKiB?.rootRssKiB)),
      idleRootPssKiB: median(pick((run) => run.memory.afterIdleKiB?.rootPssKiB)),
      idleMedianSummedPerProcessHwmKiB: median(pick((run) => run.memory.afterIdleKiB?.hwmKiB)),
      idleMaxRecordedSummedPerProcessHwmKiB: Math.max(
        ...pick((run) => run.memory.afterIdleKiB?.hwmKiB ?? 0),
      ),
      idleProcessCount: median(pick((run) => run.memory.afterIdleKiB?.processCount)),
      scenarioSwitchMs: median(pick((run) => run.timings.scenarioSwitchMs)),
      scenarioSwitchGoalMs: median(pick((run) => run.timings.scenarioSwitchGoalMs)),
      layoutSwitchMs: median(pick((run) => run.timings.layoutSwitchMs)),
      paletteOpenMs: median(pick((run) => run.timings.paletteOpenMs)),
      replayProbeMs: median(pick((run) => run.timings.replayProbeMs)),
    },
  };
  results.ok = runs.every((run) => run.ok);
  fs.writeFileSync(options.out, `${JSON.stringify(results, null, 2)}\n`);
  console.log(`wrote ${path.relative(uiRoot, options.out)} ok=${results.ok}`);
  if (!results.ok) process.exitCode = 1;
}

main().catch((error) => {
  console.error(String(error?.stack || error));
  process.exitCode = 1;
});
