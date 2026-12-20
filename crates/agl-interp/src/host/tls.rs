//! The roots the TLS client of `agl run` trusts (design 883, AR-64): the
//! system's store, or the certificates of `SSL_CERT_FILE` and
//! `SSL_CERT_DIR` when either is set. The only code of this crate that
//! reads them.

/// The roots, read now; a certificate that fails to parse is skipped, and
/// a store that loads nothing trusts nothing.
pub(crate) fn roots() -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    roots
}
