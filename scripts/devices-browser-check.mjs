#!/usr/bin/env node
// Drives the "Devices" card of the built web UI in a real Chromium against a
// real `impkeeper serve` over TLS: issue a pairing link, decode the QR code,
// pair a second browser with it, list and revoke it. Local real-process
// evidence; no provider is called. Not part of CI (needs zbarimg and openssl).
//
// Prerequisite (from the repository root): (cd ui && npm ci && npm run build)
// and `cargo build --locked -p impkeeper-cli --bins`.
// Run: node scripts/devices-browser-check.mjs
// Override: CHROMIUM_PATH, CARGO_TARGET_DIR.

import { spawn, execFileSync } from "node:child_process";
import { chmodSync, cpSync, mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const { chromium } = createRequire(path.join(repo, "ui/package.json"))(
  "playwright",
);
const bin = path.join(
  process.env.CARGO_TARGET_DIR ?? path.join(repo, "target"),
  "debug/impkeeper",
);
const PROJECT = "project-a";

const run = mkdtempSync(path.join(tmpdir(), "impkeeper-devices-"));
chmodSync(run, 0o700);
let service;
let browser;
let passed = 0;

function ok(condition, label) {
  if (!condition) {
    throw new Error(label);
  }
  passed += 1;
  console.log(`ok ${label}`);
}

function freePort() {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

async function main() {
  const cert = path.join(run, "cert.pem");
  const key = path.join(run, "key.pem");
  execFileSync(
    "openssl",
    [
      ...[
        "req",
        "-x509",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:prime256v1",
      ],
      ...["-nodes", "-days", "1", "-subj", "/CN=localhost"],
      ...["-addext", "subjectAltName=DNS:localhost,IP:127.0.0.1"],
      ...[
        "-addext",
        "basicConstraints=critical,CA:FALSE",
        "-keyout",
        key,
        "-out",
        cert,
      ],
    ],
    { stdio: "ignore" },
  );
  const tokenFile = path.join(run, "enroll.token");
  execFileSync(bin, ["enrollment", "issue", "--token-file", tokenFile], {
    stdio: "ignore",
  });
  const token = JSON.parse(
    execFileSync(bin, [
      "enrollment",
      "show",
      "--token-file",
      tokenFile,
    ]).toString(),
  ).enrollment_token;
  cpSync(path.join(repo, "fixtures/mvp", PROJECT), path.join(run, PROJECT), {
    recursive: true,
  });

  const port = await freePort();
  const origin = `https://localhost:${port}`;
  service = spawn(
    bin,
    [
      ...[
        "serve",
        "--db",
        path.join(run, "service.sqlite"),
        "--project",
        PROJECT,
      ],
      ...[
        "--project-root",
        path.join(run, PROJECT),
        "--report",
        "reports/test-report.json",
      ],
      ...[
        "--base-url",
        "http://127.0.0.1:1",
        "--model",
        "fixture-model",
        "--model-version",
        "1",
      ],
      ...["--api-addr", `127.0.0.1:${port}`, "--api-allowed-origin", origin],
      ...["--api-audit-db", path.join(run, "audit.db")],
      ...["--api-enrollment-token-file", tokenFile],
      ...[
        "--api-enrollment-token-store",
        path.join(run, "enroll-store.sqlite"),
      ],
      ...["--api-tls-cert", cert, "--api-tls-key", key, "--api-write"],
      ...["--api-ui-dir", path.join(repo, "ui/dist/web")],
    ],
    { stdio: ["ignore", "pipe", "inherit"] },
  );
  const ready = await new Promise((resolve, reject) => {
    createInterface({ input: service.stdout }).once("line", (line) =>
      resolve(JSON.parse(line)),
    );
    service.once("exit", (code) => reject(new Error(`service exited ${code}`)));
  });
  ok(ready.kind === "product_api_ready", "service ready over TLS");

  browser = await chromium.launch(
    process.env.CHROMIUM_PATH
      ? { executablePath: process.env.CHROMIUM_PATH }
      : {},
  );
  const open = async () => {
    const context = await browser.newContext({ ignoreHTTPSErrors: true });
    const page = await context.newPage();
    page.setDefaultTimeout(20_000);
    return page;
  };
  const owner = await open();
  const byId = (id) => owner.getByTestId(id);
  await owner.goto(`${origin}/?live=1&project=${PROJECT}`);
  await byId("live-token-input").fill(token);
  await byId("live-connect").click();
  await byId("live-task-list-empty").waitFor();
  await byId("live-devices-load").click();
  const devices = owner
    .getByRole("list", { name: "Paired devices" })
    .getByRole("listitem");
  await devices.first().waitFor();
  ok((await devices.count()) === 1, "one paired device listed");
  ok(
    (await devices.first().innerText()).includes("This device"),
    "current device marked",
  );

  await byId("live-pair-phone").click();
  const image = path.join(run, "qr.png");
  await byId("live-pair-qr").screenshot({ path: image });
  const link = execFileSync("zbarimg", ["--quiet", "--raw", image])
    .toString()
    .trim();
  ok(
    link.startsWith(`${origin}/?live=1&project=${PROJECT}#pair=enroll-`),
    "QR holds the link",
  );
  ok(
    !(await owner.content()).includes("enroll-"),
    "page carries no token text",
  );

  const phone = await open();
  await phone.goto(link);
  await phone.getByTestId("live-task-list-empty").waitFor();
  ok(true, "second browser paired from the QR link");

  await byId("live-devices-load").click();
  await devices.nth(1).waitFor();
  ok((await devices.count()) === 2, "both devices listed");
  const other = devices.filter({ hasNotText: "This device" });
  await other.getByRole("button", { name: /^Revoke device/ }).click();
  await byId("live-devices-action-confirm").click();
  await byId("live-devices-status").filter({ hasText: "revoked" }).waitFor();
  ok((await devices.count()) === 1, "revoked device left the list");
  const status = await phone.evaluate(
    async () => (await fetch("/api/v1/auth/session")).status,
  );
  ok(status === 401, `revoked phone refused (${status})`);
}

try {
  await main();
  console.log(`passed ${passed} checks (local real-process evidence)`);
} catch (error) {
  const message = String(error.message).replace(
    /(enroll|tok)-[0-9a-f]{16,}/g,
    "[secret]",
  );
  console.error(`FAIL after ${passed} checks: ${message}`);
  process.exitCode = 1;
} finally {
  await browser?.close();
  service?.kill();
  rmSync(run, { recursive: true, force: true });
}
