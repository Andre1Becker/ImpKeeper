import { useLayoutEffect, useRef, useState } from 'react';
import type { ActivityItem } from '../activity';

// Sub-pixel rounding under zoom must still count as the end of the list.
const END_SLACK_PX = 2;

/**
 * Bounded event list that follows the latest entry until the reader scrolls up.
 * The follow state is view-local: remount it (`key`) to start at the latest again.
 */
export function LiveEventList({ items }: { items: readonly ActivityItem[] }) {
  const listRef = useRef<HTMLOListElement>(null);
  const followRef = useRef(true);
  const lastTopRef = useRef(0);
  const [following, setFollowing] = useState(true);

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

  useLayoutEffect(keepPinned, [items]);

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
        {items.map((item) => (
          <li key={item.seq} data-testid={`live-event-${item.seq}`}>
            <span className="sb-live-event-seq">#{item.seq}</span>
            <span className={`ph ${item.icon}`} aria-hidden="true" />
            <span className="sb-live-event-label">{item.label}</span>
            {item.detail !== null ? (
              <span className="sb-live-event-detail">{item.detail}</span>
            ) : null}
          </li>
        ))}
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
