import { createHash, createHmac } from 'node:crypto';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  CURSOR_CROSS_PROJECT,
  CURSOR_CROSS_TASK,
  CURSOR_FUTURE,
  CURSOR_KEY_INVALID,
  CURSOR_MALFORMED,
  CURSOR_TAMPERED,
  CURSOR_UNSUPPORTED_VERSION,
  EVENT_SCHEMA_VERSION,
  REPLAY_STREAM_INVALID,
  RESYNC_REQUIRED,
  buildReplayProbes,
  bytesToHex,
  decodeCursor,
  encodeCursor,
  hmacSha256Hex,
  replayFixtureTask,
  sha256Hex,
  type EventEnvelope,
  type EventType,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const cursorSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-core/src/cursor.rs'),
  'utf8',
);

// Cursor produced by the Rust `synapbench_core::cursor::encode_cursor` with this
// simulation key (verified against the Rust crate before recording the vector).
const RUST_CURSOR_KEY = 'Local simulation replay cursor fixture key; not a credential';
const RUST_CURSOR =
  'v1.7b2276223a312c2270726f6a6563745f6964223a2270726f6a6563742d74696465706f6f6c222c227461736b5f6964223a227461736b2d63616368652d7175657374696f6e222c22736571223a327d.cb44c268c2e05521f5b8e22e6493810d8561074babac50387a95ee7c94631f2d';

function cursor(secret: string, projectId: string, taskId: string, seq: number): string {
  const encoded = encodeCursor(secret, projectId, taskId, seq);
  if (!encoded.ok) {
    throw new Error(encoded.label);
  }
  return encoded.value;
}

function craftCursor(secret: string, payload: Record<string, unknown> | Uint8Array): string {
  const bytes =
    payload instanceof Uint8Array ? payload : new TextEncoder().encode(JSON.stringify(payload));
  return `v1.${bytesToHex(bytes)}.${hmacSha256Hex(secret, bytes)}`;
}

function craftRawCursor(secret: string, raw: string): string {
  const bytes = new TextEncoder().encode(raw);
  return `v1.${bytesToHex(bytes)}.${hmacSha256Hex(secret, bytes)}`;
}

function envelope(
  seq: number,
  taskId = 'task-a',
  projectId = 'project-a',
  type: EventType = 'task_created',
  payload: Record<string, unknown> = { title: 'Task' },
): EventEnvelope {
  return {
    seq,
    project_id: projectId,
    task_id: taskId,
    type,
    payload,
    state_version: seq,
    created_at: 1_768_000_000 + seq,
    schema_version: EVENT_SCHEMA_VERSION,
  };
}

describe('cursor crypto primitives', () => {
  it('matches SHA-256 and RFC 4231 HMAC-SHA256 test vectors', () => {
    expect(sha256Hex('')).toBe('e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855');
    expect(sha256Hex('abc')).toBe(
      'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
    );
    expect(hmacSha256Hex('Jefe', 'what do ya want for nothing?')).toBe(
      '5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843',
    );
    const longKey = new Uint8Array(131).fill(0xaa);
    expect(hmacSha256Hex(longKey, 'Test Using Larger Than Block-Size Key - Hash Key First')).toBe(
      '60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54',
    );
  });

  it('agrees with Node crypto for messages and keys of several sizes', () => {
    const samples = [
      '',
      'abc',
      RUST_CURSOR_KEY,
      '{"v":1,"project_id":"project-a","task_id":"task-a","seq":7}',
      'x'.repeat(200),
    ];
    for (const sample of samples) {
      expect(sha256Hex(sample)).toBe(createHash('sha256').update(sample).digest('hex'));
      expect(hmacSha256Hex(RUST_CURSOR_KEY, sample)).toBe(
        createHmac('sha256', RUST_CURSOR_KEY).update(sample).digest('hex'),
      );
    }
  });

  it('matches the WP01 Rust cursor implementation and source contract', () => {
    expect(cursor(RUST_CURSOR_KEY, 'project-tidepool', 'task-cache-question', 2)).toBe(RUST_CURSOR);
    expect(decodeCursor(RUST_CURSOR_KEY, RUST_CURSOR)).toEqual({
      ok: true,
      claims: {
        v: 1,
        project_id: 'project-tidepool',
        task_id: 'task-cache-question',
        seq: 2,
      },
    });
    expect(cursorSource).toContain('type HmacSha256 = Hmac<Sha256>;');
    expect(cursorSource).toMatch(/format!\(\s*"v\{\}\.\{\}\.\{\}"/);
    expect(cursorSource).toMatch(
      /pub struct CursorClaims \{\s*pub v: u8,\s*pub project_id: String,\s*pub task_id: String,\s*pub seq: i64,/,
    );
  });
});

describe('signed cursor decoding', () => {
  const valid = cursor(RUST_CURSOR_KEY, 'project-a', 'task-a', 3);

  it('accepts uppercase hex and rejects tampered payload, signature and wrong key', () => {
    const uppercase = valid
      .split('.')
      .map((part, index) => (index === 0 ? part : part.toUpperCase()));
    expect(decodeCursor(RUST_CURSOR_KEY, uppercase.join('.'))).toEqual({
      ok: true,
      claims: { v: 1, project_id: 'project-a', task_id: 'task-a', seq: 3 },
    });

    const parts = valid.split('.');
    const payload = parts[1]!;
    const tamperedPayload = `${payload.slice(0, 1) === '0' ? '1' : '0'}${payload.slice(1)}`;
    expect(decodeCursor(RUST_CURSOR_KEY, `${parts[0]}.${tamperedPayload}.${parts[2]}`)).toEqual({
      ok: false,
      label: CURSOR_TAMPERED,
    });
    const signature = parts[2]!;
    const tamperedSignature = `${signature.slice(0, 1) === '0' ? '1' : '0'}${signature.slice(1)}`;
    expect(decodeCursor(RUST_CURSOR_KEY, `${parts[0]}.${payload}.${tamperedSignature}`)).toEqual({
      ok: false,
      label: CURSOR_TAMPERED,
    });
    expect(decodeCursor('different-key', valid)).toEqual({
      ok: false,
      label: CURSOR_TAMPERED,
    });
  });

  it('rejects malformed strings, unsupported versions and non-canonical claims', () => {
    expect(decodeCursor('', valid)).toEqual({ ok: false, label: CURSOR_KEY_INVALID });
    expect(decodeCursor(RUST_CURSOR_KEY, 'not-a-cursor')).toEqual({
      ok: false,
      label: CURSOR_MALFORMED,
    });
    expect(decodeCursor(RUST_CURSOR_KEY, 'v2.00.00')).toEqual({
      ok: false,
      label: CURSOR_UNSUPPORTED_VERSION,
    });
    expect(decodeCursor(RUST_CURSOR_KEY, 'v256.00.00')).toEqual({
      ok: false,
      label: CURSOR_MALFORMED,
    });
    expect(decodeCursor(RUST_CURSOR_KEY, 'v1..')).toEqual({
      ok: false,
      label: CURSOR_TAMPERED,
    });
    expect(
      decodeCursor(
        RUST_CURSOR_KEY,
        craftRawCursor(
          RUST_CURSOR_KEY,
          '{"v":1,"v":1,"project_id":"project-a","task_id":"task-a","seq":2}',
        ),
      ),
    ).toEqual({ ok: false, label: CURSOR_MALFORMED });
    expect(
      decodeCursor(
        RUST_CURSOR_KEY,
        craftRawCursor(
          RUST_CURSOR_KEY,
          '{"v":1,"project_id":"project-a","task_id":"task-a","seq":-1}',
        ),
      ),
    ).toEqual({ ok: false, label: CURSOR_MALFORMED });
    expect(
      decodeCursor(
        RUST_CURSOR_KEY,
        craftRawCursor(
          RUST_CURSOR_KEY,
          '{"v":1,"project_id":"project-a","task_id":"task-a","seq":2.0}',
        ),
      ),
    ).toEqual({ ok: false, label: CURSOR_MALFORMED });
    expect(
      decodeCursor(
        RUST_CURSOR_KEY,
        craftRawCursor(
          RUST_CURSOR_KEY,
          '{"v":1,"project_id":"project-a","task_id":"task-a","seq":1e0}',
        ),
      ),
    ).toEqual({ ok: false, label: CURSOR_MALFORMED });
    expect(
      decodeCursor(
        RUST_CURSOR_KEY,
        craftRawCursor(
          RUST_CURSOR_KEY,
          '{"v":1, "project_id":"project-a","task_id":"task-a","seq":2}',
        ),
      ),
    ).toEqual({ ok: false, label: CURSOR_MALFORMED });
    expect(
      decodeCursor(
        RUST_CURSOR_KEY,
        craftRawCursor(
          RUST_CURSOR_KEY,
          '{"v":1,"task_id":"task-a","project_id":"project-a","seq":2}',
        ),
      ),
    ).toEqual({ ok: false, label: CURSOR_MALFORMED });
    expect(
      decodeCursor(
        RUST_CURSOR_KEY,
        craftCursor(RUST_CURSOR_KEY, { v: 2, project_id: 'project-a', task_id: 'task-a', seq: 3 }),
      ),
    ).toEqual({ ok: false, label: CURSOR_UNSUPPORTED_VERSION });
    expect(
      decodeCursor(
        RUST_CURSOR_KEY,
        craftCursor(RUST_CURSOR_KEY, {
          v: 1,
          project_id: 'project-a',
          task_id: 'task-a',
          seq: 3,
          extra: 'not-canonical',
        }),
      ),
    ).toEqual({ ok: false, label: CURSOR_MALFORMED });
    expect(
      decodeCursor(
        RUST_CURSOR_KEY,
        craftCursor(RUST_CURSOR_KEY, { v: 1, project_id: 'project-a', task_id: 'task-a' }),
      ),
    ).toEqual({ ok: false, label: CURSOR_MALFORMED });
    expect(
      decodeCursor(
        RUST_CURSOR_KEY,
        craftCursor(RUST_CURSOR_KEY, {
          v: 1,
          project_id: 'project-a',
          task_id: 'task-a',
          seq: '3',
        }),
      ),
    ).toEqual({ ok: false, label: CURSOR_MALFORMED });
    expect(
      decodeCursor(RUST_CURSOR_KEY, craftCursor(RUST_CURSOR_KEY, new Uint8Array([0xff, 0xfe]))),
    ).toEqual({ ok: false, label: CURSOR_MALFORMED });
    expect(encodeCursor('', 'project-a', 'task-a', 1)).toEqual({
      ok: false,
      label: CURSOR_KEY_INVALID,
    });
    expect(encodeCursor(RUST_CURSOR_KEY, 'project-a', 'task-a', -1)).toEqual({
      ok: false,
      label: CURSOR_MALFORMED,
    });
  });
});

describe('read-only fixture replay', () => {
  const stream = [
    envelope(1),
    envelope(2, 'task-a', 'project-a', 'task_status_changed', { status: 'running' }),
    envelope(3, 'task-a', 'project-a', 'checkpoint_saved', { step: 'one' }),
    envelope(4, 'task-a', 'project-a', 'task_status_changed', { status: 'completed' }),
  ];
  const input = {
    cursorKey: RUST_CURSOR_KEY,
    projectId: 'project-a',
    taskId: 'task-a',
    events: stream,
    retentionFloor: null,
  };

  it('replays from start and from a saved cursor without gaps or duplicates', () => {
    const start = replayFixtureTask(input);
    expect(start.kind).toBe('events');
    if (start.kind !== 'events') return;
    expect(start.page.events.map((event) => event.seq)).toEqual([1, 2, 3, 4]);
    expect(start.page.nextCursor).not.toBeNull();
    expect(decodeCursor(RUST_CURSOR_KEY, start.page.nextCursor!)).toMatchObject({
      ok: true,
      claims: { seq: 4 },
    });

    const saved = cursor(RUST_CURSOR_KEY, 'project-a', 'task-a', 2);
    const mid = replayFixtureTask({ ...input, cursor: saved });
    expect(mid.kind).toBe('events');
    if (mid.kind !== 'events') return;
    const returned = mid.page.events.map((event) => event.seq);
    expect(returned).toEqual([3, 4]);
    expect(returned).toEqual(stream.slice(2).map((event) => event.seq));
    expect(new Set(returned).size).toBe(returned.length);
    expect(returned.every((seq) => seq > 2)).toBe(true);
    expect(decodeCursor(RUST_CURSOR_KEY, mid.page.nextCursor!)).toMatchObject({
      ok: true,
      claims: { project_id: 'project-a', task_id: 'task-a', seq: 4 },
    });

    const end = replayFixtureTask({ ...input, cursor: mid.page.nextCursor! });
    expect(end).toEqual({
      kind: 'events',
      page: { events: [], nextCursor: mid.page.nextCursor },
    });
    const fromLast = replayFixtureTask({
      ...input,
      cursor: cursor(RUST_CURSOR_KEY, 'project-a', 'task-a', 4),
    });
    expect(fromLast.kind).toBe('events');
    if (fromLast.kind === 'events') {
      expect(fromLast.page.events).toEqual([]);
      expect(decodeCursor(RUST_CURSOR_KEY, fromLast.page.nextCursor!)).toMatchObject({
        ok: true,
        claims: { seq: 4 },
      });
    }
  });

  it('fails closed with fixed resync labels for invalid cursors', () => {
    const saved = cursor(RUST_CURSOR_KEY, 'project-a', 'task-a', 2);
    const parts = saved.split('.');
    const tamperedPayload = `${parts[1]!.slice(0, 1) === '0' ? '1' : '0'}${parts[1]!.slice(1)}`;
    const tampered = `${parts[0]}.${tamperedPayload}.${parts[2]}`;

    const cases: Array<[string, string, Record<string, unknown>]> = [
      [tampered, CURSOR_TAMPERED, {}],
      [cursor(RUST_CURSOR_KEY, 'project-b', 'task-a', 2), CURSOR_CROSS_PROJECT, {}],
      [cursor(RUST_CURSOR_KEY, 'project-a', 'task-b', 2), CURSOR_CROSS_TASK, {}],
      ['not-a-cursor', CURSOR_MALFORMED, {}],
      ['v2.00.00', CURSOR_UNSUPPORTED_VERSION, {}],
      [cursor(RUST_CURSOR_KEY, 'project-a', 'task-a', 999), CURSOR_FUTURE, { maxSeq: 4 }],
      [
        craftCursor(RUST_CURSOR_KEY, { v: 2, project_id: 'project-a', task_id: 'task-a', seq: 2 }),
        CURSOR_UNSUPPORTED_VERSION,
        {},
      ],
    ];
    for (const [invalid, reason, extra] of cases) {
      const result = replayFixtureTask({ ...input, cursor: invalid });
      expect(result.kind, invalid).toBe('resync');
      if (result.kind === 'resync') {
        expect(result.reason, invalid).toBe(reason);
        expect(result).toMatchObject(extra);
      }
    }
  });

  it('returns ResyncRequired before the retention floor and allows the floor boundary', () => {
    const retained = {
      cursorKey: RUST_CURSOR_KEY,
      projectId: 'project-a',
      taskId: 'task-a',
      events: [
        envelope(7, 'task-a', 'project-a', 'task_created'),
        envelope(8, 'task-a', 'project-a', 'checkpoint_saved'),
      ],
      retentionFloor: 7,
    };
    const beforeFloor = replayFixtureTask({
      ...retained,
      cursor: cursor(RUST_CURSOR_KEY, 'project-a', 'task-a', 5),
    });
    expect(beforeFloor).toEqual({
      kind: 'resync',
      reason: RESYNC_REQUIRED,
      cursorSeq: 5,
      minSeq: 7,
    });
    const atFloor = replayFixtureTask({
      ...retained,
      cursor: cursor(RUST_CURSOR_KEY, 'project-a', 'task-a', 6),
    });
    expect(atFloor.kind).toBe('events');
    if (atFloor.kind === 'events') {
      expect(atFloor.page.events.map((event) => event.seq)).toEqual([7, 8]);
    }
    const fromStart = replayFixtureTask(retained);
    expect(fromStart).toEqual({
      kind: 'resync',
      reason: RESYNC_REQUIRED,
      cursorSeq: 0,
      minSeq: 7,
    });
  });

  it('rejects a malformed recorded stream, invalid floor and missing cursor key', () => {
    const duplicate = replayFixtureTask({
      ...input,
      events: [envelope(1), envelope(1)],
    });
    expect(duplicate).toMatchObject({ kind: 'resync', reason: REPLAY_STREAM_INVALID });
    const outOfOrder = replayFixtureTask({
      ...input,
      events: [envelope(2), envelope(1)],
    });
    expect(outOfOrder).toMatchObject({ kind: 'resync', reason: REPLAY_STREAM_INVALID });
    const crossProject = replayFixtureTask({
      ...input,
      events: [envelope(1, 'task-a', 'project-b')],
    });
    expect(crossProject).toMatchObject({ kind: 'resync', reason: REPLAY_STREAM_INVALID });
    const badSchema = replayFixtureTask({
      ...input,
      events: [{ ...envelope(1), schema_version: 2 }],
    });
    expect(badSchema).toMatchObject({ kind: 'resync', reason: REPLAY_STREAM_INVALID });
    const unknownType = replayFixtureTask({
      ...input,
      events: [{ ...envelope(1), type: 'invented_event' }],
    });
    expect(unknownType).toMatchObject({ kind: 'resync', reason: REPLAY_STREAM_INVALID });
    const badFloor = replayFixtureTask({ ...input, retentionFloor: -1 });
    expect(badFloor).toMatchObject({ kind: 'resync', reason: REPLAY_STREAM_INVALID });
    const zeroFloor = replayFixtureTask({ ...input, retentionFloor: 0 });
    expect(zeroFloor).toMatchObject({ kind: 'resync', reason: REPLAY_STREAM_INVALID });
    const badKey = replayFixtureTask({ ...input, cursorKey: '' });
    expect(badKey).toMatchObject({ kind: 'resync', reason: CURSOR_KEY_INVALID });
  });

  it('verifies the cursor before stream revalidation and never mutates its input', () => {
    const snapshot = structuredClone(input);
    const saved = cursor(RUST_CURSOR_KEY, 'project-a', 'task-a', 2);
    const parts = saved.split('.');
    const tamperedPayload = `${parts[1]!.slice(0, 1) === '0' ? '1' : '0'}${parts[1]!.slice(1)}`;
    const tampered = `${parts[0]}.${tamperedPayload}.${parts[2]}`;
    const duplicateStream = [envelope(1), envelope(1)];
    expect(
      replayFixtureTask({ ...input, events: duplicateStream, cursor: tampered }),
    ).toMatchObject({ kind: 'resync', reason: CURSOR_TAMPERED });
    expect(input).toEqual(snapshot);
    expect(
      replayFixtureTask({
        ...input,
        events: duplicateStream,
        cursor: cursor(RUST_CURSOR_KEY, 'project-b', 'task-a', 1),
      }),
    ).toMatchObject({ kind: 'resync', reason: CURSOR_CROSS_PROJECT });
    expect(input).toEqual(snapshot);
    expect(replayFixtureTask({ ...input, cursor: saved })).toMatchObject({ kind: 'events' });
    expect(input).toEqual(snapshot);
    expect(replayFixtureTask(input)).toMatchObject({ kind: 'events' });
    expect(input).toEqual(snapshot);
  });

  it('builds deterministic probe cursors for every required resync case', () => {
    const codingStream = [
      envelope(5, 'task-coding', 'project-a'),
      envelope(6, 'task-coding', 'project-a'),
      envelope(7, 'task-coding', 'project-a'),
      envelope(8, 'task-coding', 'project-a'),
    ];
    const retentionProbe = {
      taskId: 'task-retained',
      retentionFloor: 16,
      events: [
        envelope(16, 'task-retained', 'project-a'),
        envelope(17, 'task-retained', 'project-a'),
      ],
    };
    const built = buildReplayProbes({
      cursorKey: RUST_CURSOR_KEY,
      projectId: 'project-a',
      taskId: 'task-coding',
      events: codingStream,
      retentionProbe,
    });
    expect(built.ok).toBe(true);
    if (!built.ok) return;
    expect(built.value.map((probe) => probe.id)).toEqual([
      'from-start',
      'saved',
      'tampered',
      'cross-project',
      'cross-task',
      'malformed',
      'future',
      'resync',
    ]);
    const byId = new Map(built.value.map((probe) => [probe.id, probe]));
    const run = (id: string) => {
      const probe = byId.get(id as never);
      if (!probe) throw new Error(`missing probe ${id}`);
      return replayFixtureTask({
        cursorKey: RUST_CURSOR_KEY,
        projectId: 'project-a',
        taskId: probe.taskId,
        events: probe.events,
        retentionFloor: probe.retentionFloor,
        cursor: probe.cursor,
      });
    };
    const fromStart = run('from-start');
    expect(fromStart.kind).toBe('events');
    if (fromStart.kind === 'events') {
      expect(fromStart.page.events.map((event) => event.seq)).toEqual([5, 6, 7, 8]);
    }
    const saved = run('saved');
    expect(saved.kind).toBe('events');
    if (saved.kind === 'events') {
      expect(saved.page.events.map((event) => event.seq)).toEqual([6, 7, 8]);
    }
    const expected: Array<[string, string]> = [
      ['tampered', CURSOR_TAMPERED],
      ['cross-project', CURSOR_CROSS_PROJECT],
      ['cross-task', CURSOR_CROSS_TASK],
      ['malformed', CURSOR_MALFORMED],
      ['future', CURSOR_FUTURE],
      ['resync', RESYNC_REQUIRED],
    ];
    for (const [id, reason] of expected) {
      const result = run(id);
      expect(result.kind, id).toBe('resync');
      if (result.kind === 'resync') {
        expect(result.reason, id).toBe(reason);
      }
    }
  });

  it('applies the task retention floor to task probes and rejects invalid probe streams', () => {
    const flooredStream = [
      envelope(5, 'task-coding', 'project-a'),
      envelope(6, 'task-coding', 'project-a'),
      envelope(7, 'task-coding', 'project-a'),
      envelope(8, 'task-coding', 'project-a'),
    ];
    const retentionProbe = {
      taskId: 'task-retained',
      retentionFloor: 16,
      events: [
        envelope(16, 'task-retained', 'project-a'),
        envelope(17, 'task-retained', 'project-a'),
      ],
    };
    const built = buildReplayProbes({
      cursorKey: RUST_CURSOR_KEY,
      projectId: 'project-a',
      taskId: 'task-coding',
      events: flooredStream,
      retentionFloor: 5,
      retentionProbe,
    });
    expect(built.ok).toBe(true);
    if (!built.ok) return;
    const byId = new Map(built.value.map((probe) => [probe.id, probe]));
    const run = (id: string) => {
      const probe = byId.get(id as never);
      if (!probe) throw new Error(`missing probe ${id}`);
      return replayFixtureTask({
        cursorKey: RUST_CURSOR_KEY,
        projectId: 'project-a',
        taskId: probe.taskId,
        events: probe.events,
        retentionFloor: probe.retentionFloor,
        cursor: probe.cursor,
      });
    };
    expect(byId.get('tampered')?.retentionFloor).toBe(5);
    expect(run('from-start')).toMatchObject({
      kind: 'resync',
      reason: RESYNC_REQUIRED,
      cursorSeq: 0,
      minSeq: 5,
    });
    const saved = run('saved');
    expect(saved.kind).toBe('events');
    if (saved.kind === 'events') {
      expect(saved.page.events.map((event) => event.seq)).toEqual([6, 7, 8]);
    }
    expect(run('future')).toMatchObject({ kind: 'resync', reason: CURSOR_FUTURE });
    expect(run('tampered')).toMatchObject({ kind: 'resync', reason: CURSOR_TAMPERED });

    const emptyProbe = buildReplayProbes({
      cursorKey: RUST_CURSOR_KEY,
      projectId: 'project-a',
      taskId: 'task-coding',
      events: flooredStream,
      retentionProbe: { taskId: 'task-retained', retentionFloor: 16, events: [] },
    });
    expect(emptyProbe).toEqual({ ok: false, label: REPLAY_STREAM_INVALID });
    const invalidTaskFloor = buildReplayProbes({
      cursorKey: RUST_CURSOR_KEY,
      projectId: 'project-a',
      taskId: 'task-coding',
      events: flooredStream,
      retentionFloor: 0,
      retentionProbe,
    });
    expect(invalidTaskFloor).toEqual({ ok: false, label: REPLAY_STREAM_INVALID });
  });
});
