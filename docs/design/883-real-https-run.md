# 883: TLS for `https` URLs in `agl run` under the real `Io`

**Implements:** DOC-SPEC 13 (`std.http`, `send` and `get`), ruling #879. **Pitfalls:** none
specific (no front-end change). **Status:** built

## Scope
Under the real `Io`, `agl run` speaks TLS for `https://` URLs in `http.send` and `http.get`, through
`rustls`. `agl build` keeps refusing `https` with `Protocol("https is not supported")` (AR-51 stays for
the compiled mode; a TLS-linking runtime is ruling #882). Not here: `https` in `http.serve` (no TLS
server; `serve` takes a host and port, no scheme), the streaming calls (AR-62, #217), client
certificates, connection reuse, ALPN beyond HTTP/1.1, any change to the simulated `Io`.

DOC-SPEC 16 (Open items) lists TLS as outside 0.1. The user's ruling on #879 builds it for `agl run` anyway;
no spec text changes, and `http.Error` keeps its three cases.

## Design
**Dependencies (agl-interp only).** `rustls` 0.23 (latest stable; 0.24 is a pre-release),
`default-features = false`, features `ring`, `std`, `tls12`; `rustls-native-certs` 0.8. All share
`rustls-pki-types` 1. `cargo tree -e features -i aws-lc-rs` must print nothing, dev-dependencies included. `agl-rt` and the emitter do not change: their
`https` check stays (`real_http.rs` line 173).
- *Crypto provider: `ring`.* It needs only a C compiler on macOS and Linux; `aws-lc-rs` can need
  cmake, depending on target and version. Installed explicitly (`ClientConfig::builder_with_provider`), never as
  the process default.
- *Roots: the system store* (`rustls-native-certs`), loaded once per process on the first `https`
  request (`OnceLock`), synchronously on the interpreter thread (a deadline set around that first
  request waits for the load; recorded in AR-64), certificates that fail to parse skipped. The crate honours `SSL_CERT_FILE`
  (and `SSL_CERT_DIR`): set, it reads only those, which is how the cases trust a test root without a
  test-only switch in `agl`. An empty store means every certificate is untrusted (not a trap).
  `webpki-roots` was rejected: it would freeze a root list into each `agl` release and ignore a
  machine's own roots, and a test root would then need a switch of its own.

**Client path** (`crates/agl-interp/src/natives/http_real.rs`, `real_send`). Order after NH-2's
switch point: headers (NH-9), URL target, narrowing (`Connect(Denied)`), connect (`Connect(cause)`),
then, for `https` only, a TLS client over the connected socket, then the same exchange as `http`. The
`t.https → Protocol(HTTPS)` check is deleted in the interpreter only. The default port stays 443 (NS-6).
- A `Wire` (plain socket, or socket plus `rustls::ClientConnection`) with the two operations
  `real_send` already uses: `write_all` and `read_some`. TLS is driven sans-I/O: plaintext goes into
  `conn.writer()`, `write_tls` into a buffer sent with today's `write_all`; `read_some`'s bytes go to
  `read_tls` then `process_new_packets`, plaintext out of `conn.reader()`. Every wait still parks
  through the caller's scope, so deadlines and cancellation (AR-57) hold during the handshake too.
  The handshake runs inside the first write; no separate step.
- Server name: the URL's host. A DNS name is sent as SNI; an IP literal (IPv6 without brackets) is
  checked against the certificate's IP addresses and sends no SNI. A host NH-1 accepts that is neither
  an IP literal nor a valid DNS name for a certificate (`127.1`, `0`: getaddrinfo resolves them, the
  certificate check cannot take them) connects, then gives `Protocol(NOT_FOR_HOST)` before any TLS
  byte is sent: no certificate can name it (AR-65).
- Release: the client drops the connection after the response, as for `http` (no `close_notify`).

## Errors and recovery
No compile-time change. Every TLS failure reaches the program as an `http.Error`, never a trap:
- `InvalidCertificate(NotValidForName | NotValidForNameContext{..})`, and a host that is no
  `ServerName` → `Protocol("the server's certificate is not valid for the host")` (`NOT_FOR_HOST`).
- Every other `InvalidCertificate(_)` (unknown issuer, expired, not yet valid, bad signature,
  revoked, …), an empty root store included → `Protocol("the server's certificate is not trusted")`.
- Every other rustls error, at any point, and the peer's end before the handshake completes →
  `Protocol("the TLS exchange failed")`.
- A socket read or write failure, in the handshake or after it, is `Connect(Reset)` (AR-42).
- The peer's end after the handshake without `close_notify` is the end of the stream (rustls's
  `UnexpectedEof` read as end); the HTTP framing then judges the message (AR-66).

The three reasons are `const`s in `http_real.rs` (interp only; the shared codec keeps `HTTPS`, still
used by agl-rt; the interp build must not warn about it).

## Docs
`docs/toolchain/run.md` (line 137 says `https` is refused) and `build.md`: `agl run` speaks TLS,
a built program refuses `https` (AR-63).

## Spec gaps (rows AR-63 … AR-68; `docs/decisions.md` is add-only, so amendments are new rows)
- AR-63 Supersedes AR-51 for `agl run` (ruling #879). Order in `agl run`: switch point, URL,
  headers (NH-9), narrowing (`Denied`), connect, TLS. Order in `agl build`, unchanged: switch point, URL,
  headers, `https` → `Protocol("https is not supported")`, narrowing. So
  `get(n.only(hosts: ["a"]), "https://b/")` is `Denied("b")` in `agl run` and `Protocol` in a build.
  Amends AR-54's "before the https check" and AR-55's `https is not supported` to the compiled mode
  only. A **known mode difference**, departing from DOC-SPEC 15 ("Output and trace must match") and
  BK-4 for `https` only; a DOC-SPEC 16 candidate (TLS is outside 0.1 there), until #882 rules.
- AR-64 The TLS client: rustls with `ring`, TLS 1.2 and 1.3, roots from the system store through
  `rustls-native-certs`, loaded once per process and synchronously; `SSL_CERT_FILE` / `SSL_CERT_DIR`
  honoured and, when set, the only source; a store that loads nothing (an unreadable
  `SSL_CERT_FILE`) trusts no certificate, which is `Protocol`, not a trap. SNI for DNS names only;
  an IP literal is checked against the certificate's IP addresses.
- AR-65 TLS failures map to `Protocol` with the three fixed reasons above (no new `http.Error`
  case: `Protocol(reason: String)` already carries peer-protocol failures, AR-55). A host that is
  no `ServerName` is `NOT_FOR_HOST`, after the connect.
- AR-66 An end without `close_notify` after the handshake ends the stream; the HTTP framing judges
  the message, so a body shorter than its `content-length` is still `the response ended early`.
- AR-67 Harness: both `run_suite` and `build_suite` (one helper in `tests/common`) start, once per
  test process, a loopback TLS server bound to `127.0.0.1` only, with rcgen certificates made at
  start, and give a case with a `tls` file these variables (case `env` lines are applied after, so
  they override): `SSL_CERT_FILE` (the test root's PEM) and ports:
  `AGL_TLS_PORT` (root-signed, names `localhost` and IP `127.0.0.1`), `AGL_TLS_12_PORT` (same
  certificate, TLS 1.2 only), `AGL_TLS_OTHER_PORT` (root-signed, names `other.test` only),
  `AGL_TLS_UNTRUSTED_PORT` (self-signed `localhost`), `AGL_TLS_PLAIN_PORT` (reads the hello, answers
  `HTTP/1.1 400 Bad Request` in clear text), `AGL_TLS_SILENT_PORT` (reads the hello, writes nothing),
  `AGL_TLS_MUTE_PORT` (reads the hello, never answers or closes until the client does). Plain and
  silent ports close gracefully (849). TLS ports answer status 200 with `content-length` and body
  `<method> <target> <body length>`; target `/chunked` answers chunked, `/to-end` with no length,
  `/short` with `content-length: 10` and 3 bytes, both ending without `close_notify`; `/stall-body`
  (fix pass: replaces `/stall`) sends a head promising 10 bytes, 3 of them, and stalls; `/stall`
  never answers; `/reset` reads the request and resets the connection (`SO_LINGER` 0). `localhost`
  may resolve to `::1` first; that address is refused and the client moves to `127.0.0.1` (AR-41's
  address loop). A listener a stranger holds on `[::1]:P` would win; accepted for a test harness.
- AR-68 Harness: a case whose compiled mode differs on purpose holds `compiled-stdout` and/or
  `compiled-stderr`; `build_suite` compares against each one present instead of the `agl run` file.
  It fails a case with a `compiled-*` file and no `tls` file, and a `compiled-*` file equal to its
  run-mode file, so the override cannot hide another mismatch. No `compiled-status`: a case's status
  is the same in both modes, so C-4's name rule holds in each; an accepting case never applies `?`
  to an `https` result, and a rejecting one returns `Err` on every path. Dev-dependencies of
  `crates/agl`: `rustls` (same features), `rcgen` (`ring`, `pem`, no defaults). No case uses the
  internet.

## Conformance plan (agl-run; each with a `tls` file and `compiled-stdout`; compiled output is `protocol https is not supported` per `https` call)
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `0340-real-https-round-trip` | accepts | `get` `https://localhost:P/a`; `send` `Post` with a body; `HTTPS://…/x?q=1`; `/chunked`; `/to-end` without `close_notify`; `only(hosts: ["localhost"])` passes; `https://127.0.0.1:P/ip` (IP literal named by the certificate); the TLS 1.2 port (AR-63, AR-64, AR-66) |
| `1290-real-https-untrusted-certificate` | rejects | the self-signed port → `… is not trusted`; returned (AR-65) |
| `1291-real-https-certificate-wrong-host` | rejects | the `other.test` port reached as `localhost` and as `127.0.0.1`, and the trusted port as `127.1` → `… not valid for the host`; returned (AR-64, AR-65) |
| `1292-real-https-not-tls` | rejects | the plain port and the silent port → `the TLS exchange failed`; returned (AR-65) |
| `1293-real-https-deadline` | rejects | `within(50 ms)` over `get` of the mute port (in the handshake), and `within(1 s)` of `/stall-body` (after body bytes arrived) → each `TimedOut`; returns `Err(Cancelled)` on every path (AR-57) |
| `1294-real-https-narrowed` | rejects | `only(hosts: ["a"])` with `https://localhost:P/` → `Denied("localhost")` before any connect (AR-63 order) |
| `1295-real-https-broken-response` | rejects | `/short` → `the response ended early`; `/reset` → `Connect(Reset)`; returned (AR-66, AR-42) |
| `1296-real-https-no-roots` | rejects | case `env` sets `SSL_CERT_FILE` to a missing file: the trusted port → `… is not trusted`, no trap (AR-64) |
| `1281-http-https-real-io-refused` | rejects | reworked onto the harness ports; `agl run` gets answers, `Denied("b")`, `bad url`, the NH-9 reason, and ends on the `other.test` port's `Protocol`; `compiled-stdout` holds the pre-slice output (AR-51 in builds, AR-63) |

Unit tests in `http_real.rs`: the error mapping (each `CertificateError` class, a non-certificate
error, a non-`ServerName` host).

## Departures in the build
- `socket2` is a dev-dependency of `crates/agl` (`SO_LINGER` 0 for `/reset` and the reset port).
- rustls 0.23.48+ deprecates its `ring` default provider (no post-quantum key exchange); used under
  `#[allow(deprecated)]` with a reason (AR-64).
- `build_suite` also fails a `compiled-status` file (AR-68).
- Root loading lives in `crates/agl-interp/src/host/tls.rs`; `http_real.rs` keeps the `OnceLock`.
- Fix pass harness additions (AR-67): `/big` (100 KiB in two halves) on `AGL_TLS_TICKET_PORT`, which
  sends TLS 1.3 tickets (a port of its own: the shared client config resumes by server name);
  `AGL_TLS_RESET_PORT` resets after the hello; a `tls` file reading `cert-dir` gets `SSL_CERT_DIR`
  (case `0341-real-https-cert-dir`); 0340 posts 2 MiB so `flush` loops over several `write_tls`.

## Seen, not filed
- `1281-http-https-real-io-refused` keeps its name (C-6), which now describes only the compiled mode.
- No case pins the default port 443 (NS-6): a test cannot bind it.

## Review
- spec-reviewer (design): fix-then-ship — 8 MAJOR fixed in the note (compiled-* gate AR-68, non-DNS hosts AR-65, both modes' order AR-63, env in both suites AR-67, handshake deadline, `/short`, `/reset`, no-roots and IP accepting cases); 3 MINOR fixed (C-4 per case, address family, synchronous load)
- spec-reviewer (review, bb29ea79): ship — 3 MINOR fixed: AR-63 order text (daeeadf8), handshake reset and `SSL_CERT_DIR` cases (f9a63625)
- rust-reviewer (review, bb29ea79): fix-then-ship — 1 MAJOR (multi-record traffic) and 2 MINOR (post-handshake park, host module) fixed in f9a63625; 1 MINOR deferred (#885)
