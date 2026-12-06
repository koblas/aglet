//! `std.http` against the hosts `testing.host` scripts, `Net.only`, and
//! `Net.connect`'s outcomes on the simulated world (DOC-SPEC 8
//! "Narrowing", 13 "Files and network"; design note 047). No listener
//! exists yet, so `connect` never makes a `Conn`.

use super::{Entry, arg, cap, int, list, text};
use crate::eval::{Eval, Interp, Stop, fail};
use crate::value::{Cap, CapKind, Text, Value, field_index};
use agl_ir::Loc;
use std::sync::Arc;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Net"], "only", |_, _, a, _| {
        let c = cap(a, 0)?;
        let mut keep: Vec<String> = Vec::new();
        for h in list(a, 1)?.iter() {
            let Value::Str(t) = h else {
                return super::wrong();
            };
            let h = t.str().to_ascii_lowercase();
            // A nested `only` keeps what both lists allow (NH-4).
            let allowed = allows(c, &h);
            if allowed && !keep.contains(&h) {
                keep.push(h);
            }
        }
        Ok(Value::Cap(Arc::new(Cap {
            hosts: Some(Arc::from(keep)),
            ..c.clone()
        })))
    }),
    Entry(&["Net"], "connect", |i, _, a, loc| {
        let c = cap(a, 0)?.clone();
        let host = text(a, 1)?.str().to_string();
        let (port, _) = int(a, 2)?;
        if !(0..=65535).contains(&port) {
            return super::unchecked("net.Port", port, loc);
        }
        if i.io_point(c.scope, loc)? {
            return Ok(i.cancelled());
        }
        let key = host.to_ascii_lowercase();
        let e = if !host_name(&host) {
            // NH-3: a host as a URL writes it; an IPv6 literal in brackets.
            let why = format!("not a host name: {host}");
            i.std_value("net.Error", "Failed", vec![Value::string(&why)])?
        } else if !allows(&c, &key) {
            i.std_value("net.Error", "Denied", vec![Value::string(&host)])?
        } else if i.world.hosts.contains_key(&key) {
            // A scripted host speaks HTTP only: nothing accepts a raw
            // connection there (NH-8).
            i.std_value("net.Error", "Refused", Vec::new())?
        } else {
            i.std_value("net.Error", "Unreachable", Vec::new())?
        };
        Ok(i.result(Err(e)))
    }),
    Entry(&["http"], "send", |i, _, a, loc| {
        let c = cap(a, 0)?.clone();
        let req = arg(a, 1)?.clone();
        i.http_send(&c, req, loc)
    }),
    Entry(&["http"], "get", |i, _, a, loc| {
        let c = cap(a, 0)?.clone();
        // NH-6: `Get`, the URL as written, no headers, no body.
        let method = i.std_value("http.Method", "Get", Vec::new())?;
        let fields = vec![
            method,
            arg(a, 1)?.clone(),
            Value::list(Vec::new()),
            Value::Bytes(Text::new(Vec::new())),
        ];
        let req = i.std_value("http.Request", "", fields)?;
        i.http_send(&c, req, loc)
    }),
    Entry(&["http"], "text", |i, _, a, loc| {
        status(a, 0, loc)?;
        // NH-5.
        let header = Value::Tuple(Arc::new(vec![
            Value::string("content-type"),
            Value::string("text/plain; charset=utf-8"),
        ]));
        let body = Value::Bytes(Text::new(text(a, 1)?.bytes().to_vec()));
        let fields = vec![arg(a, 0)?.clone(), Value::list(vec![header]), body];
        i.std_value("http.Response", "", fields)
    }),
    Entry(&["testing"], "host", |i, _, a, loc| {
        let name = text(a, 1)?.str().to_string();
        if !host_name(&name) {
            return fail(
                Stop::Fail(format!("testing.host: `{name}` is not a host name")),
                loc,
            );
        }
        let handler = arg(a, 2)?.clone();
        i.world.hosts.insert(name.to_ascii_lowercase(), handler);
        Ok(Value::Unit)
    }),
];

/// Whether `net` may reach lower-case host `key` (DOC-SPEC 8, NH-4).
fn allows(net: &Cap, key: &str) -> bool {
    net.hosts
        .as_ref()
        .is_none_or(|hs| hs.iter().any(|h| h == key))
}

impl Interp<'_> {
    /// One request through `net`, its checks in NH-2's order: the
    /// blocking check, the URL and the headers, the narrowing, the lookup;
    /// then the handler, in a child scope of `net`'s, the blocking check
    /// again, and the response's headers. The first check is the call's
    /// one switch point (TK-3).
    fn http_send(&mut self, net: &Cap, req: Value, loc: Loc) -> Eval<Value> {
        if self.io_point(net.scope, loc)? {
            return Ok(self.cancelled());
        }
        let url = match self.std_field(&req, "url")? {
            Value::Str(ref t) => t.clone(),
            _ => return super::wrong(),
        };
        let Some(host) = url_host(url.str()) else {
            let e = self.std_value("http.Error", "BadUrl", vec![Value::Str(url)])?;
            return Ok(self.result(Err(e)));
        };
        if !headers_ok(&self.std_field(&req, "headers")?)? {
            return self.protocol("a request header is not valid HTTP/1.1");
        }
        let key = host.to_ascii_lowercase();
        let cause = if !allows(net, &key) {
            Some(self.std_value("net.Error", "Denied", vec![Value::string(host)])?)
        } else if !self.world.hosts.contains_key(&key) {
            Some(self.std_value("net.Error", "Unreachable", Vec::new())?)
        } else {
            None
        };
        if let Some(cause) = cause {
            let e = self.std_value("http.Error", "Connect", vec![cause])?;
            return Ok(self.result(Err(e)));
        }
        let Some(handler) = self.world.hosts.get(&key).cloned() else {
            return super::wrong();
        };
        let head = match self.std_field(&req, "method")? {
            Value::Data(ref d) => crate::value::data_name(self.prog(), d) == "Head",
            _ => return super::wrong(),
        };
        // NH-7: the handler's `Io` is a child of the request's scope, and
        // it runs on this task; a trap in it is this task's trap.
        let child = self.world.child(net.scope, None);
        let mut resp = self.in_scope(child, |i| {
            i.call_value(&handler, vec![Cap::of(CapKind::Io, child), req], loc)
        })?;
        if self.world.blocked(net.scope) {
            return Ok(self.cancelled());
        }
        let (code, _) = match self.std_field(&resp, "status")? {
            Value::Int(n, ty) => (n, ty),
            _ => return super::wrong(),
        };
        if !(100..=599).contains(&code) {
            return super::unchecked("http.Status", code, loc);
        }
        if !headers_ok(&self.std_field(&resp, "headers")?)? {
            return self.protocol("a response header is not valid HTTP/1.1");
        }
        // NH-6: a response to `Head` carries no body (RFC 9110, 9.3.2).
        if head && let Value::Data(d) = &mut resp {
            let body = field_index(self.prog(), d, "body");
            if let Some(f) = body.and_then(|f| Arc::make_mut(d).fields.get_mut(f)) {
                *f = Value::Bytes(Text::new(Vec::new()));
            }
        }
        Ok(self.result(Ok(resp)))
    }

    /// Field `name` of std record `v`.
    fn std_field(&self, v: &Value, name: &str) -> Eval<Value> {
        match v {
            Value::Data(d) => match field_index(self.prog(), d, name).and_then(|f| d.fields.get(f))
            {
                Some(f) => Ok(f.clone()),
                None => super::wrong(),
            },
            _ => super::wrong(),
        }
    }

    fn protocol(&self, reason: &str) -> Eval<Value> {
        let e = self.std_value("http.Error", "Protocol", vec![Value::string(reason)])?;
        Ok(self.result(Err(e)))
    }
}

/// A `Status` argument: one outside `100..=599` is an unchecked
/// refinement, not built (#106).
fn status(a: &[Value], at: usize, loc: Loc) -> Eval<()> {
    let (n, _) = int(a, at)?;
    if (100..=599).contains(&n) {
        Ok(())
    } else {
        super::unchecked("http.Status", n, loc)
    }
}

/// Whether every header can be written in HTTP/1.1 (NH-9): its name is a
/// token (RFC 9110, 5.6.2) and its value holds no CR or LF.
fn headers_ok(hs: &Value) -> Eval<bool> {
    let Value::List(hs) = hs else {
        return super::wrong();
    };
    for h in hs.iter() {
        let Value::Tuple(kv) = h else {
            return super::wrong();
        };
        let (Some(Value::Str(k)), Some(Value::Str(v))) = (kv.first(), kv.get(1)) else {
            return super::wrong();
        };
        let token = !k.str().is_empty()
            && k.bytes()
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(b));
        if !token || v.bytes().iter().any(|b| *b == b'\r' || *b == b'\n') {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---- URLs (decision NH-1) ----

/// The host of an `http` or `https` URL as written, or `None` when the URL
/// is bad: another scheme, user info, an empty or malformed host, a port
/// that is not 1 to 5 digits up to 65535, or a space or control character.
pub(crate) fn url_host(url: &str) -> Option<&str> {
    if url.chars().any(|c| c == ' ' || c.is_control()) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest.get(..end)?;
    if authority.contains('@') {
        return None;
    }
    let split = if authority.starts_with('[') {
        authority.find(']')? + 1
    } else {
        authority.find(':').unwrap_or(authority.len())
    };
    let (host, port) = authority.split_at(split);
    if !host_name(host) {
        return None;
    }
    match port.strip_prefix(':') {
        None if port.is_empty() => Some(host),
        Some(p) if (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) => {
            p.parse::<u32>().is_ok_and(|n| n <= 65535).then_some(host)
        }
        _ => None,
    }
}

/// A host as NH-1 allows it: ASCII letters, digits, `-` and `.`, or a
/// bracketed IPv6 literal of hex digits, `:` and `.`.
pub(crate) fn host_name(h: &str) -> bool {
    if let Some(inner) = h.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        return !inner.is_empty()
            && inner
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.');
    }
    !h.is_empty()
        && h.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_urls_give_their_host() {
        assert_eq!(url_host("http://api.test/items?id=3"), Some("api.test"));
        assert_eq!(url_host("HTTPS://a.test"), Some("a.test"));
        assert_eq!(url_host("http://a.test:0?q=1#f"), Some("a.test"));
        assert_eq!(url_host("http://a.test:65535/p"), Some("a.test"));
        assert_eq!(url_host("http://[::1]:80/"), Some("[::1]"));
        assert_eq!(url_host("http://[::1]"), Some("[::1]"));
    }

    #[test]
    fn bad_urls_give_none() {
        for u in [
            "ftp://api.test/",
            "api.test/",
            "http://",
            "http:///x",
            "http://a.test:/",
            "http://a.test:8x/",
            "http://a.test:65536/",
            "http://a.test:123456/",
            "http://u@a.test/",
            "http://a_b.test/",
            "http://a.test/x y",
            "http://a.test/\n",
            "http://[::1/",
            "http://[]/",
            "http://[::1]x/",
            "http://a.test:80:80/",
            "http://:80/",
            "http://[g]/",
            "http://[::1]:x",
            "http://b\u{fc}cher.test/",
        ] {
            assert_eq!(url_host(u), None, "{u}");
        }
    }

    #[test]
    fn host_names() {
        assert!(host_name("api.test"));
        assert!(host_name("[::1]"));
        assert!(!host_name(""));
        assert!(!host_name("api.test:80"));
        assert!(!host_name("a b"));
    }
}
