//! The loopback TLS server of the `tls` cases in `conformance/agl-run/`
//! (design 883, AR-67): started once per test process, bound to
//! `127.0.0.1` only, with certificates made at start. A case with a `tls`
//! file gets [`env`]'s ports, one a server kind, and the test root: as
//! `SSL_CERT_FILE`, a PEM file, or, when the `tls` file reads `cert-dir`,
//! as `SSL_CERT_DIR`, a directory holding it.
//!
//! The TLS ports answer status 200 with body `<method> <target> <body
//! length>`, framed by `content-length`, but for these targets:
//! `/chunked` (chunked), `/to-end` (no length), `/short` (`content-length:
//! 10`, 3 bytes; the last two end without `close_notify`), `/big`
//! ([`BIG`] bytes of `a`, written in two halves 20 ms apart, so the
//! client's reads wait between records), `/stall-body` (`content-length:
//! 10`, 3 bytes, then no more), `/reset` (the connection reset after the
//! request). `AGL_TLS_TICKET_PORT` alone sends TLS 1.3 session tickets
//! after the handshake; the others send none, so the client resumes no
//! session there.

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// The length of `/big`'s body: several records, more than one read.
const BIG: usize = 100 * 1024;

/// What a `tls` case gets.
pub struct Env {
    /// The test root's PEM file.
    pub cert_file: PathBuf,
    /// A directory holding only the test root's PEM file.
    pub cert_dir: PathBuf,
    /// `AGL_TLS_*` names and their ports.
    pub ports: Vec<(String, String)>,
}

/// What a `tls` case gets, the server started on the first call.
pub fn env() -> &'static Env {
    static ENV: OnceLock<Env> = OnceLock::new();
    ENV.get_or_init(start)
}

/// How a port answers.
#[derive(Clone)]
enum Kind {
    /// TLS with this configuration.
    Tls(Arc<ServerConfig>),
    /// Reads the hello, answers `400` in clear text, closes gracefully.
    Plain,
    /// Reads the hello, closes gracefully without a byte.
    Silent,
    /// Reads the hello, then waits for the client's end.
    Mute,
    /// Reads the hello, then resets the connection.
    Reset,
}

/// A certificate for `names`, signed by `issuer` or else by itself, and
/// its key.
fn leaf(
    names: &[&str],
    issuer: Option<&Issuer<'_, KeyPair>>,
) -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
    let key = KeyPair::generate().unwrap();
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    let params = CertificateParams::new(names).unwrap();
    let cert = match issuer {
        Some(i) => params.signed_by(&key, i),
        None => params.self_signed(&key),
    }
    .unwrap();
    let der = PrivatePkcs8KeyDer::from(key.serialize_der());
    (cert.der().clone(), der.into())
}

/// A TLS port serving `cert`, TLS 1.2 only or 1.2 and 1.3, sending
/// `tickets` TLS 1.3 session tickets after each handshake.
fn config(
    provider: &Arc<CryptoProvider>,
    cert: &(CertificateDer<'static>, PrivateKeyDer<'static>),
    tls12_only: bool,
    tickets: usize,
) -> Kind {
    let versions: &[&rustls::SupportedProtocolVersion] = if tls12_only {
        &[&rustls::version::TLS12]
    } else {
        &[&rustls::version::TLS13, &rustls::version::TLS12]
    };
    let mut c = ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(versions)
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.0.clone()], cert.1.clone_key())
        .unwrap();
    c.send_tls13_tickets = tickets;
    Kind::Tls(Arc::new(c))
}

fn start() -> Env {
    // reason: the client's provider (AR-64); rustls deprecates `ring` for
    // lacking post-quantum key exchange only.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let root_key = KeyPair::generate().unwrap();
    let mut root = CertificateParams::new(Vec::<String>::new()).unwrap();
    root.distinguished_name
        .push(DnType::CommonName, "agl conformance test root");
    root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    root.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let root_pem = root.self_signed(&root_key).unwrap().pem();
    let issuer = Issuer::new(root, root_key);
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let cert_file = tmp.join(format!("tls-root-{}.pem", std::process::id()));
    std::fs::write(&cert_file, &root_pem).unwrap();
    // rustls-native-certs reads every file of the directory, whatever its
    // name; `.0` is the slot `openssl rehash` would give it.
    let cert_dir = tmp.join(format!("tls-roots-{}", std::process::id()));
    std::fs::create_dir_all(&cert_dir).unwrap();
    std::fs::write(cert_dir.join("agl-test-root.0"), &root_pem).unwrap();
    let trusted = leaf(&["localhost", "127.0.0.1"], Some(&issuer));
    let other = leaf(&["other.test"], Some(&issuer));
    let untrusted = leaf(&["localhost"], None);
    let ports = [
        ("AGL_TLS_PORT", config(&provider, &trusted, false, 0)),
        ("AGL_TLS_TICKET_PORT", config(&provider, &trusted, false, 2)),
        ("AGL_TLS_12_PORT", config(&provider, &trusted, true, 0)),
        ("AGL_TLS_OTHER_PORT", config(&provider, &other, false, 0)),
        (
            "AGL_TLS_UNTRUSTED_PORT",
            config(&provider, &untrusted, false, 0),
        ),
        ("AGL_TLS_PLAIN_PORT", Kind::Plain),
        ("AGL_TLS_SILENT_PORT", Kind::Silent),
        ("AGL_TLS_MUTE_PORT", Kind::Mute),
        ("AGL_TLS_RESET_PORT", Kind::Reset),
    ];
    let mut env = Vec::new();
    for (name, kind) in ports {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        env.push((name.to_string(), l.local_addr().unwrap().port().to_string()));
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let kind = kind.clone();
                std::thread::spawn(move || serve(s, kind));
            }
        });
    }
    Env {
        cert_file,
        cert_dir,
        ports: env,
    }
}

/// Answers one connection as `kind` does.
fn serve(s: TcpStream, kind: Kind) {
    // A client that never ends cannot hold a thread past the suite.
    let _ = s.set_read_timeout(Some(Duration::from_secs(60)));
    let mut hello = [0; 4096];
    let config = match kind {
        Kind::Tls(c) => c,
        Kind::Plain => {
            let _ = (&s).read(&mut hello);
            let _ = (&s).write_all(b"HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\n\r\n");
            return close_gracefully(&s);
        }
        Kind::Silent => {
            let _ = (&s).read(&mut hello);
            return close_gracefully(&s);
        }
        Kind::Mute => return drain(&s),
        Kind::Reset => {
            let _ = (&s).read(&mut hello);
            let _ = socket2::SockRef::from(&s).set_linger(Some(Duration::ZERO));
            return;
        }
    };
    let Ok(conn) = ServerConnection::new(config) else {
        return;
    };
    let mut t = StreamOwned::new(conn, s);
    let Some((method, target, len)) = read_request(&mut t) else {
        return;
    };
    let body = format!("{method} {target} {len}");
    let (head, notify) = match target.as_str() {
        "/stall-body" => {
            let head = "HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\nabc";
            if t.write_all(head.as_bytes()).is_ok() && t.flush().is_ok() {
                drain(&t.sock);
            }
            return;
        }
        "/reset" => {
            let _ = socket2::SockRef::from(&t.sock).set_linger(Some(Duration::ZERO));
            return;
        }
        "/big" => {
            let half = "a".repeat(BIG / 2);
            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {BIG}\r\n\r\n{half}");
            if t.write_all(head.as_bytes()).is_err() || t.flush().is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
            (half, true)
        }
        "/chunked" => (
            format!(
                "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
                body.len()
            ),
            true,
        ),
        "/to-end" => (format!("HTTP/1.1 200 OK\r\n\r\n{body}"), false),
        "/short" => (
            "HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\nabc".into(),
            false,
        ),
        _ => (
            format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            ),
            true,
        ),
    };
    if t.write_all(head.as_bytes()).is_err() {
        return;
    }
    if notify {
        t.conn.send_close_notify();
    }
    if t.flush().is_ok() {
        close_gracefully(&t.sock);
    }
}

/// The method, target and body length of the request on `t`, read whole.
fn read_request(
    t: &mut StreamOwned<ServerConnection, TcpStream>,
) -> Option<(String, String, usize)> {
    let mut buf = Vec::new();
    let mut chunk = [0; 4096];
    let end = loop {
        if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        let n = t.read(&mut chunk).ok().filter(|n| *n > 0)?;
        buf.extend_from_slice(chunk.get(..n)?);
    };
    let head = String::from_utf8_lossy(buf.get(..end)?).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?.to_string(), first.next()?.to_string());
    let len: usize = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .map_or(0, |(_, v)| v.trim().parse().unwrap_or(0));
    while buf.len() < end + len {
        let n = t.read(&mut chunk).ok().filter(|n| *n > 0)?;
        buf.extend_from_slice(chunk.get(..n)?);
    }
    Some((method, target, len))
}

/// Ends the write side, then reads to the peer's end, so the close sends
/// no reset that could overtake what was written (849).
fn close_gracefully(s: &TcpStream) {
    let _ = s.shutdown(Shutdown::Write);
    drain(s);
}

/// Reads and drops what the peer sends, to its end.
fn drain(mut s: &TcpStream) {
    let mut buf = [0; 4096];
    while matches!(s.read(&mut buf), Ok(n) if n > 0) {}
}
