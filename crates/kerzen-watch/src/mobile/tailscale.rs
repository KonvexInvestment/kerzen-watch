//! Eigener HTTPS-Port in einer Vordergrund-Sitzung von Tailscale Serve.
//! Keine Änderung von ACLs, Login, Funnel oder bestehenden Serve-Regeln.
use super::{
    Helper,
    auth::Access,
    server::{PORT, Server},
};
use serde_json::Value;
use std::io;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const HTTPS: &str = "8443";
const UNAVAILABLE: &str = "Tailscale am Mac starten und verbinden.";
const DENIED: &str = "MagicDNS und HTTPS in Tailscale für diesen Mac aktivieren.";
const FAILED: &str = "Tailscale Serve konnte den privaten Zugang nicht starten.";

pub struct Tunnel {
    child: Helper,
    pub host: String,
}

impl Tunnel {
    pub fn running(&mut self) -> bool {
        self.child.running()
    }
}

pub struct Ready {
    pub listener: TcpListener,
    pub tunnel: Tunnel,
    pub access: Access,
}

// UserEvent implementiert Debug. Keine Geräte- oder Verbindungsdaten drucken.
impl std::fmt::Debug for Ready {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tailscale Serve")
    }
}

fn command() -> Result<Command, &'static str> {
    let path = [
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "/opt/homebrew/bin/tailscale",
        "/usr/local/bin/tailscale",
    ]
    .into_iter()
    .find(|p| Path::new(p).is_file())
    .ok_or("Tailscale ist nicht installiert.")?;
    let mut cmd = Command::new(path);
    cmd.env("TAILSCALE_BE_CLI", "1")
        .stderr(Stdio::null())
        .stdin(Stdio::null());
    Ok(cmd)
}

fn json(args: &[&str]) -> Result<Value, &'static str> {
    let result = command()?.args(args).output().map_err(|_| UNAVAILABLE)?;
    if !result.status.success() {
        return Err(UNAVAILABLE);
    }
    serde_json::from_slice(&result.stdout).map_err(|_| UNAVAILABLE)
}

fn identity(status: &Value) -> Result<(String, &str), &'static str> {
    if status["BackendState"] != "Running" {
        return Err(UNAVAILABLE);
    }
    let me = &status["Self"];
    if me["Tags"].as_array().is_some_and(|tags| !tags.is_empty()) {
        return Err("Tailscale mit einem persönlichen Konto ohne Geräte-Tag verwenden.");
    }
    let host = me["DNSName"].as_str().ok_or(DENIED)?.trim_end_matches('.');
    if !host.ends_with(".ts.net")
        || host.len() > 253
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        || !status["CertDomains"]
            .as_array()
            .is_some_and(|domains| domains.iter().any(|d| d == host))
    {
        return Err(DENIED);
    }
    let id = me["UserID"].as_u64().ok_or(UNAVAILABLE)?.to_string();
    let owner = status["User"][id]["LoginName"]
        .as_str()
        .filter(|s| !s.is_empty() && s.is_ascii())
        .ok_or("Tailscale mit einem persönlichen Konto ohne Geräte-Tag verwenden.")?;
    Ok((host.to_owned(), owner))
}

fn occupied(s: &Value) -> bool {
    !s["TCP"][HTTPS].is_null()
        || s["Web"]
            .as_object()
            .is_some_and(|web| web.keys().any(|key| key.ends_with(":8443")))
        || s["AllowFunnel"].as_object().is_some_and(|entries| {
            entries
                .iter()
                .any(|(key, active)| active == true && key.ends_with(":8443"))
        })
        || s["Foreground"]
            .as_object()
            .is_some_and(|entries| entries.values().any(occupied))
}

pub fn path() -> Option<PathBuf> {
    crate::zuletzt::dir().map(|dir| dir.join("mobil.json"))
}

/// Auf einem eigenen Thread. Erst den lokalen Port reservieren; niemals
/// versehentlich einen Dienst eines anderen Prozesses freigeben.
pub fn connect() -> Result<Box<Ready>, &'static str> {
    let path = path().ok_or("Kein Benutzerordner verfügbar.")?;
    connect_at(path)
}

fn connect_at(path: PathBuf) -> Result<Box<Ready>, &'static str> {
    let status = json(&["status", "--json"])?;
    let (host, owner) = identity(&status)?;
    let access = match Access::load(path.clone()) {
        Ok(a) if a.is_owner(owner.as_bytes()) => a,
        Ok(_) => return Err("Anderes Tailscale-Konto. Geräte zuerst trennen."),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Access::new(path, owner),
        Err(_) => return Err("Gerätedatei nicht lesbar. Geräte zuerst trennen."),
    };
    let listener = Server::bind().map_err(|_| "Lokaler Port 39181 ist belegt.")?;
    if occupied(&json(&["serve", "status", "--json"])?) {
        return Err("Port 8443 in Tailscale ist bereits belegt.");
    }
    let target = format!("http://127.0.0.1:{PORT}");
    let child =
        Helper::linked(command()?.args(["serve", "--https=8443", &target])).map_err(|_| FAILED)?;
    let mut tunnel = Tunnel { child, host };
    let end = Instant::now() + Duration::from_secs(8);
    while tunnel.running() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(250));
        let config = json(&["serve", "status", "--json"])?;
        if serves(&config, &format!("{}:{HTTPS}", tunnel.host), &target) {
            return Ok(Box::new(Ready {
                listener,
                tunnel,
                access,
            }));
        }
    }
    Err(FAILED)
}

fn serves(s: &Value, name: &str, target: &str) -> bool {
    if s["AllowFunnel"][name] == true {
        return false;
    }
    (s["TCP"][HTTPS]["HTTPS"] == true
        && s["Web"][name]["Handlers"]["/"]["Proxy"]
            .as_str()
            .is_some_and(|p| p.trim_end_matches('/') == target))
        || s["Foreground"]
            .as_object()
            .is_some_and(|entries| entries.values().any(|config| serves(config, name, target)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Nur explizit mit dem kompilierten Apple-Testclient ausführen. Verwendet
    /// den echten privaten Proxy und ein temporäres Geräteverzeichnis.
    #[test]
    #[ignore = "Privater Tailscale-Serve-Test, siehe docs/apple.md"]
    fn mobile_tailnet() {
        use super::super::{server::Event, simulator};
        use std::io::Write;
        let Some(client) = std::env::var_os("KW_TAILNET_CLIENT") else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let Ready {
            listener,
            tunnel,
            mut access,
        } = *connect_at(temp.path().join("test.json")).unwrap();
        let now = Instant::now();
        access.issue(now).unwrap();
        let code = access.challenge(now).unwrap().0.to_owned();
        let server = Server::start(listener, access, |event| {
            if let Event::Read(query, reply) = event {
                let _ = reply.send(simulator::example(&query));
            }
        })
        .unwrap();
        println!("Privater HTTPS-Dienst auf Port 8443 eingerichtet.");
        let mut test = Command::new(client).stdin(Stdio::piped()).spawn().unwrap();
        writeln!(test.stdin.take().unwrap(), "{}\n{}", tunnel.host, code).unwrap();
        let result = test.wait().unwrap();
        let mut access = server.access.lock().unwrap();
        let devices = access.count();
        access.revoke_all().unwrap();
        drop(tunnel);
        assert!(result.success(), "Swift-Verbindungstest fehlgeschlagen");
        assert_eq!(devices, 1);
    }

    #[test]
    fn only_a_private_proxy_to_our_own_port_counts() {
        let mut config = json!({"TCP":{"443":{"HTTPS":true}}});
        assert!(!occupied(&config));
        let name = "mac.test.ts.net:8443";
        config["Foreground"] = json!({"other":{"TCP":{"8443":{"HTTPS":true}},
            "Web":{name:{"Handlers":{"/":{"Proxy":"http://127.0.0.1:39181"}}}}}});
        assert!(occupied(&config));
        assert!(serves(&config, name, "http://127.0.0.1:39181"));
        assert!(!serves(&config, name, "http://127.0.0.1:9999"));
        config["AllowFunnel"] = json!({name:true});
        assert!(!serves(&config, name, "http://127.0.0.1:39181"));
    }

    #[test]
    fn require_personal_login_https_and_running_tailscale() {
        let mut status = json!({"BackendState":"Running", "Self":{"UserID":1,"DNSName":"mac.test.ts.net."},
            "User":{"1":{"LoginName":"owner"}}, "CertDomains":["mac.test.ts.net"]});
        assert_eq!(
            identity(&status).unwrap(),
            ("mac.test.ts.net".into(), "owner")
        );
        status["BackendState"] = json!("Stopped");
        assert!(identity(&status).is_err());
        status["BackendState"] = json!("Running");
        status["Self"]["Tags"] = json!(["tag:test"]);
        assert!(identity(&status).is_err());
        status["Self"]["Tags"] = json!([]);
        status["Self"]["DNSName"] = json!("mac.invalid.");
        assert!(identity(&status).is_err());
    }
}
