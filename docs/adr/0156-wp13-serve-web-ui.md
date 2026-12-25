# ADR 0156 — WP13 same-origin web UI hosting by `impkeeper serve`

- Status: accepted 2026-12-25 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51818753015](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51818753015) on `1d2f465` ([result](../packages/evidence/WP13-live-ui-dashboards-slices.md#accepted-slice--same-origin-web-ui-hosting-by-impkeeper-serve))
- Decision scope: an opt-in `impkeeper serve --api-ui-dir <DIR>` flag, the in-memory bundle loader and the unauthenticated static `GET` routes on the WP02 remote boundary, [runner contract](../contracts/runner-contracts.md#web-ui-hosting-version-28) version 28 and the [security contract remote boundary](../contracts/security-contracts.md#remote-boundary-contract); the product API, interface contract, schema and dependencies are unchanged

## Context

The live web UI only talks to a same-origin API ([ADR 0105](0105-wp12-live-product-api-workspace.md)) and `impkeeper serve` did not serve the web bundle, so the live write controls could not be used in a real browser without a hand-built proxy. Round 10 Q180 decided that the daemon serves the web UI.

## Decision

- `--api-ui-dir <DIR>` is opt-in. It needs a TCP product API (loopback, LAN TLS or reverse proxy). Without the API group it is refused as `api_flags`, with `--api-unix-socket` as `api_mode`. Without the flag nothing changes.
- The bundle is read once at startup, before any database is opened, into an immutable map keyed by request path. No request touches the file system.
- Loading fails closed with the single label `api_ui_dir` and never prints a host path: the directory or any entry is a symlink or not a regular file or directory; a name is not `[A-Za-z0-9._-]` or starts with a dot; an extension is not one of `html`, `js`, `css`, `svg`, `woff2`, `woff`, `ttf`, `png`, `ico`; a top-level `api` or `health` entry exists; `index.html` is missing; more than 128 files, 256 entries, 4 directory levels, 8 MiB per file or 32 MiB in total.
- Only `GET` with an exact map key is answered from the bundle (`/` is `index.html`; a query string is ignored for the lookup, so `/?live=1&project=...` works). There is no percent decoding or path normalization. `/health` and `/api/**` are dispatched as before and are never looked up. Every other request, including other methods and URL-token queries, behaves as before.
- Static responses need no session, because the page must load before enrollment. In reverse-proxy mode they require the same trusted peer and allowed `Host` as authenticated routes. They write no audit row, like `/health`.
- Every static response carries `Content-Type`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`, `Cross-Origin-Resource-Policy: same-origin` and `Content-Security-Policy` equal to the bundle's meta policy plus `base-uri 'none'; form-action 'none'; frame-ancestors 'none'`. `Cache-Control` is `public, max-age=31536000, immutable` under `/assets/` (hashed names) and `no-store` otherwise.

## Consequences

- Anyone who can reach the listener can read the bundle and learn that an ImpKeeper UI runs there. The bundle is public project code and holds no secret or project data. The operator must not place private files in the directory; the extension allowlist refuses databases, keys and token files.
- The unauthenticated surface grows from `/health` and enrollment to the bundle files. Every accepted TCP socket, with or without the flag, now has a 30 second timeout per read and per write (set before the TLS wrap), so a silent client is dropped. The timeout is per operation, not per request: it restarts whenever a send makes progress, so a non-reading client is not necessarily dropped after 30 seconds (one TLS sample in review closed after about 150 to 160 seconds), and a very slow client can still hold a thread. There is no connection cap. The cap stays open, and an overall response deadline belongs to that open item.
- A refused anonymous bundle request in reverse-proxy mode is audited with the bundle path as target, not the client's `Host` value.
- Files are opened with `O_NOFOLLOW | O_NONBLOCK`, but directories are walked by path. The bundle directory must therefore be trusted: whoever can write it controls the served script.
- A browser over LAN TLS has not been exercised. The real-browser check ran over plain loopback HTTP; TLS was tested with a Rust client only.
- Direct (loopback and LAN TLS) modes check no `Host` header, as before. The session cookie is `SameSite=Strict`, and writes still need an allowlisted `Origin` and the CSRF token.
- A rebuilt bundle needs a service restart.

## Alternatives rejected

- Reading files per request: path resolution on attacker-controlled input and a changing surface at runtime.
- Embedding the bundle in the binary: couples the Rust build to Node; packaging is a later decision.
- A separate proxy as the documented way: it was the gap, and contradicts Q180.
- A single-page fallback to `index.html` for unknown paths: it would change the behaviour of unknown and API paths.
