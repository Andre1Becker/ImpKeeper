/**
 * WP01-compatible signed replay cursor verification and read-only fixture
 * replay for the SynapBench WP12 shell.
 *
 * The cursor format matches `crates/synapbench-core/src/cursor.rs`:
 * `v1.<hex payload>.<hex HMAC-SHA256 signature>` where the payload is the
 * compact JSON object `{"v":1,"project_id":...,"task_id":...,"seq":N}`.
 * Every failure is mapped to a fixed label and resolved as a visible resync
 * outcome; replay never skips, reorders or partially renders events.
 *
 * The crypto primitives are local, synchronous and dependency-free. The
 * fixture signing key is labelled local simulation data and is never a real
 * credential or a production security boundary.
 */

import {
  CURSOR_CROSS_PROJECT,
  CURSOR_CROSS_TASK,
  CURSOR_FUTURE,
  CURSOR_KEY_INVALID,
  CURSOR_MALFORMED,
  CURSOR_TAMPERED,
  CURSOR_UNSUPPORTED_VERSION,
  CURSOR_VERSION,
  REPLAY_STREAM_INVALID,
  RESYNC_REQUIRED,
  parseCursorShape,
  parseEventEnvelope,
  type EventEnvelope,
  type ParseResult,
} from './events';

const SHA256_ROUND_CONSTANTS = [
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
] as const;

const SHA256_INITIAL_STATE = [
  0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
] as const;

function toBytes(input: string | Uint8Array): Uint8Array {
  return typeof input === 'string' ? new TextEncoder().encode(input) : input;
}

function rotr(value: number, bits: number): number {
  return (value >>> bits) | (value << (32 - bits));
}

export function bytesToHex(bytes: Uint8Array): string {
  let out = '';
  for (const byte of bytes) {
    out += byte.toString(16).padStart(2, '0');
  }
  return out;
}

function hexToBytes(hex: string): Uint8Array {
  const bytes = new Uint8Array(hex.length / 2);
  for (let index = 0; index < bytes.length; index += 1) {
    bytes[index] = Number.parseInt(hex.slice(index * 2, index * 2 + 2), 16);
  }
  return bytes;
}

export function sha256Hex(input: string | Uint8Array): string {
  const bytes = toBytes(input);
  const bitLength = bytes.length * 8;
  const paddedLength = Math.ceil((bytes.length + 9) / 64) * 64;
  const padded = new Uint8Array(paddedLength);
  padded.set(bytes);
  padded[bytes.length] = 0x80;
  const view = new DataView(padded.buffer);
  view.setUint32(paddedLength - 8, Math.floor(bitLength / 4294967296), false);
  view.setUint32(paddedLength - 4, bitLength % 4294967296, false);

  const state = new Uint32Array(SHA256_INITIAL_STATE);
  const schedule = new Uint32Array(64);
  for (let block = 0; block < paddedLength; block += 64) {
    for (let index = 0; index < 16; index += 1) {
      schedule[index] = view.getUint32(block + index * 4, false);
    }
    for (let index = 16; index < 64; index += 1) {
      const w15 = schedule[index - 15]!;
      const w2 = schedule[index - 2]!;
      const s0 = rotr(w15, 7) ^ rotr(w15, 18) ^ (w15 >>> 3);
      const s1 = rotr(w2, 17) ^ rotr(w2, 19) ^ (w2 >>> 10);
      schedule[index] = (schedule[index - 16]! + s0 + schedule[index - 7]! + s1) >>> 0;
    }

    let a = state[0]!;
    let b = state[1]!;
    let c = state[2]!;
    let d = state[3]!;
    let e = state[4]!;
    let f = state[5]!;
    let g = state[6]!;
    let h = state[7]!;
    for (let index = 0; index < 64; index += 1) {
      const s1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
      const ch = (e & f) ^ (~e & g);
      const temp1 = (h + s1 + ch + SHA256_ROUND_CONSTANTS[index]! + schedule[index]!) >>> 0;
      const s0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const temp2 = (s0 + maj) >>> 0;
      h = g;
      g = f;
      f = e;
      e = (d + temp1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (temp1 + temp2) >>> 0;
    }
    state[0] = (state[0]! + a) >>> 0;
    state[1] = (state[1]! + b) >>> 0;
    state[2] = (state[2]! + c) >>> 0;
    state[3] = (state[3]! + d) >>> 0;
    state[4] = (state[4]! + e) >>> 0;
    state[5] = (state[5]! + f) >>> 0;
    state[6] = (state[6]! + g) >>> 0;
    state[7] = (state[7]! + h) >>> 0;
  }

  const digest = new Uint8Array(32);
  const digestView = new DataView(digest.buffer);
  for (let index = 0; index < 8; index += 1) {
    digestView.setUint32(index * 4, state[index]!, false);
  }
  return bytesToHex(digest);
}

export function hmacSha256Hex(key: string | Uint8Array, message: string | Uint8Array): string {
  const keyBytes = toBytes(key);
  const messageBytes = toBytes(message);
  const blockSize = 64;
  const keyBlock = new Uint8Array(blockSize);
  if (keyBytes.length > blockSize) {
    keyBlock.set(hexToBytes(sha256Hex(keyBytes)));
  } else {
    keyBlock.set(keyBytes);
  }
  const inner = new Uint8Array(blockSize + messageBytes.length);
  const outer = new Uint8Array(blockSize + 32);
  for (let index = 0; index < blockSize; index += 1) {
    const keyByte = keyBlock[index]!;
    inner[index] = keyByte ^ 0x36;
    outer[index] = keyByte ^ 0x5c;
  }
  inner.set(messageBytes, blockSize);
  outer.set(hexToBytes(sha256Hex(inner)), blockSize);
  return sha256Hex(outer);
}

function constantTimeEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) {
    return false;
  }
  let difference = 0;
  for (let index = 0; index < a.length; index += 1) {
    difference |= a[index]! ^ b[index]!;
  }
  return difference === 0;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

export interface CursorClaims {
  v: number;
  project_id: string;
  task_id: string;
  seq: number;
}

export type CursorDecodeResult = { ok: true; claims: CursorClaims } | { ok: false; label: string };

export function encodeCursor(
  secret: string,
  projectId: string,
  taskId: string,
  seq: number,
): ParseResult<string> {
  if (secret.length === 0) {
    return { ok: false, label: CURSOR_KEY_INVALID };
  }
  if (projectId.length === 0 || taskId.length === 0 || !Number.isSafeInteger(seq) || seq < 0) {
    return { ok: false, label: CURSOR_MALFORMED };
  }
  const payload = new TextEncoder().encode(
    JSON.stringify({
      v: CURSOR_VERSION,
      project_id: projectId,
      task_id: taskId,
      seq,
    }),
  );
  const signature = hmacSha256Hex(secret, payload);
  return {
    ok: true,
    value: `v${CURSOR_VERSION}.${bytesToHex(payload)}.${signature}`,
  };
}

export function decodeCursor(secret: string, cursor: string): CursorDecodeResult {
  if (secret.length === 0) {
    return { ok: false, label: CURSOR_KEY_INVALID };
  }
  const shape = parseCursorShape(cursor);
  if (!shape.ok) {
    return { ok: false, label: shape.label };
  }
  const payload = hexToBytes(shape.value.payloadHex);
  const signature = hexToBytes(shape.value.signatureHex);
  const expected = hexToBytes(hmacSha256Hex(secret, payload));
  if (!constantTimeEqual(signature, expected)) {
    return { ok: false, label: CURSOR_TAMPERED };
  }
  let payloadText: string;
  let parsed: unknown;
  try {
    payloadText = new TextDecoder('utf-8', { fatal: true }).decode(payload);
    parsed = JSON.parse(payloadText);
  } catch {
    return { ok: false, label: CURSOR_MALFORMED };
  }
  if (!isRecord(parsed)) {
    return { ok: false, label: CURSOR_MALFORMED };
  }
  const keys = Object.keys(parsed).sort();
  if (
    keys.length !== 4 ||
    keys[0] !== 'project_id' ||
    keys[1] !== 'seq' ||
    keys[2] !== 'task_id' ||
    keys[3] !== 'v'
  ) {
    return { ok: false, label: CURSOR_MALFORMED };
  }
  if (typeof parsed.v !== 'number' || !Number.isInteger(parsed.v)) {
    return { ok: false, label: CURSOR_MALFORMED };
  }
  if (parsed.v !== CURSOR_VERSION) {
    return { ok: false, label: CURSOR_UNSUPPORTED_VERSION };
  }
  if (typeof parsed.project_id !== 'string' || typeof parsed.task_id !== 'string') {
    return { ok: false, label: CURSOR_MALFORMED };
  }
  if (
    typeof parsed.seq !== 'number' ||
    !Number.isInteger(parsed.seq) ||
    !Number.isSafeInteger(parsed.seq) ||
    parsed.seq < 0
  ) {
    return { ok: false, label: CURSOR_MALFORMED };
  }
  const canonical = JSON.stringify({
    v: parsed.v,
    project_id: parsed.project_id,
    task_id: parsed.task_id,
    seq: parsed.seq,
  });
  if (canonical !== payloadText) {
    return { ok: false, label: CURSOR_MALFORMED };
  }
  return {
    ok: true,
    claims: {
      v: parsed.v,
      project_id: parsed.project_id,
      task_id: parsed.task_id,
      seq: parsed.seq,
    },
  };
}

export type ResyncReason =
  | typeof CURSOR_MALFORMED
  | typeof CURSOR_UNSUPPORTED_VERSION
  | typeof CURSOR_TAMPERED
  | typeof CURSOR_CROSS_PROJECT
  | typeof CURSOR_CROSS_TASK
  | typeof CURSOR_FUTURE
  | typeof RESYNC_REQUIRED
  | typeof REPLAY_STREAM_INVALID
  | typeof CURSOR_KEY_INVALID;

export const RESYNC_REASON_LABELS: Record<ResyncReason, string> = {
  [CURSOR_MALFORMED]: 'Malformed cursor',
  [CURSOR_UNSUPPORTED_VERSION]: 'Unsupported cursor version',
  [CURSOR_TAMPERED]: 'Cursor signature does not match',
  [CURSOR_CROSS_PROJECT]: 'Cursor is bound to a different project',
  [CURSOR_CROSS_TASK]: 'Cursor is bound to a different task',
  [CURSOR_FUTURE]: 'Cursor is ahead of the recorded stream',
  [RESYNC_REQUIRED]: 'Events before this cursor were pruned',
  [REPLAY_STREAM_INVALID]: 'Recorded task stream is not ordered by unique sequence',
  [CURSOR_KEY_INVALID]: 'Fixture cursor key is missing',
};

export function resyncReasonLabel(reason: string): string {
  return (RESYNC_REASON_LABELS as Record<string, string>)[reason] ?? 'Unknown resync reason';
}

export interface FixtureReplayInput {
  cursorKey: string;
  projectId: string;
  taskId: string;
  events: readonly unknown[];
  retentionFloor?: number | null;
  cursor?: string | null;
}

export interface ReplayPage {
  events: EventEnvelope[];
  nextCursor: string | null;
}

export type ReplayResult =
  | { kind: 'events'; page: ReplayPage }
  | {
      kind: 'resync';
      reason: ResyncReason;
      cursorSeq: number | null;
      maxSeq?: number;
      minSeq?: number;
    };

function resync(
  reason: ResyncReason,
  cursorSeq: number | null,
  extra: { maxSeq?: number; minSeq?: number } = {},
): ReplayResult {
  return { kind: 'resync', reason, cursorSeq, ...extra };
}

function normalizeRetentionFloor(value: number | null | undefined): number | null | 'invalid' {
  if (value === null || value === undefined) {
    return null;
  }
  if (!Number.isInteger(value) || value < 1) {
    return 'invalid';
  }
  return value;
}

/**
 * Read-only fixture replay mirroring `Database::replay`:
 * - verifies the key and, when supplied, the HMAC cursor, version and
 *   project/task binding before revalidating the recorded task stream, as
 *   `Database::replay` decodes and binds the cursor first;
 * - revalidates the recorded task stream (schema, scope, strictly ascending
 *   unique sequence numbers) and never sorts or skips event rows;
 * - checks the future and retention-floor boundaries and returns events with
 *   `seq > cursor.seq` in ascending order and a signed next cursor for the
 *   last returned event, or the supplied cursor for an empty page.
 */
export function replayFixtureTask(input: FixtureReplayInput): ReplayResult {
  if (input.cursorKey.length === 0) {
    return resync(CURSOR_KEY_INVALID, null);
  }
  const cursor = input.cursor ?? null;
  let cursorSeq = 0;
  if (cursor !== null) {
    const decoded = decodeCursor(input.cursorKey, cursor);
    if (!decoded.ok) {
      return resync(decoded.label as ResyncReason, null);
    }
    if (decoded.claims.project_id !== input.projectId) {
      return resync(CURSOR_CROSS_PROJECT, decoded.claims.seq);
    }
    if (decoded.claims.task_id !== input.taskId) {
      return resync(CURSOR_CROSS_TASK, decoded.claims.seq);
    }
    cursorSeq = decoded.claims.seq;
  }
  const floor = normalizeRetentionFloor(input.retentionFloor);
  if (floor === 'invalid') {
    return resync(REPLAY_STREAM_INVALID, cursorSeq);
  }

  const stream: EventEnvelope[] = [];
  let previousSeq = -1;
  for (const raw of input.events) {
    const parsed = parseEventEnvelope(raw);
    if (!parsed.ok) {
      return resync(REPLAY_STREAM_INVALID, null);
    }
    const envelope = parsed.value;
    if (envelope.project_id !== input.projectId || envelope.task_id !== input.taskId) {
      return resync(REPLAY_STREAM_INVALID, null);
    }
    if (envelope.seq <= previousSeq) {
      return resync(REPLAY_STREAM_INVALID, null);
    }
    previousSeq = envelope.seq;
    stream.push(envelope);
  }
  const maxSeq = stream.length > 0 ? stream[stream.length - 1]!.seq : 0;

  if (cursorSeq > maxSeq) {
    return resync(CURSOR_FUTURE, cursorSeq, { maxSeq });
  }
  if (floor !== null && cursorSeq < floor - 1) {
    return resync(RESYNC_REQUIRED, cursorSeq, { minSeq: floor });
  }

  const events = stream.filter((event) => event.seq > cursorSeq);
  let nextCursor: string | null = null;
  if (events.length > 0) {
    const encoded = encodeCursor(
      input.cursorKey,
      input.projectId,
      input.taskId,
      events[events.length - 1]!.seq,
    );
    if (!encoded.ok) {
      return resync(encoded.label as ResyncReason, cursorSeq);
    }
    nextCursor = encoded.value;
  } else if (cursor !== null) {
    nextCursor = cursor;
  }
  return { kind: 'events', page: { events, nextCursor } };
}

export type ReplayProbeId =
  | 'from-start'
  | 'saved'
  | 'tampered'
  | 'cross-project'
  | 'cross-task'
  | 'malformed'
  | 'future'
  | 'resync';

export interface ReplayProbe {
  id: ReplayProbeId;
  label: string;
  taskId: string;
  events: readonly EventEnvelope[];
  retentionFloor: number | null;
  cursor: string | null;
}

export interface ReplayProbeRetentionInput {
  taskId: string;
  retentionFloor: number;
  events: readonly EventEnvelope[];
}

function tamperCursor(cursor: string): string {
  const parts = cursor.split('.');
  const payloadHex = parts[1] ?? '';
  const first = payloadHex.slice(0, 1);
  const flipped = first === '0' ? '1' : '0';
  return `${parts[0] ?? 'v1'}.${flipped}${payloadHex.slice(1)}.${parts[2] ?? ''}`;
}

/**
 * Deterministic recorded cursor probes for the inspector panel. Every probe
 * is generated from the fixture data and the simulation-only cursor key;
 * the list never depends on wall-clock time or random sources.
 */
export function buildReplayProbes(input: {
  cursorKey: string;
  projectId: string;
  taskId: string;
  events: readonly EventEnvelope[];
  retentionFloor?: number | null;
  retentionProbe: ReplayProbeRetentionInput;
}): ParseResult<ReplayProbe[]> {
  const taskFloor = input.retentionFloor ?? null;
  if (taskFloor !== null && (!Number.isInteger(taskFloor) || taskFloor < 1)) {
    return { ok: false, label: REPLAY_STREAM_INVALID };
  }
  const baseSeq = input.events[0]?.seq ?? 0;
  const maxSeq = input.events.length > 0 ? input.events[input.events.length - 1]!.seq : 0;
  const saved = encodeCursor(input.cursorKey, input.projectId, input.taskId, baseSeq);
  if (!saved.ok) {
    return { ok: false, label: saved.label };
  }
  const crossProject = encodeCursor(
    input.cursorKey,
    `${input.projectId}-other`,
    input.taskId,
    baseSeq,
  );
  if (!crossProject.ok) {
    return { ok: false, label: crossProject.label };
  }
  const crossTask = encodeCursor(
    input.cursorKey,
    input.projectId,
    `${input.taskId}-other`,
    baseSeq,
  );
  if (!crossTask.ok) {
    return { ok: false, label: crossTask.label };
  }
  const future = encodeCursor(input.cursorKey, input.projectId, input.taskId, maxSeq + 1);
  if (!future.ok) {
    return { ok: false, label: future.label };
  }
  const probe = input.retentionProbe;
  if (
    probe.taskId.length === 0 ||
    !Number.isInteger(probe.retentionFloor) ||
    probe.retentionFloor < 2 ||
    probe.events.length === 0
  ) {
    return { ok: false, label: REPLAY_STREAM_INVALID };
  }
  let probePreviousSeq = -1;
  for (const probeEvent of probe.events) {
    if (
      probeEvent.project_id !== input.projectId ||
      probeEvent.task_id !== probe.taskId ||
      probeEvent.seq < probe.retentionFloor ||
      probeEvent.seq <= probePreviousSeq
    ) {
      return { ok: false, label: REPLAY_STREAM_INVALID };
    }
    probePreviousSeq = probeEvent.seq;
  }
  const beforeFloor = encodeCursor(
    input.cursorKey,
    input.projectId,
    probe.taskId,
    probe.retentionFloor - 2,
  );
  if (!beforeFloor.ok) {
    return { ok: false, label: beforeFloor.label };
  }

  return {
    ok: true,
    value: [
      {
        id: 'from-start',
        label: 'From start',
        taskId: input.taskId,
        events: input.events,
        retentionFloor: taskFloor,
        cursor: null,
      },
      {
        id: 'saved',
        label: 'Saved cursor',
        taskId: input.taskId,
        events: input.events,
        retentionFloor: taskFloor,
        cursor: saved.value,
      },
      {
        id: 'tampered',
        label: 'Tampered cursor',
        taskId: input.taskId,
        events: input.events,
        retentionFloor: taskFloor,
        cursor: tamperCursor(saved.value),
      },
      {
        id: 'cross-project',
        label: 'Cross-project cursor',
        taskId: input.taskId,
        events: input.events,
        retentionFloor: taskFloor,
        cursor: crossProject.value,
      },
      {
        id: 'cross-task',
        label: 'Cross-task cursor',
        taskId: input.taskId,
        events: input.events,
        retentionFloor: taskFloor,
        cursor: crossTask.value,
      },
      {
        id: 'malformed',
        label: 'Malformed cursor',
        taskId: input.taskId,
        events: input.events,
        retentionFloor: taskFloor,
        cursor: 'not-a-cursor',
      },
      {
        id: 'future',
        label: 'Future cursor',
        taskId: input.taskId,
        events: input.events,
        retentionFloor: taskFloor,
        cursor: future.value,
      },
      {
        id: 'resync',
        label: 'Retention floor',
        taskId: probe.taskId,
        events: probe.events,
        retentionFloor: probe.retentionFloor,
        cursor: beforeFloor.value,
      },
    ],
  };
}
