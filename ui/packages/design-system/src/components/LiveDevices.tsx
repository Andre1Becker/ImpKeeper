import { useEffect, useRef, useState, type ReactNode } from 'react';
import { revokeLiveSession } from '../live';
import {
  changeLiveWorker,
  fetchLiveDevices,
  issueLivePairingLink,
  type LiveDeviceList,
  type LivePairingLink,
} from '../live-devices';

export interface LiveDevicesProps {
  apiBase: string;
  project: string;
  csrfToken: string;
  fetchImpl?: typeof fetch;
  /** This browser's own pairing was revoked. */
  onRevokedSelf: () => void;
}

type Action =
  | { kind: 'device'; id: string; name: string; current: boolean }
  | { kind: 'confirm'; id: string; name: string; type: string; address: string }
  | { kind: 'revoke'; id: string; name: string };

/** The entry changed under the list; the list is loaded again. */
const STALE = ['not_waiting', 'worker not found', 'session not found'];

function errorText(label: string): string {
  switch (label) {
    case 'not_waiting':
      return 'This worker is no longer waiting for confirmation. The devices were loaded again.';
    case 'worker not found':
    case 'session not found':
      return 'This entry no longer exists. The devices were loaded again.';
    case 'https_origin_required':
      return 'Pairing a phone needs an HTTPS address. Open this view over HTTPS.';
    case 'source_unavailable':
      return 'The service cannot do this now. Load the devices again before retrying.';
    case 'network_error':
      return 'Not confirmed: the service did not answer. Load the devices again before retrying.';
    case 'payload_invalid':
      return 'The service sent an unexpected answer. Load the devices again before retrying.';
    default:
      return 'The service refused the request. Load the devices again before retrying.';
  }
}

function time(seconds: number): string {
  return new Date(seconds * 1000).toLocaleString();
}

/** Black on white in both appearances, with a four-module quiet zone. */
function QrCode({ modules }: { modules: string[] }) {
  const size = modules.length + 8;
  const path = modules
    .flatMap((row, y) =>
      [...row].map((module, x) => (module === '1' ? `M${x + 4} ${y + 4}h1v1h-1z` : '')),
    )
    .join('');
  return (
    <svg
      className="sb-live-qr"
      data-testid="live-pair-qr"
      role="img"
      aria-label="Pairing QR code. Scan it with the phone camera."
      viewBox={`0 0 ${size} ${size}`}
      shapeRendering="crispEdges"
    >
      <rect width={size} height={size} fill="#fff" />
      <path d={path} fill="#000" />
    </svg>
  );
}

export function LiveDevices({
  apiBase,
  project,
  csrfToken,
  fetchImpl,
  onRevokedSelf,
}: LiveDevicesProps) {
  const [list, setList] = useState<LiveDeviceList | null>(null);
  const [link, setLink] = useState<LivePairingLink | 'expired' | null>(null);
  const [action, setAction] = useState<Action | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<ReactNode>(null);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const triggerRef = useRef<HTMLElement | null>(null);
  const closeRef = useRef<HTMLButtonElement | null>(null);
  const headingRef = useRef<HTMLHeadingElement | null>(null);
  const pairRef = useRef<HTMLButtonElement | null>(null);
  const request = { apiBase, csrfToken, fetchImpl };

  const expiresIn = link === null || link === 'expired' ? null : link.expires_in_seconds;
  useEffect(() => {
    if (expiresIn === null) {
      return;
    }
    const timer = setTimeout(() => {
      setLink('expired');
      setStatus('The pairing QR code expired.');
    }, expiresIn * 1000);
    return () => clearTimeout(timer);
  }, [link, expiresIn]);

  useEffect(() => {
    if (action !== null) {
      closeRef.current?.focus();
    }
  }, [action]);

  /** One request at a time; a second click while one is open does nothing. */
  const run = async (work: () => Promise<unknown>) => {
    if (busyRef.current) {
      return;
    }
    busyRef.current = true;
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      await work();
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const load = async () => {
    const result = await fetchLiveDevices(request);
    setList(result.ok ? result.value : null);
    if (!result.ok) {
      setError(errorText(result.label));
    }
    return result.ok;
  };

  const pair = async () => {
    setLink(null);
    const result = await issueLivePairingLink({ ...request, project });
    if (result.ok) {
      setLink(result.value);
      setStatus('Pairing QR code shown.');
    } else {
      setError(errorText(result.label));
    }
  };

  const review = (next: Action) => {
    triggerRef.current = document.activeElement as HTMLElement | null;
    setAction(next);
  };

  const close = () => {
    setAction(null);
    triggerRef.current?.focus();
  };

  const hide = () => {
    setLink(null);
    setStatus(null);
    const button = pairRef.current;
    (button !== null && !button.disabled ? button : headingRef.current)?.focus();
  };

  const perform = async (chosen: Action) => {
    // The confirmation and often the row go away; keep focus on the card.
    headingRef.current?.focus();
    setAction(null);
    const result =
      chosen.kind === 'device'
        ? await revokeLiveSession({ ...request, sessionId: chosen.id })
        : await changeLiveWorker({ ...request, action: chosen.kind, workerId: chosen.id });
    if (!result.ok) {
      // A failed reload keeps its own message.
      if (!STALE.includes(result.label) || (await load())) {
        setError(errorText(result.label));
      }
      return;
    }
    if (chosen.kind === 'device' && chosen.current) {
      onRevokedSelf();
      return;
    }
    await load();
    setStatus(
      <>
        <bdi>{chosen.name}</bdi> {chosen.kind === 'confirm' ? 'confirmed.' : 'revoked.'}
      </>,
    );
  };

  return (
    <section className="sb-live-card" aria-label="Devices">
      <h2 ref={headingRef} tabIndex={-1}>
        Devices
      </h2>
      <div className="sb-live-actions">
        <button
          type="button"
          className="sb-live-button"
          data-testid="live-devices-load"
          disabled={busy}
          onClick={() => void run(load)}
        >
          Load devices
        </button>
        {list?.can_pair_phone === true ? (
          <button
            type="button"
            className="sb-live-button"
            data-testid="live-pair-phone"
            ref={pairRef}
            disabled={busy}
            onClick={() => void run(pair)}
          >
            Pair a phone
          </button>
        ) : null}
      </div>
      {list?.can_pair_phone === false ? (
        <p className="sb-live-hint" data-testid="live-pair-unavailable">
          Pairing a phone is not available: the service needs write access and a durable enrollment
          token store.
        </p>
      ) : null}
      {link !== null ? (
        <div className="sb-live-pair" data-testid="live-pair-panel">
          {link === 'expired' ? (
            <p className="sb-live-hint">The QR code expired. Choose Pair a phone for a new one.</p>
          ) : (
            <>
              <QrCode modules={link.modules} />
              <p className="sb-live-hint">
                Scan with the phone camera. It opens <code>{link.origin}</code>, pairs one device
                with full owner rights and is valid until {time(link.expires_at)}. Do not share it.
              </p>
            </>
          )}
          <div className="sb-live-actions">
            <button
              type="button"
              className="sb-live-button"
              data-testid="live-pair-hide"
              onClick={hide}
            >
              Hide
            </button>
          </div>
        </div>
      ) : null}
      {action !== null ? (
        <div className="sb-live-confirm" role="group" aria-label="Confirm device action">
          <p>
            {action.kind === 'confirm' ? (
              <>
                Confirm <bdi>{action.name}</bdi> ({action.id}), type {action.type}, from{' '}
                {action.address}? Confirm only the id that machine printed.
              </>
            ) : action.kind === 'device' && action.current ? (
              <>
                Revoke <bdi>{action.name}</bdi>? This is this browser: it is unpaired and leaves the
                view.
              </>
            ) : (
              <>
                Revoke <bdi>{action.name}</bdi> ({action.id})? It has to be paired again.
              </>
            )}
          </p>
          <div className="sb-live-actions">
            <button
              type="button"
              className="sb-live-primary"
              data-testid="live-devices-action-confirm"
              disabled={busy}
              onClick={() => void run(() => perform(action))}
            >
              {action.kind === 'confirm' ? 'Confirm worker' : 'Revoke now'}
            </button>
            <button
              type="button"
              className="sb-live-button"
              data-testid="live-devices-action-close"
              ref={closeRef}
              onClick={close}
            >
              Close confirmation
            </button>
          </div>
        </div>
      ) : null}
      {error !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-devices-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{error}</span>
        </div>
      ) : null}
      <p className="sb-live-hint" role="status" data-testid="live-devices-status">
        {status}
      </p>
      {list !== null ? (
        <>
          <ul className="sb-live-devices" aria-label="Paired devices">
            {list.devices.map((device) => (
              <li key={device.session_id} data-testid={`live-device-${device.session_id}`}>
                <span>
                  <strong>
                    <bdi>{device.name}</bdi>
                  </strong>{' '}
                  <code>{device.session_id}</code>
                  {device.current ? ' · This device' : ''}
                  <br />
                  Paired {time(device.created_at)}
                </span>
                <button
                  type="button"
                  className="sb-live-button"
                  data-testid={`live-device-revoke-${device.session_id}`}
                  aria-label={`Revoke device ${device.name} (${device.session_id})`}
                  disabled={busy}
                  onClick={() =>
                    review({
                      kind: 'device',
                      id: device.session_id,
                      name: device.name,
                      current: device.current,
                    })
                  }
                >
                  Revoke
                </button>
              </li>
            ))}
          </ul>
          {list.workers.length === 0 ? (
            <p className="sb-live-empty">No worker nodes.</p>
          ) : (
            <ul className="sb-live-devices" aria-label="Worker nodes">
              {list.workers.map((worker) => (
                <li key={worker.worker_id} data-testid={`live-worker-${worker.worker_id}`}>
                  <span>
                    <strong>
                      <bdi>{worker.name}</bdi>
                    </strong>{' '}
                    <code>{worker.worker_id}</code>
                    <br />
                    {worker.type} from {worker.source_address} ·{' '}
                    {worker.state === 'pending'
                      ? 'waiting for confirmation'
                      : `confirmed, last status ${worker.last_status ?? 'none'}`}
                  </span>
                  <span className="sb-live-actions">
                    {worker.state === 'pending' && list.can_confirm_workers ? (
                      <button
                        type="button"
                        className="sb-live-button"
                        data-testid={`live-worker-confirm-${worker.worker_id}`}
                        aria-label={`Confirm worker ${worker.name} (${worker.worker_id})`}
                        disabled={busy}
                        onClick={() =>
                          review({
                            kind: 'confirm',
                            id: worker.worker_id,
                            name: worker.name,
                            type: worker.type,
                            address: worker.source_address,
                          })
                        }
                      >
                        Confirm
                      </button>
                    ) : null}
                    <button
                      type="button"
                      className="sb-live-button"
                      data-testid={`live-worker-revoke-${worker.worker_id}`}
                      aria-label={`Revoke worker ${worker.name} (${worker.worker_id})`}
                      disabled={busy}
                      onClick={() =>
                        review({ kind: 'revoke', id: worker.worker_id, name: worker.name })
                      }
                    >
                      Revoke
                    </button>
                  </span>
                </li>
              ))}
            </ul>
          )}
          {list.devices_truncated || list.workers_truncated ? (
            <p className="sb-live-hint">
              Only the newest 100 entries of each kind are shown. Use the command line on the
              service host for the rest.
            </p>
          ) : null}
        </>
      ) : null}
    </section>
  );
}
