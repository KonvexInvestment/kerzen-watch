//! Blockierende WebSocket-Verbindung zu Hyperliquid (`wss://api.hyperliquid.xyz/ws`).
//!
//! Eine kurze Lesefrist ([`READ_TIMEOUT`]) hält den Worker-Thread reaktionsfähig
//! für Befehle aus den Fenstern und für das regelmäßige `ping`.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use rustls::RootCertStore;
use rustls_pki_types::CertificateDer;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Connector, Message, WebSocket};

use crate::api::{HlError, ssl_cert_file_certs};
use crate::wire::{self, WsMessage, WsSub};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const READ_TIMEOUT: Duration = Duration::from_millis(200);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// Offene WebSocket-Verbindung mit gemerkten Abonnements.
pub struct WsConn {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    active: BTreeSet<WsSub>,
}

/// Zerlegt `wss://host[:port]/path` in `(host, port)`.
fn host_port(url: &str) -> Result<(String, u16), HlError> {
    let (default_port, rest) = if let Some(r) = url.strip_prefix("wss://") {
        (443u16, r)
    } else if let Some(r) = url.strip_prefix("ws://") {
        (80u16, r)
    } else {
        return Err(HlError::Ws(format!("ungültige WebSocket-URL: {url}")));
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return Err(HlError::Ws(format!("Host fehlt in URL: {url}")));
    }
    match authority.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() => {
            let port: u16 = p
                .parse()
                .map_err(|_| HlError::Ws(format!("Port ungültig: {p}")))?;
            Ok((h.to_owned(), port))
        }
        _ => Ok((authority.to_owned(), default_port)),
    }
}

fn set_timeouts(
    stream: &mut MaybeTlsStream<TcpStream>,
    read: Duration,
    write: Duration,
) -> std::io::Result<()> {
    match stream {
        MaybeTlsStream::Plain(tcp) => {
            tcp.set_read_timeout(Some(read))?;
            tcp.set_write_timeout(Some(write))
        }
        MaybeTlsStream::Rustls(tls) => {
            tls.get_mut().set_read_timeout(Some(read))?;
            tls.get_mut().set_write_timeout(Some(write))
        }
        _ => Ok(()),
    }
}

/// Baut bei gesetztem `SSL_CERT_FILE` denselben Rustls-Connector wie `InfoApi`;
/// sonst `None` (eingebettete WebPKI-Wurzeln von Tungstenite).
fn tls_connector() -> Result<Option<Connector>, HlError> {
    let Some(certs) = ssl_cert_file_certs() else {
        return Ok(None);
    };
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let (added, _) = roots.add_parsable_certificates(
        certs
            .into_iter()
            .map(|c| CertificateDer::from(c.der().to_vec())),
    );
    if added == 0 {
        return Ok(None);
    }
    // `ring` ist bereits der gemeinsame Provider von `ureq` und `tungstenite`
    // (ohne zusätzliche C-Abhängigkeit wie `aws-lc-sys`).
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| HlError::Ws(format!("TLS-Konfiguration fehlgeschlagen: {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Some(Connector::Rustls(Arc::new(cfg))))
}

impl WsConn {
    /// Verbindet sich mit `url` (TLS über `rustls`, optional mit `SSL_CERT_FILE`).
    pub fn connect(url: &str) -> Result<WsConn, HlError> {
        let (host, port) = host_port(url)?;
        let addrs: Vec<_> = (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|e| HlError::Ws(format!("DNS fehlgeschlagen: {e}")))?
            .collect();
        if addrs.is_empty() {
            return Err(HlError::Ws("keine Adresse aufgelöst".into()));
        }
        let mut last_err = None;
        let mut stream = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
                Ok(tcp) => {
                    stream = Some(tcp);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let tcp = stream.ok_or_else(|| {
            HlError::Ws(format!(
                "TCP-Verbindung fehlgeschlagen: {}",
                last_err.map_or_else(|| "unbekannt".into(), |e| e.to_string())
            ))
        })?;
        tcp.set_read_timeout(Some(HANDSHAKE_TIMEOUT))
            .map_err(|e| HlError::Ws(e.to_string()))?;
        tcp.set_write_timeout(Some(HANDSHAKE_TIMEOUT))
            .map_err(|e| HlError::Ws(e.to_string()))?;

        let connector = tls_connector()?;
        let (mut socket, _) = tungstenite::client_tls_with_config(url, tcp, None, connector)
            .map_err(|e| HlError::Ws(format!("Handshake fehlgeschlagen: {e}")))?;
        set_timeouts(socket.get_mut(), READ_TIMEOUT, WRITE_TIMEOUT)
            .map_err(|e| HlError::Ws(e.to_string()))?;
        Ok(WsConn {
            socket,
            active: BTreeSet::new(),
        })
    }

    /// Gleicht die laufenden Abos an `wanted` an.
    pub fn sync_subscriptions(&mut self, wanted: &BTreeSet<WsSub>) -> Result<(), HlError> {
        let remove: Vec<WsSub> = self.active.difference(wanted).cloned().collect();
        for sub in remove {
            self.send_text(wire::ws_sub_message("unsubscribe", &sub))?;
            self.active.remove(&sub);
        }
        let add: Vec<WsSub> = wanted.difference(&self.active).cloned().collect();
        for sub in add {
            self.send_text(wire::ws_sub_message("subscribe", &sub))?;
            self.active.insert(sub);
        }
        Ok(())
    }

    /// Sendet ein JSON-`ping` als Lebenszeichen.
    pub fn send_ping(&mut self) -> Result<(), HlError> {
        self.send_text(wire::ws_ping().to_owned())
    }

    fn send_text(&mut self, text: String) -> Result<(), HlError> {
        self.socket
            .send(Message::Text(text.into()))
            .map_err(|e| HlError::Ws(e.to_string()))
    }

    /// Liest die nächste Nachricht bis [`READ_TIMEOUT`]; `Ok(None)` bei Frist.
    pub fn poll(&mut self) -> Result<Option<WsMessage>, HlError> {
        match self.socket.read() {
            Ok(Message::Text(text)) => Ok(Some(wire::parse_ws_message(text.as_str()))),
            Ok(Message::Ping(payload)) => {
                let _ = self.socket.send(Message::Pong(payload));
                Ok(None)
            }
            Ok(Message::Pong(_)) => Ok(Some(WsMessage::Pong)),
            Ok(Message::Close(_)) => Err(HlError::Ws("Server hat Verbindung geschlossen".into())),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(ref e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                Ok(None)
            }
            Err(e) => Err(HlError::Ws(e.to_string())),
        }
    }

    pub fn close(mut self) {
        let _ = self.socket.close(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_port_parses_wss_and_ws_urls() {
        assert_eq!(
            host_port("wss://api.hyperliquid.xyz/ws").unwrap(),
            ("api.hyperliquid.xyz".into(), 443)
        );
        assert_eq!(
            host_port("ws://127.0.0.1:9001/ws").unwrap(),
            ("127.0.0.1".into(), 9001)
        );
        assert!(host_port("https://api.hyperliquid.xyz").is_err());
    }
}
