//! #3518: the options of a `Tcp` instance, and the checks that look across them.
//!
//! `capability Cache = Tcp @host(CACHE_HOST) @port(6379) @tls(on) @timeout(2.seconds)` fixes where
//! a context's connections go. Nothing a request carries can change that, which is what removes
//! the server-side request forgery class a computed destination would bring.
//!
//! Three things are refused at the declaration, before anything runs:
//!
//! - port 25 (`bynk.tcp.port_25`): Cloudflare prohibits it, and says to use Email Workers;
//! - a literal address the platform refuses (`bynk.tcp.disallowed_address`): loopback, a private
//!   range, link-local, or one of Cloudflare's own ranges. A host that is a constant, so one that
//!   `env(NAME)` gives a different value per environment, is not checked: a local service on
//!   loopback is exactly what a development environment sets, and production refuses it at run
//!   time anyway;
//! - plaintext without a stated reason, or a reason without plaintext
//!   (`bynk.tcp.cleartext_reason`); a plaintext instance that has its reason still warns
//!   (`bynk.tcp.cleartext`).
//!
//! The reader of each option is here so `project_model` stays a dispatcher.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use bynk_std::{
    TCP_CLEARTEXT_OPTION, TCP_DEFAULT_TIMEOUT_SECS, TCP_MAX_TIMEOUT_SECS, TCP_TLS_MODES,
    TCP_TLS_OPTION,
};
use bynk_syntax::ast::ExprKind;
use bynk_syntax::error::{Applicability, CompileError};
use bynk_syntax::span::Span;

use crate::symbols::OptionValue;

/// Which of the two connection types a `bynk.cloudflare` declaration is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnKind {
    /// `TlsConn`: TLS from the first byte, or after `startTls()`.
    Tls,
    /// `TcpConn`: plaintext.
    Tcp,
}

impl ConnKind {
    /// The type's name in `bynk.cloudflare`.
    pub fn name(self) -> &'static str {
        match self {
            ConnKind::Tls => "TlsConn",
            ConnKind::Tcp => "TcpConn",
        }
    }
}

/// Which connection type `decl` is, when it is the `bynk.cloudflare` adapter's own declaration.
pub fn conn_kind_of(decl: &bynk_syntax::ast::TypeDecl) -> Option<ConnKind> {
    let unit = crate::firstparty::unit(bynk_std::CLOUDFLARE_UNIT)?;
    if decl.span.file != crate::project_model::firstparty_file_id(unit) {
        return None;
    }
    match decl.name.name.as_str() {
        "TlsConn" => Some(ConnKind::Tls),
        "TcpConn" => Some(ConnKind::Tcp),
        _ => None,
    }
}

/// The `@tls` mode a `Tcp` instance runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsMode {
    /// TLS from the first byte: the default.
    On,
    /// Plaintext until the program calls `startTls()`.
    StartTls,
    /// Plaintext throughout.
    Off,
}

impl TlsMode {
    pub fn from_word(word: &str) -> Option<TlsMode> {
        match word {
            "on" => Some(TlsMode::On),
            "starttls" => Some(TlsMode::StartTls),
            "off" => Some(TlsMode::Off),
            _ => None,
        }
    }
}

/// The mode of an instance with `options`: `@tls` when it names one, else the default, `on`.
pub fn tls_mode(options: &[(String, OptionValue)]) -> TlsMode {
    options
        .iter()
        .find_map(|(o, v)| match v {
            OptionValue::Str(word) if o == TCP_TLS_OPTION => TlsMode::from_word(word),
            _ => None,
        })
        .unwrap_or(TlsMode::On)
}

/// The `@tls` mode of `instance`, when it is a `Tcp` instance: what the unit's table recorded
/// from the declaration, wherever in the unit it was written.
pub fn instance_mode(instance: Option<&crate::symbols::DerivedInstance>) -> Option<TlsMode> {
    let inst = instance?;
    crate::symbols::is_tcp_base(&inst.base_unit, &inst.base_cap).then(|| tls_mode(&inst.options))
}

/// A `Tcp` instance's `@tls`, `@port` or `@timeout`, checked; `None` for any other option.
pub fn value(
    kind: bynk_std::OptionKind,
    option: &str,
    expr: &ExprKind,
    span: Span,
) -> Option<Result<OptionValue, CompileError>> {
    match (kind, expr) {
        (bynk_std::OptionKind::Word, _) => Some(tls_option(expr, span)),
        (bynk_std::OptionKind::PositiveInt, ExprKind::IntLit { value, .. })
            if option == bynk_std::TCP_PORT_OPTION =>
        {
            Some(port_option(*value, span))
        }
        (bynk_std::OptionKind::Duration, _) => Some(timeout_option(expr, span)),
        _ => None,
    }
}

/// The value of `@tls(word)`: one of [`TCP_TLS_MODES`], written bare.
pub fn tls_option(kind: &ExprKind, span: Span) -> Result<OptionValue, CompileError> {
    if let ExprKind::Ident(id) = kind
        && TCP_TLS_MODES.contains(&id.name.as_str())
    {
        return Ok(OptionValue::Str(id.name.clone()));
    }
    Err(invalid(
        span,
        "`@tls` takes `on`, `starttls` or `off`".to_string(),
    )
    .with_note("`on` is TLS from the first byte and is the default; `starttls` upgrades a plaintext connection in place; `off` is plaintext and needs `@cleartext(\"reason\")`"))
}

/// `@port(n)`: a TCP port, not 25.
pub fn port_option(value: i64, span: Span) -> Result<OptionValue, CompileError> {
    if !(1..=65535).contains(&value) {
        return Err(invalid(
            span,
            "`@port` is a TCP port, 1 to 65535".to_string(),
        ));
    }
    if value == 25 {
        return Err(CompileError::new(
            "bynk.tcp.port_25",
            span,
            "Cloudflare Workers cannot connect to port 25",
        )
        .with_note(
            "to receive mail use `from email`; to send it use the mail capabilities. SMTP submission is on 587 or 465",
        ));
    }
    Ok(OptionValue::Int(value))
}

/// `@timeout(n.seconds)`: a whole number of seconds, at most [`TCP_MAX_TIMEOUT_SECS`]. It bounds the
/// connect and every read, so it can never be unbounded.
pub fn timeout_option(kind: &ExprKind, span: Span) -> Result<OptionValue, CompileError> {
    match kind {
        ExprKind::DurationLit { millis, .. } if *millis > 0 && millis % 1000 == 0 => {
            let secs = *millis / 1000;
            if secs > TCP_MAX_TIMEOUT_SECS {
                return Err(invalid(
                    span,
                    format!("`@timeout` is at most {TCP_MAX_TIMEOUT_SECS} seconds"),
                )
                .with_note(format!(
                    "every connect and read is bounded by it, and a connection that waits longer than this is better retried; it is {TCP_DEFAULT_TIMEOUT_SECS} seconds when you write none"
                ))
                .with_suggestion(
                    format!("use `{TCP_MAX_TIMEOUT_SECS}.seconds`"),
                    vec![(span, format!("{TCP_MAX_TIMEOUT_SECS}.seconds"))],
                    Applicability::MaybeIncorrect,
                ));
            }
            Ok(OptionValue::Seconds(secs))
        }
        _ => Err(invalid(
            span,
            "`@timeout` takes a positive whole number of seconds".to_string(),
        )
        .with_note(
            "write `@timeout(2.seconds)`, for example: it bounds the connect and each read",
        )),
    }
}

/// `@host(text)`: a host name or address, with no port, scheme or path. When the text is written
/// out (`from_const` is false) and is a literal address the platform refuses, the declaration is
/// refused.
pub fn host_option(text: &str, written: bool, span: Span) -> Result<(), CompileError> {
    if text.is_empty()
        || text
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '@' | '?' | '#'))
        || (text.contains(':') && text.parse::<Ipv6Addr>().is_err())
    {
        return Err(invalid(
            span,
            format!("`{}` is not a host name or address", text.escape_debug()),
        )
        .with_note("write the host alone, as `\"cache.example\"`; the port is `@port`"));
    }
    if written && let Some(why) = refused_address(text) {
        return Err(CompileError::new(
            "bynk.tcp.disallowed_address",
            span,
            format!("Cloudflare Workers cannot connect to `{text}`: it is {why}"),
        )
        .with_note(
            "the platform refuses loopback, private-network, link-local and Cloudflare addresses; use a public host, or a private network binding in a later release",
        ));
    }
    Ok(())
}

/// The cross-option rules of one `Tcp` instance. Plaintext is a stated choice with a reason
/// (`bynk.tcp.cleartext_reason`, an error, when it has none or the reason has no plaintext), and a
/// plaintext instance with its reason still warns (`bynk.tcp.cleartext`), because whatever is sent
/// on it travels in the clear.
pub fn check_instance(
    options: &[(String, OptionValue)],
    instance: Span,
    cleartext_span: Option<Span>,
) -> Vec<CompileError> {
    let mode = tls_mode(options);
    let reason = options.iter().find_map(|(o, v)| match v {
        OptionValue::Str(r) if o == TCP_CLEARTEXT_OPTION => Some(r.as_str()),
        _ => None,
    });
    let reason_error = |span: Span, message: &str| {
        CompileError::new("bynk.tcp.cleartext_reason", span, message.to_string())
    };
    let mut out = Vec::new();
    match (mode, reason) {
        (TlsMode::Off, None) => out.push(
            reason_error(instance, "a plaintext `Tcp` instance needs a reason").with_note(
                "anything sent on it, a password or a token included, travels in the clear. Write `@cleartext(\"private network\")` beside `@tls(off)`, or use `@tls(on)`, or `@tls(starttls)` and upgrade before sending a credential",
            ),
        ),
        (TlsMode::Off, Some(r)) if r.trim().is_empty() => out.push(reason_error(
            cleartext_span.unwrap_or(instance),
            "`@cleartext` needs a reason",
        )),
        (TlsMode::Off, Some(r)) => out.push(
            CompileError::new(
                "bynk.tcp.cleartext",
                instance,
                format!(
                    "this `Tcp` instance is plaintext ({}): what it sends travels in the clear",
                    r.trim()
                ),
            )
            .with_note("never send a password, a token or a `Secret` on it; `sendSecret` is not offered on a plaintext connection"),
        ),
        (TlsMode::On | TlsMode::StartTls, Some(_)) => out.push(
            reason_error(
                cleartext_span.unwrap_or(instance),
                "`@cleartext` belongs to a plaintext instance, and this one is not `@tls(off)`",
            )
            .with_note("drop `@cleartext`, or write `@tls(off)` if the connection really is plaintext"),
        ),
        _ => {}
    }
    out
}

/// The operations of the `Tcp` instance `base` with `options`, with the closure `withConnection`
/// runs typed for its `@tls` mode: a `TlsConn` under `@tls(on)` and a `TcpConn` under `@tls(off)`
/// and `@tls(starttls)`. The instance decides which, so the op's one declared signature is
/// re-typed for it. Any other capability is left alone.
pub fn retype(
    base: &str,
    ops: &mut [bynk_syntax::ast::CapabilityOp],
    options: &[(String, OptionValue)],
) {
    if base == "Tcp" {
        connection_type_operations(ops, tls_mode(options));
    }
}

/// Re-types the closure `withConnection` takes for an instance in `mode`: the connection it is
/// handed is a `TlsConn` under `@tls(on)` and a `TcpConn` otherwise.
pub fn connection_type_operations(ops: &mut [bynk_syntax::ast::CapabilityOp], mode: TlsMode) {
    use bynk_syntax::ast::TypeRef;
    if mode == TlsMode::On {
        return;
    }
    for op in ops.iter_mut().filter(|o| o.name.name == "withConnection") {
        for p in &mut op.params {
            if let TypeRef::Fn(params, _, _) = &mut p.type_ref
                && let Some(TypeRef::Named(id)) = params.first_mut()
                && id.name == "TlsConn"
            {
                id.name = "TcpConn".to_string();
            }
        }
    }
}

fn invalid(span: Span, message: String) -> CompileError {
    CompileError::new("bynk.capability.invalid_option", span, message)
}

/// Why the platform refuses to connect to literal address `host`, or `None` when it is not an
/// address or not one it refuses.
pub fn refused_address(host: &str) -> Option<&'static str> {
    match host.trim_matches(['[', ']']).parse::<IpAddr>().ok()? {
        IpAddr::V4(ip) => refused_v4(ip),
        IpAddr::V6(ip) => refused_v6(ip),
    }
}

fn refused_v4(ip: Ipv4Addr) -> Option<&'static str> {
    let [a, b, ..] = ip.octets();
    if ip.is_loopback() {
        Some("a loopback address")
    } else if ip.is_unspecified() {
        Some("the unspecified address")
    } else if ip.is_private() {
        Some("in a private network range")
    } else if ip.is_link_local() {
        Some("a link-local address")
    } else if a == 100 && (64..128).contains(&b) {
        Some("in the carrier-grade NAT range")
    } else if in_cloudflare_v4(ip) {
        Some("one of Cloudflare's own addresses")
    } else {
        None
    }
}

fn refused_v6(ip: Ipv6Addr) -> Option<&'static str> {
    let first = ip.segments()[0];
    if ip.is_loopback() {
        Some("a loopback address")
    } else if ip.is_unspecified() {
        Some("the unspecified address")
    } else if first & 0xfe00 == 0xfc00 {
        Some("in a private network range")
    } else if first & 0xffc0 == 0xfe80 {
        Some("a link-local address")
    } else if let Some(v4) = ip.to_ipv4_mapped() {
        refused_v4(v4)
    } else if in_cloudflare_v6(ip) {
        Some("one of Cloudflare's own addresses")
    } else {
        None
    }
}

/// Cloudflare's published IPv4 ranges (<https://www.cloudflare.com/ips/>).
const CLOUDFLARE_V4: &[(&str, u8)] = &[
    ("173.245.48.0", 20),
    ("103.21.244.0", 22),
    ("103.22.200.0", 22),
    ("103.31.4.0", 22),
    ("141.101.64.0", 18),
    ("108.162.192.0", 18),
    ("190.93.240.0", 20),
    ("188.114.96.0", 20),
    ("197.234.240.0", 22),
    ("198.41.128.0", 17),
    ("162.158.0.0", 15),
    ("104.16.0.0", 13),
    ("104.24.0.0", 14),
    ("172.64.0.0", 13),
    ("131.0.72.0", 22),
];

/// Cloudflare's published IPv6 ranges.
const CLOUDFLARE_V6: &[(&str, u8)] = &[
    ("2400:cb00::", 32),
    ("2606:4700::", 32),
    ("2803:f800::", 32),
    ("2405:b500::", 32),
    ("2405:8100::", 32),
    ("2a06:98c0::", 29),
    ("2c0f:f248::", 32),
];

fn in_cloudflare_v4(ip: Ipv4Addr) -> bool {
    CLOUDFLARE_V4.iter().any(|(net, bits)| {
        let net: Ipv4Addr = net.parse().expect("a published range parses");
        let mask = u32::MAX << (32 - u32::from(*bits));
        u32::from(ip) & mask == u32::from(net) & mask
    })
}

fn in_cloudflare_v6(ip: Ipv6Addr) -> bool {
    CLOUDFLARE_V6.iter().any(|(net, bits)| {
        let net: Ipv6Addr = net.parse().expect("a published range parses");
        let mask = u128::MAX << (128 - u32::from(*bits));
        u128::from(ip) & mask == u128::from(net) & mask
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_platforms_refused_addresses_are_found() {
        for host in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "104.16.0.1",
            "[::1]",
            "::1",
            "fd00::1",
            "fe80::1",
            "2606:4700::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(refused_address(host).is_some(), "{host}");
        }
    }

    #[test]
    fn public_addresses_and_names_are_not_refused() {
        for host in [
            "8.8.8.8",
            "93.184.216.34",
            "cache.example",
            "localhost",
            "2001:4860:4860::8888",
        ] {
            assert!(refused_address(host).is_none(), "{host}");
        }
    }

    #[test]
    fn a_written_host_is_checked_and_a_constants_is_not() {
        let span = Span::new(0, 1);
        assert!(host_option("10.0.0.1", true, span).is_err());
        assert!(host_option("10.0.0.1", false, span).is_ok());
        assert!(host_option("cache.example", true, span).is_ok());
        assert!(host_option("cache.example:6379", true, span).is_err());
        assert!(host_option("https://cache.example", true, span).is_err());
    }

    #[test]
    fn port_25_has_its_own_code() {
        let span = Span::new(0, 1);
        assert_eq!(
            port_option(25, span).unwrap_err().category,
            "bynk.tcp.port_25"
        );
        assert!(port_option(587, span).is_ok());
        assert!(port_option(0, span).is_err());
        assert!(port_option(65536, span).is_err());
    }

    #[test]
    fn a_timeout_over_the_maximum_offers_the_maximum() {
        let span = Span::new(0, 1);
        let long = ExprKind::DurationLit {
            millis: 121_000,
            value: 121,
            unit: bynk_syntax::ast::DurationUnit::Seconds,
        };
        let err = timeout_option(&long, span).unwrap_err();
        assert_eq!(err.category, "bynk.capability.invalid_option");
        assert_eq!(err.suggestions.len(), 1);
    }
}
