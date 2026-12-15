// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Preserve typed transport failures at send, buffered-read and stream boundaries.

use std::error::Error;
use std::io::ErrorKind;
use std::time::Duration;

use nika_kernel::HttpError;

/// Kernel refusals win before retry classification. A request error alone is
/// insufficient: malformed HTTP and decoding failures are not socket outages.
pub(super) fn map_send_error(
    error: &reqwest::Error,
    timeout: Duration,
    endpoint: &str,
) -> HttpError {
    if let Some(guard) = super::find_http_error(error) {
        return guard;
    }
    if error.is_timeout() {
        return HttpError::Timeout {
            duration_ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
        };
    }
    if let Some(tls) = handshake_failure(error.is_connect(), error) {
        return HttpError::Tls {
            reason: format!("{}: {tls}", endpoint_origin(endpoint)),
        };
    }
    let cause = connection_cause(error);
    let reason = format!(
        "{}: {}",
        endpoint_origin(endpoint),
        cause.unwrap_or_else(|| generic_cause(error)),
    );
    if error.is_connect() || cause.is_some() {
        HttpError::Connection { reason }
    } else {
        HttpError::Other { reason }
    }
}

/// A failed TLS handshake: the TLS library's error in the chain of an error raised while
/// connecting (`connecting`, reqwest's `is_connect`). The same library's error raised later, a
/// fatal alert or a bad record in the middle of a body, is not a handshake: the caller keeps the
/// mapping it had (a body cut mid-stream is no `Tls`, so never retried as a connection).
pub(super) fn handshake_failure<'e>(
    connecting: bool,
    error: &'e (dyn Error + 'static),
) -> Option<&'e rustls::Error> {
    connecting.then(|| tls_failure(error)).flatten()
}

/// The TLS library's own error in the source chain, when the handshake failed (the certificate,
/// its name, or the protocol): found by its type, never by its text (#2361). The TLS stream
/// hands it over inside an `io::Error`, and the HTTPS connector wraps that one in another;
/// `io::Error::source()` skips the error it wraps, so each `io::Error` is opened with `get_ref`,
/// layer after layer.
pub(super) fn tls_failure<'e>(error: &'e (dyn Error + 'static)) -> Option<&'e rustls::Error> {
    let mut source = error.source();
    while let Some(err) = source {
        let mut layer = Some(err);
        while let Some(current) = layer {
            if let Some(tls) = current.downcast_ref::<rustls::Error>() {
                return Some(tls);
            }
            layer = current
                .downcast_ref::<std::io::Error>()
                .and_then(std::io::Error::get_ref)
                .map(|inner| inner as &(dyn Error + 'static));
        }
        source = err.source();
    }
    None
}

/// Walk typed sources, never retry by matching provider-controlled error text.
fn connection_cause(error: &(dyn Error + 'static)) -> Option<&'static str> {
    let mut source = error.source();
    let mut http_transport = false;
    while let Some(err) = source {
        if let Some(io) = err.downcast_ref::<std::io::Error>() {
            let cause = match io.kind() {
                ErrorKind::ConnectionRefused => Some("connection refused"),
                ErrorKind::ConnectionReset => Some("connection reset by peer"),
                ErrorKind::ConnectionAborted => Some("connection aborted"),
                ErrorKind::BrokenPipe => Some("connection closed while sending"),
                ErrorKind::UnexpectedEof if http_transport => {
                    Some("connection closed before the response completed")
                }
                ErrorKind::NotConnected => Some("socket is not connected"),
                _ => None,
            };
            if cause.is_some() {
                return cause;
            }
        }
        if let Some(http) = err.downcast_ref::<hyper::Error>() {
            http_transport = true;
            if http.is_incomplete_message() {
                return Some("connection closed before the response completed");
            }
            if http.is_closed() {
                return Some("connection closed");
            }
        }
        source = err.source();
    }
    None
}

fn generic_cause(error: &reqwest::Error) -> &'static str {
    if error.is_connect() {
        "connection establishment failed (check DNS, TLS and service availability)"
    } else if error.is_decode() {
        "response body decoding failed"
    } else if error.is_builder() {
        "invalid HTTP request"
    } else {
        "HTTP exchange failed without a proven connection interruption"
    }
}

/// An endpoint identifies the service, not credentials or private URL contents.
/// Some body errors have no reqwest URL, so callers supply the final vetted URL.
fn endpoint_origin(endpoint: &str) -> String {
    url::Url::parse(endpoint).map_or_else(
        |_| "configured endpoint".to_owned(),
        |url| url.origin().ascii_serialization(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An error that wraps another, as reqwest and the TLS stream nest theirs.
    #[derive(Debug)]
    struct Wrap(Box<dyn Error + Send + Sync>); // box-dyn-ok(test-harness): replicates the nesting of the transport's errors

    impl std::fmt::Display for Wrap {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("wrapped")
        }
    }

    impl Error for Wrap {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(self.0.as_ref())
        }
    }

    /// #2361 · a handshake failure is found by the TLS library's type, bare or inside the
    /// `io::Error` the TLS stream hands over; an `io::Error` of another kind is not one.
    #[test]
    fn a_tls_failure_is_found_by_its_type() {
        let inside_io = Wrap(Box::new(Wrap(Box::new(std::io::Error::new(
            ErrorKind::InvalidData,
            rustls::Error::General("handshake".to_owned()),
        )))));
        assert_eq!(
            tls_failure(&inside_io),
            Some(&rustls::Error::General("handshake".to_owned()))
        );
        // The HTTPS connector's shape: the TLS stream's `io::Error` inside `io::Error::other`.
        let twice = Wrap(Box::new(std::io::Error::other(std::io::Error::new(
            ErrorKind::InvalidData,
            rustls::Error::General("handshake".to_owned()),
        ))));
        assert_eq!(
            tls_failure(&twice),
            Some(&rustls::Error::General("handshake".to_owned()))
        );
        let bare = Wrap(Box::new(rustls::Error::DecryptError));
        assert_eq!(tls_failure(&bare), Some(&rustls::Error::DecryptError));
        let refused = Wrap(Box::new(std::io::Error::from(ErrorKind::ConnectionRefused)));
        assert_eq!(tls_failure(&refused), None);
        let other_io = Wrap(Box::new(std::io::Error::new(
            ErrorKind::InvalidData,
            "not tls",
        )));
        assert_eq!(tls_failure(&other_io), None);
    }

    /// #2361 review · the TLS library's error is a failed handshake only while connecting: the
    /// same error raised by a body read or a stream chunk (a fatal alert, a bad record mid-body)
    /// is not, and keeps the mapping it had.
    #[test]
    fn a_tls_error_after_the_handshake_is_not_a_handshake_failure() {
        let alert = || {
            Wrap(Box::new(std::io::Error::other(std::io::Error::new(
                ErrorKind::InvalidData,
                rustls::Error::DecryptError,
            ))))
        };
        assert_eq!(
            handshake_failure(true, &alert()),
            Some(&rustls::Error::DecryptError)
        );
        assert_eq!(handshake_failure(false, &alert()), None);
    }

    #[test]
    fn endpoint_diagnostic_excludes_userinfo_path_query_and_fragment() {
        assert_eq!(
            endpoint_origin("https://user:secret@localhost:443/private?token=secret#secret"),
            "https://localhost"
        );
        assert_eq!(
            endpoint_origin("http://[::1]:8123/v1/messages"),
            "http://[::1]:8123"
        );
        assert_eq!(endpoint_origin("not a URL"), "configured endpoint");
    }
}
