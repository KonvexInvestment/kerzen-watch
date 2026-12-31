//! Kopplung am Mac. Der einmalige Code existiert nur im Speicher. Auf Platte
//! stehen die Option zum Wachhalten, der Gerätetyp (iPhone, iPad, Apple TV)
//! und ausschließlich Prüfsummen der Geräteschlüssel und der Identität aus
//! Tailscale Serve.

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

/// Nur ein Hinweis in der Geräteliste. Niemals eine Zugangsentscheidung.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Iphone,
    Ipad,
    Tv,
    /// Auch ein Typ, den erst eine spätere Version kennt.
    #[serde(other)]
    Unknown,
}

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
    /// Je Platz in `tokens`. Eine ältere App lässt das Feld beim Speichern
    /// weg, dann melden die Geräte ihren Typ beim nächsten Abruf neu.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    platforms: Vec<Kind>,
}

impl Devices {
    fn withdraw_depot(&mut self, id: &[u8; 32]) {
        self.extra_depot.retain(|d| d != id);
        if self.depot.as_ref() == Some(id) {
            self.depot = self.extra_depot.pop();
        }
    }
}

/// Eintrag für einen freien Platz. Er hält die Nummern der übrigen Geräte
/// auch dann, wenn eine ältere App die Datei liest: Sie zeigt dort noch ein
/// Gerät, aber zu diesem Wert gibt es keinen Schlüssel. Der Index hält die
/// Einträge verschieden, doppelte lehnt sie ab.
fn vacant(index: usize) -> [u8; 32] {
    let mut id = [0; 32];
    id[31] = index as u8;
    id
}

fn is_vacant(id: &[u8; 32]) -> bool {
    id[..31] == [0; 31]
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
}

fn hash(s: &[u8]) -> [u8; 32] {
    digest(&SHA256, s).as_ref().try_into().expect("SHA256")
}

fn unpaired() -> io::Error {
    io::Error::other("Gerät ist nicht gekoppelt")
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
        let mut devices: Devices = serde_json::from_slice(&fs::read(&path)?)?;
        if devices.tokens.iter().all(is_vacant) || devices.tokens.len() > MAX_DEVICES {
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
        // Eine ältere App bietet auch für freie Plätze den Schalter an.
        for index in 0..devices.tokens.len() {
            devices.withdraw_depot(&vacant(index));
        }
        devices
            .platforms
            .resize(devices.tokens.len(), Kind::Unknown);
        Ok(Self {
            path,
            devices,
            challenge: None,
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
                platforms: vec![],
            },
            challenge: None,
        }
    }

    pub fn count(&self) -> usize {
        self.numbers().count()
    }

    /// Nummern der gekoppelten Geräte. Nach dem Trennen haben sie Lücken.
    pub fn numbers(&self) -> impl Iterator<Item = usize> {
        (1..=self.devices.tokens.len()).filter(|&n| self.id(n).is_some())
    }

    pub fn id(&self, number: usize) -> Option<[u8; 32]> {
        let id = self.devices.tokens.get(number.checked_sub(1)?)?;
        (!is_vacant(id)).then_some(*id)
    }

    #[cfg(test)]
    pub fn shares_depot(&self) -> bool {
        self.devices.depot.is_some() || !self.devices.extra_depot.is_empty()
    }

    /// Die Nummer beginnt bei 1 und bleibt, solange das Gerät gekoppelt ist.
    /// Nur der autorisierte Schlüssel bestimmt den Eintrag. Dem vom Client
    /// genannten Gerätetyp wird nicht vertraut, er steht nur in der Liste.
    pub fn identify(&mut self, token: &[u8], platform: &[u8]) -> Option<usize> {
        let index = self.index(token)?;
        let kind = match platform {
            b"iphone" => Kind::Iphone,
            b"ipad" => Kind::Ipad,
            b"tv" => Kind::Tv,
            _ => Kind::Unknown,
        };
        if kind != Kind::Unknown && self.devices.platforms[index] != kind {
            let mut next = self.devices.clone();
            next.platforms[index] = kind;
            // Ein Hinweis darf keinen Abruf aufhalten. Ohne Speichern gilt er
            // bis zum Beenden, statt es bei jedem Abruf neu zu versuchen.
            if self.save(next.clone()).is_err() {
                self.devices = next;
            }
        }
        Some(index + 1)
    }

    pub fn platform(&self, number: usize) -> Option<&'static str> {
        match self.devices.platforms.get(number.checked_sub(1)?)? {
            Kind::Iphone => Some("iPhone"),
            Kind::Ipad => Some("iPad"),
            Kind::Tv => Some("Apple TV"),
            Kind::Unknown => None,
        }
    }

    pub fn allows_depot(&self, token: &[u8]) -> bool {
        self.index(token).is_some_and(|i| self.depot_for(i + 1))
    }

    pub fn depot_for(&self, number: usize) -> bool {
        self.id(number).is_some_and(|id| {
            self.devices.depot == Some(id) || self.devices.extra_depot.contains(&id)
        })
    }

    pub fn toggle_depot_for(&mut self, number: usize) -> io::Result<()> {
        let id = self.id(number).ok_or_else(unpaired)?;
        let mut next = self.devices.clone();
        if self.depot_for(number) {
            next.withdraw_depot(&id);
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

    pub fn authorized(&self, token: &[u8]) -> bool {
        self.index(token).is_some()
    }

    pub fn issue(&mut self, now: Instant) -> Result<(), &'static str> {
        if self.count() >= MAX_DEVICES {
            return Err("Gerätelimit erreicht. Zuerst ein Gerät trennen.");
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
        let id = hash(token.as_bytes());
        // Freigaben gehören zur Prüfsumme des Schlüssels, nicht zum Platz.
        // Auf einem frei gewordenen Platz beginnt das neue Gerät deshalb ohne.
        if let Some(free) = next.tokens.iter_mut().find(|id| is_vacant(id)) {
            *free = id;
        } else {
            next.tokens.push(id);
            next.platforms.push(Kind::Unknown);
        }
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

    /// Trennt ein Gerät, die übrigen behalten Nummer und Freigabe. Im
    /// Speicher endet der Zugriff auch dann, wenn das Speichern scheitert.
    pub fn revoke(&mut self, number: usize) -> io::Result<()> {
        let id = self.id(number).ok_or_else(unpaired)?;
        if self.count() == 1 {
            return self.revoke_all();
        }
        let index = number - 1;
        self.devices.withdraw_depot(&id);
        self.devices.tokens[index] = vacant(index);
        self.devices.platforms[index] = Kind::Unknown;
        self.save(self.devices.clone())
    }

    /// Trennt noch einmal, was sich beim Trennen nicht speichern ließ. Nach
    /// einem Abbruch der Verbindung liest die App die alte Datei erneut.
    pub fn withdraw(&mut self, ids: &[[u8; 32]]) {
        for id in ids {
            let number = self.numbers().find(|&n| self.id(n) == Some(*id));
            if let Some(n) = number {
                let _ = self.revoke(n);
            }
        }
    }

    pub fn revoke_all(&mut self) -> io::Result<()> {
        self.cancel();
        self.devices.tokens.clear();
        self.devices.platforms.clear();
        self.devices.depot = None;
        self.devices.extra_depot.clear();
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

    fn pair(access: &mut Access) -> String {
        let now = Instant::now();
        access.issue(now).unwrap();
        let code = access.challenge(now).unwrap().0.to_owned();
        access.pair(code.as_bytes(), now).unwrap().unwrap()
    }

    #[test]
    fn an_unsaved_revocation_survives_reading_the_old_file_again() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("mobil");
        let path = folder.join("mobil.json");
        let mut access = Access::new(path.clone(), "owner");
        let bearers = [pair(&mut access), pair(&mut access), pair(&mut access)];
        access.toggle_depot_for(1).unwrap();
        let ids = [1, 2].map(|n| access.id(n).unwrap());
        let lock = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
        lock(0o500);
        assert!(access.revoke(1).is_err() && access.revoke(2).is_err());
        let mut again = Access::load(path.clone()).unwrap();
        assert!(again.authorized(bearers[0].as_bytes()) && again.depot_for(1));
        again.withdraw(&ids);
        assert_eq!(again.numbers().collect::<Vec<_>>(), [3]);
        assert!(!again.authorized(bearers[0].as_bytes()) && !again.shares_depot());
        // Sobald die Datei wieder schreibbar ist, steht es auch dort.
        lock(0o700);
        let mut again = Access::load(path.clone()).unwrap();
        again.withdraw(&ids);
        let saved = Access::load(path).unwrap();
        assert_eq!(saved.numbers().collect::<Vec<_>>(), [3]);
        assert!(saved.authorized(bearers[2].as_bytes()));
    }

    /// Format und Prüfung der App vor dem einzelnen Trennen.
    #[derive(Serialize, Deserialize)]
    struct Before {
        owner: [u8; 32],
        tokens: Vec<[u8; 32]>,
        #[serde(default)]
        keep_awake: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depot: Option<[u8; 32]>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        extra_depot: Vec<[u8; 32]>,
    }

    impl Before {
        fn load(path: &PathBuf) -> Self {
            let file = fs::read(path).unwrap();
            assert!(file.len() <= 8192);
            let d: Self = serde_json::from_slice(&file).unwrap();
            assert!((1..=MAX_DEVICES).contains(&d.tokens.len()));
            assert!(
                d.depot
                    .iter()
                    .chain(&d.extra_depot)
                    .all(|id| d.tokens.contains(id))
            );
            assert!(d.extra_depot.len() <= d.tokens.len());
            for (i, id) in d.tokens.iter().enumerate() {
                assert!(!d.tokens[..i].contains(id));
            }
            d
        }

        fn number(&self, token: &str) -> Option<usize> {
            let id = hash(token.as_bytes());
            self.tokens.iter().position(|d| *d == id).map(|i| i + 1)
        }

        fn depot(&self, token: &str) -> bool {
            let id = hash(token.as_bytes());
            self.depot == Some(id) || self.extra_depot.contains(&id)
        }
    }

    #[test]
    fn revoking_one_device_keeps_the_numbers_and_grants_of_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mobil.json");
        let mut access = Access::new(path.clone(), "owner");
        let keys: Vec<String> = (0..4).map(|_| pair(&mut access)).collect();
        for (key, platform) in keys.iter().zip([&b"iphone"[..], b"ipad", b"tv", b"tv"]) {
            access.identify(key.as_bytes(), platform).unwrap();
        }
        // Gerät 2 trägt die erste Freigabe, sie steht in einem eigenen Feld.
        for number in [2, 3, 1] {
            access.toggle_depot_for(number).unwrap();
        }
        access.set_keep_awake(true).unwrap();
        for wrong in [0, 5, 99] {
            assert!(access.revoke(wrong).is_err());
        }
        assert_eq!(access.count(), 4);

        access.revoke(2).unwrap();
        for mut access in [Access::load(path.clone()).unwrap(), access] {
            assert_eq!(access.numbers().collect::<Vec<_>>(), [1, 3, 4]);
            assert_eq!(access.count(), 3);
            assert!(!access.authorized(keys[1].as_bytes()));
            assert!(!access.allows_depot(keys[1].as_bytes()));
            assert!(!access.depot_for(2));
            assert_eq!(access.platform(2), None);
            assert!(access.toggle_depot_for(2).is_err());
            assert!(access.revoke(2).is_err());
            assert_eq!(access.identify(keys[0].as_bytes(), b""), Some(1));
            assert_eq!(access.identify(keys[2].as_bytes(), b""), Some(3));
            assert_eq!(access.identify(keys[3].as_bytes(), b""), Some(4));
            assert_eq!([1, 3, 4].map(|n| access.depot_for(n)), [true, true, false]);
            assert_eq!(access.platform(3), Some("Apple TV"));
            assert!(access.keep_awake());
        }

        // Der freie Platz wird wieder belegt, ohne Freigabe und ohne Typ.
        let mut access = Access::load(path.clone()).unwrap();
        let new = pair(&mut access);
        assert_eq!(access.identify(new.as_bytes(), b""), Some(2));
        assert!(!access.depot_for(2));
        assert_eq!(access.platform(2), None);
        assert!(!access.authorized(keys[1].as_bytes()));
        let next = pair(&mut access);
        assert_eq!(access.identify(next.as_bytes(), b""), Some(5));

        // Mit dem letzten Gerät verschwindet auch die Datei.
        for number in [1, 2, 3, 4] {
            access.revoke(number).unwrap();
        }
        assert!(access.authorized(next.as_bytes()));
        assert!(path.exists());
        access.revoke(5).unwrap();
        assert_eq!(access.count(), 0);
        assert!(!access.keep_awake());
        assert!(!path.exists());
    }

    #[test]
    fn a_revoked_device_frees_its_place_at_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mobil.json");
        let mut access = Access::new(path.clone(), "owner");
        for number in 1..=MAX_DEVICES {
            let key = pair(&mut access);
            access.identify(key.as_bytes(), b"iphone").unwrap();
            access.toggle_depot_for(number).unwrap();
        }
        assert!(access.issue(Instant::now()).is_err());
        // Auch voll belegt bleibt die Datei unter der Grenze beim Laden.
        assert_eq!(Access::load(path).unwrap().count(), MAX_DEVICES);
        access.revoke(7).unwrap();
        let key = pair(&mut access);
        assert_eq!(access.identify(key.as_bytes(), b"ipad"), Some(7));
        assert!(access.issue(Instant::now()).is_err());
    }

    #[test]
    fn access_ends_even_if_the_revocation_cannot_be_saved() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("app");
        let path = folder.join("mobil.json");
        let mut access = Access::new(path.clone(), "owner");
        let keys = [pair(&mut access), pair(&mut access)];
        access.toggle_depot_for(1).unwrap();
        // Eine Datei anstelle des Ordners lässt jedes Speichern scheitern.
        let aside = dir.path().join("beiseite");
        fs::rename(&folder, &aside).unwrap();
        fs::write(&folder, "").unwrap();
        assert_eq!(access.identify(keys[1].as_bytes(), b"tv"), Some(2));
        assert_eq!(access.platform(2), Some("Apple TV"));
        assert!(access.revoke(1).is_err());
        assert!(!access.authorized(keys[0].as_bytes()));
        assert!(!access.shares_depot());
        // Das nächste gelungene Speichern holt es nach.
        fs::remove_file(&folder).unwrap();
        fs::rename(&aside, &folder).unwrap();
        access.toggle_depot_for(2).unwrap();
        let access = Access::load(path).unwrap();
        assert_eq!(access.numbers().collect::<Vec<_>>(), [2]);
        assert!(!access.authorized(keys[0].as_bytes()));
    }

    #[test]
    fn files_of_the_previous_app_stay_readable_in_both_directions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mobil.json");
        let keys: Vec<String> = (0..3).map(|n| format!("{n}").repeat(64)).collect();
        let ids: Vec<_> = keys.iter().map(|k| hash(k.as_bytes())).collect();
        let old = Before {
            owner: hash(b"owner"),
            tokens: ids.clone(),
            keep_awake: true,
            depot: Some(ids[1]),
            extra_depot: vec![ids[2]],
        };
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let mut access = Access::load(path.clone()).unwrap();
        assert_eq!(access.numbers().collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!([1, 2, 3].map(|n| access.depot_for(n)), [false, true, true]);
        assert_eq!(access.platform(1), None);
        assert!(access.keep_awake());

        // Zurück zur vorigen App: gleiche Nummern, niemand sieht mehr.
        access.identify(keys[2].as_bytes(), b"ipad").unwrap();
        access.revoke(2).unwrap();
        let mut old = Before::load(&path);
        assert_eq!(
            [0, 1, 2].map(|i| old.number(&keys[i])),
            [Some(1), None, Some(3)]
        );
        assert_eq!([0, 1, 2].map(|i| old.depot(&keys[i])), [false, false, true]);

        // Dort lässt sich auch der freie Platz freigeben. Das darf das Gerät,
        // das ihn später belegt, nicht erben.
        old.extra_depot.push(old.tokens[1]);
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let mut access = Access::load(path.clone()).unwrap();
        assert_eq!(access.numbers().collect::<Vec<_>>(), [1, 3]);
        assert_eq!(access.platform(3), None);
        let new = pair(&mut access);
        assert_eq!(access.identify(new.as_bytes(), b"tv"), Some(2));
        assert!(!access.allows_depot(new.as_bytes()));
        let access = Access::load(path.clone()).unwrap();
        assert_eq!([1, 2, 3].map(|n| access.depot_for(n)), [false, false, true]);
        assert!(!Before::load(&path).depot(&new));

        // Nur freie Plätze sind keine Kopplung.
        old.tokens = vec![vacant(0), vacant(1)];
        (old.depot, old.extra_depot) = (None, vec![]);
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(Access::load(path).is_err());
    }

    #[test]
    fn the_device_type_survives_a_restart_without_naming_the_device() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mobil.json");
        let mut access = Access::new(path.clone(), "owner");
        let keys: Vec<String> = (0..4).map(|_| pair(&mut access)).collect();
        for (key, platform) in
            keys.iter()
                .zip([&b"iphone"[..], b"ipad", b"tv", b"Name eines Telefons"])
        {
            access.identify(key.as_bytes(), platform).unwrap();
        }
        let mut access = Access::load(path.clone()).unwrap();
        let names = |a: &Access| [1, 2, 3, 4].map(|n| a.platform(n));
        let known = [Some("iPhone"), Some("iPad"), Some("Apple TV"), None];
        assert_eq!(names(&access), known);
        assert_eq!([0, 5].map(|n| access.platform(n)), [None, None]);
        let file = fs::read_to_string(&path).unwrap();
        assert!(!file.contains("Name"));
        // Ein Abruf ohne Angabe behält den Typ. Ohne Änderung wird nicht
        // gespeichert, sonst schriebe jeder Abruf die Datei.
        fs::remove_file(&path).unwrap();
        access.identify(keys[0].as_bytes(), b"").unwrap();
        access.identify(keys[1].as_bytes(), b"ipad").unwrap();
        assert_eq!(names(&access), known);
        assert!(!path.exists());
        // Ein Typ aus einer späteren Version macht die Datei nicht unlesbar.
        fs::write(&path, file.replace("\"ipad\"", "\"brille\"")).unwrap();
        let access = Access::load(path).unwrap();
        assert_eq!(access.platform(2), None);
        assert_eq!(access.platform(3), Some("Apple TV"));
    }

    #[test]
    fn depot_grants_are_explicit_persistent_and_only_follow_the_selected_devices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mobil.json");
        let mut access = Access::new(path.clone(), "owner");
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
        assert_eq!(access.platform(2), Some("Apple TV"));
        assert_eq!(access.platform(3), None);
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
