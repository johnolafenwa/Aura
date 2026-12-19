use super::*;
use std::net::IpAddr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Proxy {
    pub(super) tls: bool,
    pub(super) host: String,
    pub(super) port: u16,
}

impl Proxy {
    fn parse(raw: &str) -> io::Result<Self> {
        let invalid = || {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "HTTP proxy must be an http:// or https:// URL with a host and optional port",
            )
        };
        let url = Url::parse(raw).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid());
        }
        let host = url.host().ok_or_else(invalid)?;
        Ok(Self {
            tls: url.scheme() == "https",
            host: host
                .to_string()
                .trim_matches(['[', ']'])
                .to_ascii_lowercase(),
            port: url.port_or_known_default().ok_or_else(invalid)?,
        })
    }

    pub(super) fn select(
        explicit: &str,
        trust_env: bool,
        target: &PoolKey,
        env: impl Fn(&str) -> Option<String>,
    ) -> io::Result<Option<Self>> {
        if !explicit.is_empty() {
            return Self::parse(explicit).map(Some);
        }
        if !trust_env {
            return Ok(None);
        }
        let variable = |upper, lower| env(lower).or_else(|| env(upper));
        if variable("NO_PROXY", "no_proxy")
            .is_some_and(|rules| rules.split(',').any(|rule| bypasses(rule.trim(), target)))
        {
            return Ok(None);
        }
        let proxy = if target.tls {
            variable("HTTPS_PROXY", "https_proxy")
        } else if env("REQUEST_METHOD").is_some() {
            // CGI maps an untrusted Proxy request header to HTTP_PROXY.
            // Windows treats names as case-insensitive, so neither spelling
            // is accepted for cleartext CGI requests there.
            if cfg!(windows) {
                None
            } else {
                env("http_proxy")
            }
        } else {
            variable("HTTP_PROXY", "http_proxy")
        };
        proxy
            .filter(|url| !url.trim().is_empty())
            .map(|url| Self::parse(url.trim()))
            .transpose()
    }
}

fn bypasses(rule: &str, target: &PoolKey) -> bool {
    if rule == "*" {
        return true;
    }
    let (host, port) = if let Ok(address) = rule.parse::<std::net::SocketAddr>() {
        (address.ip().to_string(), Some(address.port()))
    } else if let Some((host, port)) = rule.rsplit_once(':') {
        if !host.contains(':') {
            let Ok(port) = port.parse::<u16>() else {
                return false;
            };
            (host.to_string(), Some(port))
        } else {
            (rule.trim_matches(['[', ']']).to_string(), None)
        }
    } else {
        (rule.to_string(), None)
    };
    if host.is_empty() || port.is_some_and(|port| target.port != port) {
        return false;
    }
    let target_host = target.host.trim_end_matches('.');
    if let Ok(ip) = target_host.parse::<IpAddr>() {
        if let Some((address, bits)) = host.split_once('/') {
            return address
                .trim_matches(['[', ']'])
                .parse::<IpAddr>()
                .ok()
                .zip(bits.parse::<u32>().ok())
                .is_some_and(|(address, bits)| in_subnet(ip, address, bits));
        }
        return host.parse::<IpAddr>().ok() == Some(ip);
    }
    let host = host.trim_start_matches('.').trim_end_matches('.');
    let Ok(url::Host::Domain(domain)) = url::Host::parse(host) else {
        return false;
    };
    target_host.eq_ignore_ascii_case(&domain)
        || (target_host.len() > domain.len()
            && target_host[..target_host.len() - domain.len()].ends_with('.')
            && target_host[target_host.len() - domain.len()..].eq_ignore_ascii_case(&domain))
}

fn in_subnet(ip: IpAddr, network: IpAddr, bits: u32) -> bool {
    match (ip, network) {
        (IpAddr::V4(ip), IpAddr::V4(network)) if bits <= 32 => {
            (u32::from(ip) ^ u32::from(network)).leading_zeros() >= bits
        }
        (IpAddr::V6(ip), IpAddr::V6(network)) if bits <= 128 => {
            (u128::from(ip) ^ u128::from(network)).leading_zeros() >= bits
        }
        _ => false,
    }
}

pub(super) fn authority(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

pub(super) fn start_tls<S: Read + Write + Send + 'static>(
    socket: S,
    hostname: &str,
    ca_path: &str,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<rustls::StreamOwned<ClientConnection, S>> {
    let (config, name) = client_parameters(hostname, ca_path, deadline, cancellation)?;
    run_protocol_step_before(
        move || {
            let session =
                ClientConnection::new(Arc::new(config), name).map_err(io::Error::other)?;
            Ok(rustls::StreamOwned::new(session, socket))
        },
        deadline,
        cancellation,
    )
}

pub(super) fn client_parameters(
    hostname: &str,
    ca_path: &str,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<(ClientConfig, ServerName<'static>)> {
    let ca_pem = if ca_path.is_empty() {
        None
    } else {
        let path = ca_path.to_string();
        Some(run_blocking_io_with_deadline(
            move || read_tls_config_file(&path, "TLS CA PEM"),
            deadline,
            cancellation,
        )?)
    };
    let hostname = hostname.to_owned();
    run_protocol_step_before(
        move || {
            ensure_rustls_crypto_provider();
            let config = ClientConfig::builder()
                .with_root_certificates(build_tls_root_store(ca_pem)?)
                .with_no_client_auth();
            let name = ServerName::try_from(hostname).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "invalid TLS server name")
            })?;
            Ok((config, name))
        },
        deadline,
        cancellation,
    )
}

pub(super) type NestedTls = rustls::StreamOwned<ClientConnection, TlsClientStream>;

pub(super) fn nested_step<T: Send + 'static>(
    mut stream: NestedTls,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
    step: impl Fn(&mut NestedTls) -> io::Result<T> + Clone + Send + 'static,
) -> io::Result<(NestedTls, T)> {
    loop {
        check_deadline_and_cancellation(deadline, cancellation)?;
        let (returned, result) =
            run_protocol_state_step(stream, step.clone(), deadline, cancellation)?;
        stream = returned;
        check_deadline_and_cancellation(deadline, cancellation)?;
        match result? {
            Ok(value) => return Ok((stream, value)),
            Err(error) if is_retryable_network_error(&error) => {
                let mut events = host_io::POLLIN;
                if stream.sock.conn.wants_write() {
                    events |= host_io::POLLOUT;
                }
                wait_for_fd_event(stream.sock.sock.as_raw_fd(), events, deadline, cancellation)?;
            }
            Err(error) => return Err(error),
        }
    }
}

pub(super) fn complete_nested_handshake(
    mut stream: NestedTls,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<NestedTls> {
    let deadline = tls_handshake_deadline(deadline)?;
    while stream.conn.is_handshaking() {
        (stream, _) = nested_step(stream, deadline, cancellation, |stream| {
            stream.conn.complete_io(&mut stream.sock)
        })?;
    }
    Ok(stream)
}
