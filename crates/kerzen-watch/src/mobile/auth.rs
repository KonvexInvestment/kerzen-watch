//! Kopplung am Mac. Der einmalige Code existiert nur im Speicher. Auf Platte
//! stehen die Option zum Wachhalten und ausschließlich Prüfsummen der
//! Geräteschlüssel und der Identität aus Tailscale Serve.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ring::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

pub const LIFETIME: Duration = Duration::from_secs(300);
const ATTEMPTS: u8 = 5;
const MAX_DEVICES: usize = 16;

#[derive(Clone, Serialize, Deserialize)]
struct Devices {
    owner: [u8; 32],
    tokens: Vec<[u8; 32]>,
    #[serde(default)]
    keep_awake: bool,
    /// Das erste Feld ist das bestehende Format von Mac-Build 4–6.
    /// Zusätzliche Freigaben bleiben beim Öffnen mit einer alten App unsichtbar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    depot: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    extra_depot: Vec<[u8; 32]>,
}

struct Challenge {
    code: String,
    expires: Instant,
    left: u8,
}

pub struct Access {
    path: PathBuf,
    devices: Devices,
    challenge: Option<Challenge>,
    // Nur ein Hinweis in der Geräteliste. Niemals eine Zugangsentscheidung.
    platforms: [Option<&'static str>; MAX_DEVICES],
}

fn hash(s: &[u8]) -> [u8; 32] {
    digest(&SHA256, s).as_ref().try_into().expect("SHA256")
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| io::Error::other("Zufallsquelle fehlt"))?;
    Ok(bytes)
}

impl Access {
    pub fn load(path: PathBuf) -> io::Result<Self> {
        if fs::metadata(&path)?.len() > 8192 {
            return Err(io::Error::other("Ungültige Gerätedatei"));
        }
        let devices: Devices = serde_json::from_slice(&fs::read(&path)?)?;
        if devices.tokens.is_empty() || devices.tokens.len() > MAX_DEVICES {
            return Err(io::Error::other("Ungültige Anzahl gekoppelter Geräte"));
        }
        let valid = |d: &[u8; 32]| devices.tokens.contains(d);
        if devices.depot.as_ref().is_some_and(|id| !valid(id))
            || devices.extra_depot.len() > devices.tokens.len()
            || !devices.extra_depot.iter().all(valid)
            || devices
                .tokens
                .iter()
                .enumerate()
                .any(|(i, id)| devices.tokens[..i].contains(id))
        {
            return Err(io::Error::other("Ungültige Gerätefreigabe"));
        }
        Ok(Self {
            path,
            devices,
            challenge: None,
            platforms: [None; MAX_DEVICES],
        })
    }

    pub fn new(path: PathBuf, owner: &str) -> Self {
        Self {
            path,
            devices: Devices {
                owner: hash(owner.as_bytes()),
                tokens: vec![],
                keep_awake: false,
                depot: None,
                extra_depot: vec![],
            },
            challenge: None,
            platforms: [None; MAX_DEVICES],
        }
    }

    pub fn count(&self) -> usize {
        self.devices.tokens.len()
    }

    pub fn shares_depot(&self) -> bool {
        self.devices.depot.is_some() || !self.devices.extra_depot.is_empty()
    }

    /// Die Nummer entspricht der Reihenfolge beim Koppeln, beginnend bei 1.
    /// Nur der autorisierte Schlüssel bestimmt den Eintrag. Der vom
    /// Client genannte Gerätetyp wird weder gespeichert noch vertraut.
    pub fn identify(&mut self, token: &[u8], platform: &[u8]) -> Option<usize> {
        let index = self.index(token)?;
        let name = match platform {
            b"iphone" => Some("iPhone"),
            b"ipad" => Some("iPad"),
            b"tv" => Some("Apple TV"),
            _ => None,
        };
        if name.is_some() {
            self.platforms[index] = name;
        }
        Some(index + 1)
    }

    pub fn platform(&self, number: usize) -> Option<&'static str> {
        number
            .checked_sub(1)
            .and_then(|i| self.platforms.get(i).copied().flatten())
    }

    pub fn allows_depot(&self, token: &[u8]) -> bool {
        self.index(token).is_some_and(|i| self.depot_for(i + 1))
    }

    pub fn depot_for(&self, number: usize) -> bool {
        let Some(id) = number
            .checked_sub(1)
            .and_then(|i| self.devices.tokens.get(i))
        else {
            return false;
        };
        self.devices.depot.as_ref() == Some(id) || self.devices.extra_depot.contains(id)
    }

    pub fn toggle_depot_for(&mut self, number: usize) -> io::Result<()> {
        let Some(&id) = number
            .checked_sub(1)
            .and_then(|i| self.devices.tokens.get(i))
        else {
            return Err(io::Error::other("Gerät ist nicht gekoppelt"));
        };
        let mut next = self.devices.clone();
        if self.depot_for(number) {
            next.extra_depot.retain(|d| *d != id);
            if next.depot == Some(id) {
                next.depot = next.extra_depot.pop();
            }
        } else if next.depot.is_none() {
            next.depot = Some(id);
        } else {
            next.extra_depot.push(id);
        }
        self.save(next)
    }

    pub fn keep_awake(&self) -> bool {
        self.devices.keep_awake && self.count() > 0
    }

    pub fn set_keep_awake(&mut self, enabled: bool) -> io::Result<()> {
        if self.count() == 0 {
            return Err(io::Error::other("Zuerst ein Gerät koppeln"));
        }
        let mut next = self.devices.clone();
        next.keep_awake = enabled;
        self.save(next)
    }

    pub fn is_owner(&self, user: &[u8]) -> bool {
        !user.is_empty() && bool::from(self.devices.owner.ct_eq(&hash(user)))
    }

    fn index(&self, token: &[u8]) -> Option<usize> {
        if token.len() != 64 {
            return None;
        }
        let h = hash(token);
        self.devices
            .tokens
            .iter()
            .position(|d| bool::from(d.ct_eq(&h)))
    }

    #[cfg(test)]
    pub fn authorized(&self, token: &[u8]) -> bool {
        self.index(token).is_some()
    }

    pub fn issue(&mut self, now: Instant) -> Result<(), &'static str> {
        if self.count() >= MAX_DEVICES {
            return Err("Gerätelimit erreicht. Zugriff zurücksetzen und neu koppeln.");
        }
        let n = u64::from_le_bytes(random().map_err(|_| "Zufallsquelle fehlt.")?);
        self.challenge = Some(Challenge {
            code: format!("{:08}", n % 100_000_000),
            expires: now + LIFETIME,
            left: ATTEMPTS,
        });
        Ok(())
    }

    pub fn challenge(&self, now: Instant) -> Option<(&str, Instant)> {
        let c = self.challenge.as_ref()?;
        (now < c.expires && c.left > 0).then_some((&c.code, c.expires))
    }

    pub fn cancel(&mut self) {
        self.challenge = None;
    }

    pub fn pair(&mut self, code: &[u8], now: Instant) -> io::Result<Option<String>> {
        let Some(c) = &mut self.challenge else {
            return Ok(None);
        };
        if now >= c.expires || c.left == 0 {
            self.cancel();
            return Ok(None);
        }
        c.left -= 1;
        if !bool::from(c.code.as_bytes().ct_eq(code)) {
            return Ok(None);
        }
        self.cancel();
        let token = random::<32>()?.map(|n| format!("{n:02x}")).concat();
        let mut next = self.devices.clone();
        next.tokens.push(hash(token.as_bytes()));
        // Erst nach erfolgreichem atomarem Speichern freigeben.
        self.save(next)?;
        Ok(Some(token))
    }

    fn save(&mut self, next: Devices) -> io::Result<()> {
        fs::create_dir_all(self.path.parent().unwrap())?;
        let tmp = self
            .path
            .with_extension(format!("{}.tmp", u64::from_le_bytes(random()?)));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = (|| {
            file.write_all(&serde_json::to_vec(&next)?)?;
            file.sync_all()?;
            fs::rename(&tmp, &self.path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result?;
        self.devices = next;
        Ok(())
    }

    pub fn revoke_all(&mut self) -> io::Result<()> {
        self.cancel();
        self.devices.tokens.clear();
        self.devices.depot = None;
        self.devices.extra_depot.clear();
        self.platforms.fill(None);
        self.devices.keep_awake = false;
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn depot_grants_are_explicit_persistent_and_only_follow_the_selected_devices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mobil.json");
        let mut access = Access::new(path.clone(), "owner");
        let now = Instant::now();
        let pair = |a: &mut Access| {
            a.issue(now).unwrap();
            let code = a.challenge(now).unwrap().0.to_owned();
            a.pair(code.as_bytes(), now).unwrap().unwrap()
        };
        assert!(access.toggle_depot_for(1).is_err());
        let first = pair(&mut access);
        let mut access = Access::load(path.clone()).unwrap();
        assert!(!access.allows_depot(first.as_bytes()));
        access.toggle_depot_for(1).unwrap();
        let second = pair(&mut access);
        let mut access = Access::load(path.clone()).unwrap();
        assert!(access.allows_depot(first.as_bytes()));
        assert!(!access.allows_depot(second.as_bytes()));
        assert!(access.toggle_depot_for(0).is_err());
        assert!(access.toggle_depot_for(3).is_err());
        assert_eq!(access.identify(first.as_bytes(), b"iphone"), Some(1));
        assert_eq!(access.identify(second.as_bytes(), b"tv"), Some(2));
        assert_eq!(access.identify(b"forged", b"tv"), None);
        assert_eq!(access.platform(2), Some("Apple TV"));
        assert!(!access.allows_depot(second.as_bytes()));
        access.toggle_depot_for(2).unwrap();
        let third = pair(&mut access);
        let mut access = Access::load(path.clone()).unwrap();
        assert!(access.allows_depot(first.as_bytes()));
        assert!(access.allows_depot(second.as_bytes()));
        assert!(!access.allows_depot(third.as_bytes()));
        assert_eq!(access.platform(2), None);
        access.toggle_depot_for(2).unwrap();
        assert!(access.allows_depot(first.as_bytes()));
        assert!(!access.allows_depot(second.as_bytes()));
        access.toggle_depot_for(2).unwrap();
        access.toggle_depot_for(1).unwrap();
        let mut access = Access::load(path).unwrap();
        assert!(!access.allows_depot(first.as_bytes()));
        assert!(access.allows_depot(second.as_bytes()));
        assert!(!access.allows_depot(third.as_bytes()));
        access.revoke_all().unwrap();
        assert!(!access.shares_depot());
    }

    #[test]
    fn one_time_per_device_only_digests_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mobil.json");
        let mut access = Access::new(path.clone(), "owner@example.test");
        let now = Instant::now();
        assert!(access.is_owner(b"owner@example.test"));
        assert!(!access.is_owner(b"someone"));
        assert!(!access.is_owner(b""));
        let mut tokens = Vec::new();
        for _ in 0..2 {
            access.issue(now).unwrap();
            let code = access.challenge(now).unwrap().0.to_owned();
            assert_eq!(code.len(), 8);
            let key = access.pair(code.as_bytes(), now).unwrap().unwrap();
            assert_eq!(key.len(), 64);
            assert!(access.pair(code.as_bytes(), now).unwrap().is_none());
            assert!(access.authorized(key.as_bytes()));
            assert!(!access.authorized(code.as_bytes()));
            tokens.push(key);
        }
        let mut restored = Access::load(path.clone()).unwrap();
        assert_eq!(restored.count(), 2);
        let file = fs::read_to_string(&path).unwrap();
        assert!(!file.contains("owner@example.test"));
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        for token in &tokens {
            assert!(restored.authorized(token.as_bytes()));
            assert!(!file.contains(token));
        }
        restored.revoke_all().unwrap();
        assert!(!path.exists());
        assert!(!restored.authorized(tokens[0].as_bytes()));
    }

    #[test]
    fn keeping_awake_is_opt_in_and_bound_to_pairing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mobil.json");
        let mut auth = Access::new(path.clone(), "owner");
        assert!(!auth.keep_awake());
        assert!(auth.set_keep_awake(true).is_err());
        let now = Instant::now();
        auth.issue(now).unwrap();
        let code = auth.challenge(now).unwrap().0.to_owned();
        let key = auth.pair(code.as_bytes(), now).unwrap().unwrap();
        assert!(!Access::load(path.clone()).unwrap().keep_awake());
        auth.set_keep_awake(true).unwrap();
        let mut auth = Access::load(path.clone()).unwrap();
        assert!(auth.keep_awake());
        assert!(auth.authorized(key.as_bytes()));
        auth.set_keep_awake(false).unwrap();
        assert!(!Access::load(path).unwrap().keep_awake());
        auth.revoke_all().unwrap();
        assert!(!auth.keep_awake());
    }

    #[test]
    fn replaces_expires_and_locks_codes() {
        let dir = tempfile::tempdir().unwrap();
        let mut access = Access::new(dir.path().join("mobil.json"), "person");
        let now = Instant::now();
        access.issue(now).unwrap();
        let expired = access.challenge(now).unwrap().0.to_owned();
        assert!(
            access
                .pair(expired.as_bytes(), now + LIFETIME)
                .unwrap()
                .is_none()
        );
        access.issue(now).unwrap();
        let correct = access.challenge(now).unwrap().0.to_owned();
        for _ in 0..ATTEMPTS {
            assert!(access.pair(b"invalid", now).unwrap().is_none());
        }
        assert!(access.challenge(now).is_none());
        assert!(access.pair(correct.as_bytes(), now).unwrap().is_none());
        assert_eq!(access.count(), 0);
    }
}
