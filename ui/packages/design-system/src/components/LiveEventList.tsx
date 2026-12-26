import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import type { ActivityItem, LiveEntry } from '../activity';
import type { ParseResult } from '../events';
import { LIVE_PAYLOAD_INVALID, liveErrorLabel, type LiveToolReport } from '../live';

// Sub-pixel rounding under zoom must still count as the end of the list.
const END_SLACK_PX = 2;

function EventCells({ item }: { item: ActivityItem }) {
  return (
    <>
      <span className="sb-live-event-seq">#{item.seq}</span>
      <span className={`ph ${item.icon}`} aria-hidden="true" />
      <span className="sb-live-event-label">{item.label}</span>
      {item.detail !== null ? <span className="sb-live-event-detail">{item.detail}</span> : null}
    </>
  );
}

function EventRow({ item }: { item: ActivityItem }) {
  return (
    <li data-testid={`live-event-${item.seq}`}>
      <EventCells item={item} />
    </li>
  );
}

type ResultState = 'loading' | ParseResult<LiveToolReport>;

export type LoadLiveResult = (seq: number) => Promise<ParseResult<LiveToolReport>>;

function confirmedSeq(items: readonly ActivityItem[]): number | undefined {
  return items.find((item) => item.type === 'effect_confirmed')?.seq;
}

/** Failures of the client itself have no server error label. */
function resultFailure(label: string): string {
  if (label === 'network_error') {
    return 'The product API is not reachable';
  }
  return label === LIVE_PAYLOAD_INVALID ? 'Unexpected product API response' : liveErrorLabel(label);
}

/** Recorded tool output is untrusted and is rendered as text only. */
function EffectResult({ result }: { result: ResultState | null }) {
  if (result !== null && result !== 'loading' && result.ok) {
    return (
      <dl className="sb-live-effect-result" data-testid="live-effect-result">
        <dt>Test</dt>
        <dd>{result.value.test}</dd>
        <dt>File</dt>
        <dd>{result.value.file}</dd>
        <dt>Line</dt>
        <dd>{result.value.line}</dd>
      </dl>
    );
  }
  let message = 'Loading result…';
  if (result === null) {
    message = 'No confirmed result.';
  } else if (result !== 'loading' && !result.ok) {
    message =
      result.label === 'result_unsupported'
        ? 'This result cannot be shown here.'
        : `Result not loaded: ${resultFailure(result.label)}. Close and open the entry to try again.`;
  }
  return (
    <p className="sb-live-effect-result" role="status" data-testid="live-effect-result">
      {message}
    </p>
  );
}

function EffectRow({
  seq,
  items,
  open,
  result,
  onToggle,
}: {
  seq: number;
  items: readonly ActivityItem[];
  open: boolean;
  result: ResultState | null;
  onToggle: () => void;
}) {
  const eventsId = useId();
  const latest = items[items.length - 1]!;
  return (
    <li className="sb-live-effect" data-testid={`live-effect-${seq}`}>
      <button
        type="button"
        className="sb-live-effect-toggle"
        aria-expanded={open}
        aria-controls={eventsId}
        onClick={onToggle}
      >
        <span className={`ph ${open ? 'ph-caret-down' : 'ph-caret-right'}`} aria-hidden="true" />
        <EventCells item={{ ...latest, seq }} />
        <span className="sb-live-event-detail">
          {items.length === 1 ? '1 event' : `${items.length} events`}
        </span>
      </button>
      <ol id={eventsId} className="sb-live-effect-events" hidden={!open}>
        {items.map((item) => (
          <EventRow key={item.seq} item={item} />
        ))}
      </ol>
      {open ? <EffectResult result={result} /> : null}
    </li>
  );
}

/**
 * Bounded event list that follows the latest entry until the reader scrolls up.
 * The follow state is view-local: remount it (`key`) to start at the latest again.
 */
export function LiveEventList({
  entries,
  loadResult,
}: {
  entries: readonly LiveEntry[];
  loadResult: LoadLiveResult;
}) {
  const listRef = useRef<HTMLOListElement>(null);
  const followRef = useRef(true);
  const lastTopRef = useRef(0);
  const [following, setFollowing] = useState(true);
  // Expanded effect entries, by the sequence of their first event.
  const [open, setOpen] = useState<ReadonlySet<number>>(new Set());
  // Tool results by the sequence of their confirmation, loaded when first opened.
  const [results, setResults] = useState<ReadonlyMap<number, ResultState>>(new Map());
  // True from the reader opening or closing an entry until the list changes otherwise.
  const heldRef = useRef(false);
  const setResult = (seq: number, result: ResultState) =>
    setResults((current) => new Map(current).set(seq, result));
  const toggle = (seq: number, resultSeq: number | undefined) => {
    heldRef.current = true;
    const next = new Set(open);
    if (!next.delete(seq)) {
      next.add(seq);
      // A failed load, also one that failed while closed, is retried on opening.
      const known = resultSeq === undefined ? undefined : results.get(resultSeq);
      if (resultSeq !== undefined && typeof known === 'object' && !known.ok) {
        const kept = new Map(results);
        kept.delete(resultSeq);
        setResults(kept);
      }
    }
    setOpen(next);
  };

  const follow = (next: boolean) => {
    followRef.current = next;
    setFollowing(next);
  };
  const atEnd = (list: HTMLOListElement) =>
    list.scrollHeight - list.clientHeight - list.scrollTop <= END_SLACK_PX;
  const toEnd = (list: HTMLOListElement) => {
    list.scrollTop = list.scrollHeight;
    lastTopRef.current = list.scrollTop;
  };

  // Native anchoring is off while following (see the stylesheet), so layout changes
  // never move the list up; only the reader does.
  const movedUp = (list: HTMLOListElement) =>
    list.scrollTop < lastTopRef.current - END_SLACK_PX && !atEnd(list);
  const keepPinned = () => {
    const list = listRef.current;
    if (list === null || !followRef.current) {
      return;
    }
    // The reader may have moved up before the scroll event was delivered.
    if (movedUp(list)) {
      follow(false);
      return;
    }
    toEnd(list);
  };

  useLayoutEffect(() => {
    heldRef.current = false;
    keepPinned();
  }, [entries]);

  // Opening or closing an entry never scrolls; it only decides whether the list still
  // follows. This runs before the resize observer, which would otherwise pin a grown list.
  useLayoutEffect(() => {
    const list = listRef.current;
    if (list !== null) {
      lastTopRef.current = list.scrollTop;
      follow(atEnd(list));
    }
  }, [open]);

  // A result belongs to the reader's opening, unless the list changed since.
  useLayoutEffect(() => {
    const list = listRef.current;
    if (list === null) {
      return;
    }
    if (heldRef.current) {
      lastTopRef.current = list.scrollTop;
      follow(atEnd(list));
    } else {
      keepPinned();
    }
  }, [results]);

  useEffect(() => {
    for (const entry of entries) {
      if (entry.kind !== 'effect' || !open.has(entry.seq)) {
        continue;
      }
      const seq = confirmedSeq(entry.items);
      if (seq !== undefined && !results.has(seq)) {
        setResult(seq, 'loading');
        void loadResult(seq).then((result) => setResult(seq, result));
      }
    }
  }, [entries, open, results]);

  // A resize rewraps rows without new events. The callback reads only refs.
  useLayoutEffect(() => {
    if (listRef.current === null || typeof ResizeObserver === 'undefined') {
      return;
    }
    const observer = new ResizeObserver(keepPinned);
    observer.observe(listRef.current);
    return () => observer.disconnect();
  }, []);

  return (
    <>
      <ol
        ref={listRef}
        className="sb-live-events"
        data-testid="live-events"
        aria-label="Recorded events"
        tabIndex={0}
        data-following={following}
        onScroll={(event) => {
          const list = event.currentTarget;
          if (atEnd(list)) {
            lastTopRef.current = list.scrollTop;
            follow(true);
          } else if (movedUp(list)) {
            // A late scroll event after a rewrap is not at the end either, but did not move up.
            follow(false);
          }
        }}
      >
        {entries.map((entry) =>
          entry.kind === 'event' ? (
            <EventRow key={entry.item.seq} item={entry.item} />
          ) : (
            <EffectRow
              key={entry.seq}
              seq={entry.seq}
              items={entry.items}
              open={open.has(entry.seq)}
              result={
                confirmedSeq(entry.items) === undefined
                  ? null
                  : (results.get(confirmedSeq(entry.items)!) ?? 'loading')
              }
              onToggle={() => toggle(entry.seq, confirmedSeq(entry.items))}
            />
          ),
        )}
      </ol>
      <div className="sb-live-actions">
        {/* aria-disabled, not disabled: a focused button must keep its focus. */}
        <button
          type="button"
          className="sb-live-button"
          data-testid="live-jump-latest"
          aria-disabled={following}
          onClick={() => {
            if (listRef.current !== null) {
              heldRef.current = false;
              follow(true);
              toEnd(listRef.current);
            }
          }}
        >
          Jump to latest
        </button>
      </div>
    </>
  );
}
