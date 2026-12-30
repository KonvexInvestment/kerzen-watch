//! Zustände und Neustarts der Live-Verbindung (Plan S5.1 und S5.3), rein
//! und mit eingesetzter Uhr testbar. Den Thread, der mit der TWS spricht,
//! enthält [`crate::worker`]; er fragt den [`Supervisor`] nach dem nächsten
//! Schritt ([`Supervisor::step`]) und meldet ihm jedes Ergebnis
//! ([`Supervisor::on`]).
//!
//! **Neustart statt Reparatur.** Eine Sitzung ist: verbinden → beim ersten
//! Mal das Instrument auflösen → `stream()` → Snapshot bis `End` → live.
//! Jeder dieser Auslöser beendet die Sitzung und führt zum selben Neustart:
//! - Socket weg oder Lebenszeichen ausgeblieben,
//! - Abo endet ohne eigenen Abbruch (auch mit 162 „abgebrochen“),
//! - Fehler auf dem Abo: 162 außer „keine Daten“, 502, 504, 10182 und jeder
//!   andere Fehler, der das Abo beendet,
//! - Snapshot-Frist abgelaufen,
//! - 1101, oder 1102 nach einem 1100,
//! - eine Datenfarm meldet sich zurück (2104, 2106, 2107, 2108), nachdem
//!   dieselbe Farm gestört war (2103, 2105). Die Farm steht im Text nach
//!   dem letzten Doppelpunkt; eine fremde, schon beim Verbinden gestörte
//!   Farm löst so nicht in jeder Sitzung einen Neustart aus (Gemini S5 R1).
//!
//! Der Neustart wartet 2 s, beim nächsten Mal 5, dann 15, dann je 30 s, und
//! mindestens 15 s seit der letzten Stream-Abfrage (gleiche Abfrage), auch
//! wenn sie scheiterte. Ist eine Sitzung live geworden, beginnt die Folge
//! wieder bei 2 s. Auslöser während der Wartezeit und Meldungen einer
//! beendeten Sitzung fließen in diesen einen Neustart ein.
//!
//! **Lebenszeichen** alle [`HEARTBEAT_EVERY`], gemessen ab dem Senden, das
//! erste ein Intervall nach der Stream-Abfrage. Ein stiller Abriss fällt so
//! auch während des Snapshots binnen 13 s auf; ein schneller Snapshot wird
//! nicht verzögert (Codex S5 R1 und R2). Die Snapshot-Frist von 30 s gilt
//! zusätzlich für eine TWS, die antwortet, aber nicht liefert.
//!
//! Nur Hinweis: 2157 und 2158 (Sec-Def-Farm, die conId steht fest);
//! 2103 und 2105 setzen „veraltet“, bis die Farm zurück ist, 1100 bis 1101
//! oder 1102; „veraltet“ gilt auch schon vor `End`. Die Daten-Hinweise
//! [`DELAYED_CODES`] (keine sekundengenauen Daten) setzen „verzögert“ statt
//! „live“ für den Rest der Sitzung.
//!
//! Kein automatischer Neustart: keine Berechtigung, Kontrakt unbekannt
//! und „keine Daten“; hier muss der Nutzer handeln. „Client-ID belegt“ ist
//! endgültig, solange keine eigene frühere Verbindung die ID halten kann.
//! Das kann sie nach einer zustande gekommenen Verbindung (stiller Abriss)
//! oder einem Versuch ohne Antwort (Frist abgelaufen); dann gibt es neue
//! Versuche mit der Wartefolge (Codex und Gemini S5 R1, Codex R2). Ein
//! abgewiesener Versuch (TWS aus) zählt nicht. Bei 10197 (andere Sitzung aktiv)
//! gibt es alle 60 s einen neuen Versuch.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crate::classify::ErrorClass;

/// Wartezeiten vor dem n-ten Neustart in Folge; danach gilt die letzte.
pub const BACKOFF: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
];
/// Neuer Versuch bei „andere Sitzung aktiv“ (10197).
pub const COMPETING_RETRY: Duration = Duration::from_secs(60);

/// So lange nach dem Ende einer eigenen Verbindung (oder einem Versuch ohne
/// Antwort) kann die TWS die Client-ID noch halten; danach ist „Client-ID
/// belegt“ wieder endgültig (Codex S5 R3). Eine sauber geschlossene
/// Verbindung gibt die TWS sofort frei; eine still abgerissene erst, wenn
/// TCP das Wiederholen aufgibt, je nach System nach einigen bis etwa 15
/// Minuten.
pub const ID_GRACE: Duration = Duration::from_secs(15 * 60);
/// Abstand der Lebenszeichen, gemessen ab dem Senden. Mit der Frist
/// [`crate::ib::HEARTBEAT_DEADLINE`] (5 s) fällt ein stiller Abriss nach
/// höchstens 13 s auf (Beweis 11: „getrennt“ ≤ 15 s). Die 10 s aus dem Plan
/// ließen dafür keine Reserve (Codex und Gemini S5 R1).
/// Ein Neustart nach einem Fehler kommt frühestens so lange nach der
/// letzten Stream-Abfrage (Plan S5: 15 s wie die alte Regel für identische
/// Abfragen). Ein Wechsel aus dem laufenden Stream ist kein Neustart.
pub const RESTART_AFTER_STREAM: Duration = Duration::from_secs(15);

pub const HEARTBEAT_EVERY: Duration = Duration::from_secs(8);
/// Frist für den Snapshot bis `End`.
pub const SNAPSHOT_DEADLINE: Duration = crate::ib::SNAPSHOT_DEADLINE;
/// Längstes Lesen am Stück, damit Befehle und Meldungen dazwischen drankommen.
pub const READ_SLICE: Duration = Duration::from_millis(250);
/// Daten-Hinweise, nach denen die Kerzen nicht sekundengenau sind (`ibapi`
/// `DATA_ADVISORY_CODES` ohne 317, Markttiefe): 2188 „Up-to-the-second
/// historical data requires additional subscription“, 10089, 10090, 10091
/// und 10167 „Displaying delayed market data“.
pub const DELAYED_CODES: [i32; 5] = [2188, 10089, 10090, 10091, 10167];

/// Was das Fenster zeigt (Plan S5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Bis zum ersten `End` einer Sitzung.
    Loading,
    /// Ab `End`, auch wenn der Markt ruhig ist.
    Live,
    /// Ab `End`, aber die TWS meldete verzögerte Daten ([`DELAYED_CODES`]).
    Delayed,
    /// Nach 1100 oder einer gestörten Farm, bis zur Erholung.
    Stale,
    /// Zwischen zwei Sitzungen; neuer Versuch in so vielen Sekunden.
    Disconnected {
        retry_in: u64,
    },
    /// 162 mit „keine Daten“.
    NoData,
    NoPermission,
    /// 10197; neuer Versuch in so vielen Sekunden.
    CompetingSession {
        retry_in: u64,
    },
    UnknownContract,
    /// Beim ersten Versuch: endgültig.
    ClientIdInUse,
    /// Nach einem früheren eigenen Versuch; neuer Versuch in so vielen
    /// Sekunden.
    ClientIdWait {
        retry_in: u64,
    },
}

impl Status {
    /// Text im Fenster.
    pub fn text(&self) -> String {
        match self {
            Status::Loading => "lädt".into(),
            Status::Live => "live".into(),
            Status::Delayed => "verzögert".into(),
            Status::Stale => "veraltet".into(),
            Status::Disconnected { retry_in } => {
                format!("getrennt, neuer Versuch in {retry_in} s")
            }
            Status::NoData => "keine Daten".into(),
            Status::NoPermission => "keine Berechtigung".into(),
            Status::CompetingSession { retry_in } => {
                format!("andere Sitzung aktiv, neuer Versuch in {retry_in} s")
            }
            Status::UnknownContract => "Kontrakt unbekannt".into(),
            Status::ClientIdInUse => "Client-ID belegt".into(),
            Status::ClientIdWait { retry_in } => {
                format!("Client-ID belegt, neuer Versuch in {retry_in} s")
            }
        }
    }

    /// Endgültig: ohne Handeln des Nutzers kommt nichts mehr.
    pub fn is_final(&self) -> bool {
        matches!(
            self,
            Status::NoData | Status::NoPermission | Status::UnknownContract | Status::ClientIdInUse
        )
    }
}

/// Grund eines gescheiterten Schritts, grob nach der Folge für die Sitzung.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    NoData,
    NoPermission,
    UnknownContract,
    ClientIdInUse,
    CompetingSession,
    /// Alle Datenlinien sind belegt (101).
    LineLimit,
    /// Abfrage abgebrochen (162 „abgebrochen“), ohne dass wir es wollten.
    Cancelled,
    /// Verbindungsversuch ohne Antwort binnen Frist: Die TWS kann die
    /// Client-ID schon eingetragen haben.
    Timeout,
    /// Alles andere: Verbindung, Fristen, Pacing, unbekannte Fehler.
    Other,
}

impl Fault {
    /// Folge aus einer Fehlerklasse; `None` (kein TWS-Fehler, etwa Socket
    /// weg oder Frist) ist [`Fault::Other`].
    pub fn of(class: Option<ErrorClass>) -> Fault {
        match class {
            Some(ErrorClass::NoData) => Fault::NoData,
            Some(ErrorClass::Permission) => Fault::NoPermission,
            Some(ErrorClass::Contract) => Fault::UnknownContract,
            Some(ErrorClass::ClientIdInUse) => Fault::ClientIdInUse,
            Some(ErrorClass::CompetingSession) => Fault::CompetingSession,
            Some(ErrorClass::Cancelled) => Fault::Cancelled,
            Some(ErrorClass::LineLimit) => Fault::LineLimit,
            _ => Fault::Other,
        }
    }
}

/// Farm aus dem Text von 2103 bis 2108. Die TWS schreibt sie hinter einen
/// Doppelpunkt („is OK:usfarm.nj“, auch mit Leerzeichen) oder bei
/// 2107/2108 hinter „demand.“ („available upon demand.ushmds“); Punkte im
/// Namen bleiben (Codex S5 R2 und R3).
fn farm_of(text: &str) -> &str {
    let text = text.trim_end();
    let (head, last) = text.rsplit_once(char::is_whitespace).unwrap_or(("", text));
    if let Some((_, farm)) = last.rsplit_once(':') {
        farm
    } else if head.trim_end().ends_with(':') {
        last
    } else {
        last.split_once('.').map_or(last, |(_, farm)| farm)
    }
}

/// Meldung der TWS, global oder auf dem Abo, die es nicht beendet.
///
/// Globale Fehler wie 162 oder 354 ohne Bezug zu einer Abfrage bleiben ein
/// Hinweis: Fehler zur Stream-Abfrage kommen in `ibapi` auf dem Abo als
/// Fehler an (Neustart oder Endzustand), eine globale Meldung lässt sich
/// keiner Abfrage zuordnen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub code: i32,
    /// Farm bei 2103 bis 2108 (siehe [`farm_of`]), sonst leer.
    pub farm: String,
}

impl Notice {
    pub fn new(code: i32, text: &str) -> Notice {
        let farm = if (2103..=2108).contains(&code) {
            farm_of(text)
        } else {
            ""
        };
        Notice {
            code,
            farm: farm.to_string(),
        }
    }
}

/// Ergebnis eines Schritts oder ein Ereignis der Sitzung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Connected,
    ConnectFailed(Fault),
    Resolved,
    ResolveFailed(Fault),
    /// Die Stream-Abfrage ist gesendet.
    StreamStarted,
    /// Die Abfrage wird voll wiederholt, bevor der Snapshot da war: Die
    /// Frist ruht bis zum nächsten [`Self::StreamStarted`], denn bis dahin
    /// wartet der Stream an der Bremse (Codex Leistung R2).
    StreamRedo,
    StreamFailed(Fault),
    /// Teil des Snapshots ist da.
    Historical,
    /// Der Snapshot ist vollständig und geprüft.
    End,
    Update,
    /// Fehler, der das Abo beendet.
    StreamError(Fault),
    /// Das Abo endete ohne Fehler und ohne eigenen Abbruch.
    StreamEnded,
    Notice(Notice),
    HeartbeatOk,
    /// Ohne Antwort in der Frist oder mit Fehler; 10197 wartet 60 s.
    HeartbeatFailed(Fault),
}

/// Nächster Schritt des Threads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Neue Sitzung: verbinden (Nummer schon vergeben, [`Supervisor::session`]).
    Connect,
    /// Instrument auflösen (nur in der ersten Sitzung, die so weit kommt).
    Resolve,
    /// Stream abfragen.
    Stream,
    /// Abo und Meldungen lesen, höchstens bis `until`.
    Read { until: Instant },
    /// Lebenszeichen senden und auf die Antwort warten.
    Heartbeat,
    /// Nichts zu tun bis `until` (Wartezeit vor dem Neustart).
    Wait { until: Instant },
    /// Endgültiger Zustand; nur noch auf Befehle warten.
    Idle,
}

/// Grund der Wartezeit vor dem Neustart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    Backoff,
    Competing,
    ClientId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Sitzung ist angelegt, Verbindung noch nicht versucht.
    Connect,
    Connecting,
    Resolve,
    Stream,
    Streaming {
        started: Instant,
        end: bool,
    },
    /// Wie `Streaming` vor dem Snapshot, aber ohne Frist: Die Abfrage
    /// wird wiederholt ([`Input::StreamRedo`]).
    Resending,
    Waiting {
        until: Instant,
        why: Why,
    },
    Final(Status),
}

/// Zustand der Live-Verbindung.
#[derive(Debug, Clone)]
pub struct Supervisor {
    phase: Phase,
    session: u64,
    /// Neustarts in Folge, ohne dass eine Sitzung live wurde.
    failures: usize,
    last_stream: Option<Instant>,
    next_heartbeat: Option<Instant>,
    resolved: bool,
    /// Gestörte Farmen der Sitzung.
    broken_farms: BTreeSet<String>,
    lost: bool,
    delayed: bool,
    /// Die Sitzung hat eine Verbindung (nach `Connected`).
    connected: bool,
    /// Bis dann kann eine eigene frühere Verbindung die Client-ID halten.
    id_held_until: Option<Instant>,
    /// Die Sitzung muss abgebaut werden (Abo abbrechen, trennen).
    teardown: bool,
    restarts: u64,
}

impl Supervisor {
    /// Beginnt mit Sitzung 1.
    pub fn new() -> Supervisor {
        Supervisor {
            phase: Phase::Connect,
            session: 1,
            failures: 0,
            last_stream: None,
            next_heartbeat: None,
            resolved: false,
            broken_farms: BTreeSet::new(),
            lost: false,
            delayed: false,
            connected: false,
            id_held_until: None,
            teardown: false,
            restarts: 0,
        }
    }

    /// Nummer der aktuellen Sitzung. Sie wächst mit jedem Neustart, und
    /// zwar in [`Self::step`]: Wer sie für das Ergebnis eines Schritts
    /// braucht, liest sie nach `step` (Codex und Gemini S5 R1).
    pub fn session(&self) -> u64 {
        self.session
    }

    /// Zahl der Neustarts bisher.
    pub fn restarts(&self) -> u64 {
        self.restarts
    }

    /// `true`, wenn die laufende Sitzung abgebaut werden muss; setzt die
    /// Marke zurück.
    pub fn take_teardown(&mut self) -> bool {
        std::mem::take(&mut self.teardown)
    }

    /// `true`, solange ein verlangter Abbau aussteht.
    pub fn teardown_pending(&self) -> bool {
        self.teardown
    }

    /// Anzeige zum Zeitpunkt `now`.
    pub fn status(&self, now: Instant) -> Status {
        let secs =
            |until: Instant| until.saturating_duration_since(now).as_secs_f64().ceil() as u64;
        match self.phase {
            Phase::Final(s) => s,
            Phase::Waiting { until, why } => {
                let retry_in = secs(until);
                match why {
                    Why::Backoff => Status::Disconnected { retry_in },
                    Why::Competing => Status::CompetingSession { retry_in },
                    Why::ClientId => Status::ClientIdWait { retry_in },
                }
            }
            Phase::Streaming { .. } | Phase::Resending
                if self.lost || !self.broken_farms.is_empty() =>
            {
                Status::Stale
            }
            Phase::Streaming { end: true, .. } if self.delayed => Status::Delayed,
            Phase::Streaming { end: true, .. } => Status::Live,
            _ => Status::Loading,
        }
    }

    /// Nächster Schritt zum Zeitpunkt `now`. Prüft dabei die Fristen
    /// (Snapshot, Lebenszeichen) und das Ende der Wartezeit; nach der
    /// Wartezeit beginnt hier die neue Sitzung.
    pub fn step(&mut self, now: Instant) -> Step {
        match self.phase {
            Phase::Connect => {
                self.phase = Phase::Connecting;
                Step::Connect
            }
            // Der Thread meldet das Ergebnis; bis dahin nichts Neues.
            Phase::Connecting => Step::Connect,
            Phase::Resolve => Step::Resolve,
            Phase::Stream => Step::Stream,
            Phase::Streaming { started, end } => {
                if !end && now >= started + SNAPSHOT_DEADLINE {
                    self.restart(now, Why::Backoff);
                    return self.step(now);
                }
                if self.next_heartbeat.is_some_and(|t| now >= t) {
                    self.next_heartbeat = Some(now + HEARTBEAT_EVERY);
                    return Step::Heartbeat;
                }
                let mut until = now + READ_SLICE;
                if let Some(t) = self.next_heartbeat {
                    until = until.min(t);
                }
                if !end {
                    until = until.min(started + SNAPSHOT_DEADLINE);
                }
                Step::Read { until }
            }
            Phase::Resending => {
                if self.next_heartbeat.is_some_and(|t| now >= t) {
                    self.next_heartbeat = Some(now + HEARTBEAT_EVERY);
                    return Step::Heartbeat;
                }
                let mut until = now + READ_SLICE;
                if let Some(t) = self.next_heartbeat {
                    until = until.min(t);
                }
                Step::Read { until }
            }
            Phase::Waiting { until, .. } if now >= until => {
                self.session += 1;
                self.broken_farms.clear();
                self.lost = false;
                self.delayed = false;
                self.next_heartbeat = None;
                self.phase = Phase::Connecting;
                Step::Connect
            }
            Phase::Waiting { until, .. } => Step::Wait { until },
            Phase::Final(_) => Step::Idle,
        }
    }

    /// Ergebnis oder Ereignis der Sitzung `session` zum Zeitpunkt `now`.
    /// Eingaben einer älteren Sitzung und Eingaben während der Wartezeit
    /// oder nach einem endgültigen Zustand bewirken nichts.
    pub fn on(&mut self, session: u64, input: Input, now: Instant) {
        if session != self.session || matches!(self.phase, Phase::Waiting { .. } | Phase::Final(_))
        {
            return;
        }
        match input {
            Input::Connected => {
                self.connected = true;
                self.phase = if self.resolved {
                    Phase::Stream
                } else {
                    Phase::Resolve
                };
            }
            Input::Resolved => {
                self.resolved = true;
                self.phase = Phase::Stream;
            }
            Input::StreamStarted => {
                self.last_stream = Some(now);
                self.next_heartbeat = Some(now + HEARTBEAT_EVERY);
                self.phase = Phase::Streaming {
                    started: now,
                    end: false,
                };
            }
            Input::StreamRedo => {
                if let Phase::Streaming { end: false, .. } = self.phase {
                    self.phase = Phase::Resending;
                    // „Verzögert“ gilt je Abfrage; die neue meldet es selbst
                    // wieder. Erst hier, nicht beim Senden: Eine Meldung ohne
                    // Abfrage-Bezug kann vor „gesendet“ gelesen werden (Codex
                    // und Gemini Leistung R2, R3).
                    self.delayed = false;
                }
            }
            Input::StreamFailed(f) => {
                // Die Abfrage kann schon gesendet sein (Bremse in `Session`).
                self.last_stream = Some(now);
                self.fault(f, now);
            }
            Input::ConnectFailed(f) => {
                if f == Fault::Timeout {
                    self.id_held_until = Some(now + ID_GRACE);
                }
                self.fault(f, now)
            }
            Input::ResolveFailed(f) | Input::StreamError(f) => self.fault(f, now),
            Input::Historical | Input::Update | Input::HeartbeatOk => {}
            Input::End => {
                if let Phase::Streaming {
                    started,
                    end: false,
                } = self.phase
                {
                    self.phase = Phase::Streaming { started, end: true };
                    self.failures = 0;
                    // Der Takt läuft ab der Stream-Abfrage bzw. dem letzten
                    // Senden weiter (Codex S5 R3).
                    self.next_heartbeat.get_or_insert(now + HEARTBEAT_EVERY);
                }
            }
            Input::StreamEnded => self.restart(now, Why::Backoff),
            Input::HeartbeatFailed(f) => {
                let why = if f == Fault::CompetingSession {
                    Why::Competing
                } else {
                    Why::Backoff
                };
                self.restart(now, why);
            }
            Input::Notice(n) => self.notice(n, now),
        }
    }

    fn notice(&mut self, n: Notice, now: Instant) {
        match n.code {
            1100 => self.lost = true,
            1101 => self.restart(now, Why::Backoff),
            1102 if self.lost => self.restart(now, Why::Backoff),
            1102 => {}
            2103 | 2105 => {
                self.broken_farms.insert(n.farm);
            }
            2104 | 2106 | 2107 | 2108 => {
                if self.broken_farms.remove(&n.farm) {
                    self.restart(now, Why::Backoff);
                }
            }
            502 | 504 | 10182 => self.restart(now, Why::Backoff),
            10197 => self.restart(now, Why::Competing),
            code if DELAYED_CODES.contains(&code) => self.delayed = true,
            // 2157/2158 (Sec-Def-Farm) und alles andere: nur Hinweis.
            _ => {}
        }
    }

    fn fault(&mut self, fault: Fault, now: Instant) {
        let final_status = match fault {
            Fault::NoData => Status::NoData,
            Fault::NoPermission => Status::NoPermission,
            Fault::UnknownContract => Status::UnknownContract,
            Fault::ClientIdInUse if self.id_held_until.is_some_and(|t| now < t) => {
                return self.restart(now, Why::ClientId);
            }
            Fault::ClientIdInUse => Status::ClientIdInUse,
            Fault::CompetingSession => return self.restart(now, Why::Competing),
            Fault::LineLimit | Fault::Cancelled | Fault::Timeout | Fault::Other => {
                return self.restart(now, Why::Backoff);
            }
        };
        // Die Frist für die eigene Client-ID beginnt mit dem Abbau
        // (Codex Alltag R1).
        if std::mem::take(&mut self.connected) {
            self.id_held_until = Some(now + ID_GRACE);
        }
        self.teardown = true;
        self.phase = Phase::Final(final_status);
    }

    /// Anderes Symbol oder andere Kerzengröße im selben Fenster. Der
    /// Aufrufer bricht das laufende Abo ab; die Verbindung bleibt.
    /// - Verbunden (Auflösen, Stream, live): neue Sitzung, die gleich
    ///   auflöst bzw. bei gleichem Instrument (`keep_instrument`) gleich den
    ///   Stream anfragt.
    /// - Wartezeit vor einem Neustart: Die nächste Sitzung nimmt die neue
    ///   Anfrage; die Wartezeit bleibt.
    /// - Endzustand (etwa „Kontrakt unbekannt“ nach einem Tippfehler): Die
    ///   Verbindung ist abgebaut, die neue Sitzung verbindet neu. Antwortet
    ///   die TWS dann, die Client-ID sei belegt, kann das die eigene
    ///   Verbindung sein, solange [`ID_GRACE`] ab dem Abbau läuft.
    pub fn switch(&mut self, keep_instrument: bool) {
        if !keep_instrument {
            self.resolved = false;
        }
        self.failures = 0;
        self.delayed = false;
        match self.phase {
            Phase::Connect | Phase::Connecting | Phase::Waiting { .. } => {}
            Phase::Resolve | Phase::Stream | Phase::Streaming { .. } | Phase::Resending => {
                self.session += 1;
                self.next_heartbeat = None;
                self.phase = if self.resolved {
                    Phase::Stream
                } else {
                    Phase::Resolve
                };
            }
            Phase::Final(_) => {
                self.session += 1;
                self.next_heartbeat = None;
                self.broken_farms.clear();
                self.lost = false;
                self.phase = Phase::Connect;
            }
        }
    }

    /// Eine eigene frühere Verbindung kann die Client-ID bis `until` noch
    /// halten, auch wenn dieser Chart sie nicht selbst aufgebaut hat
    /// (mehrere Charts an einer Verbindung, [`crate::hub::Hub`]).
    pub fn hold_id(&mut self, until: Instant) {
        self.id_held_until = Some(self.id_held_until.map_or(until, |t| t.max(until)));
    }

    /// Beendet die Sitzung und wartet auf den Neustart.
    fn restart(&mut self, now: Instant, why: Why) {
        if matches!(self.phase, Phase::Waiting { .. } | Phase::Final(_)) {
            return;
        }
        if std::mem::take(&mut self.connected) {
            self.id_held_until = Some(now + ID_GRACE);
        }
        let mut until = if why == Why::Competing {
            now + COMPETING_RETRY
        } else {
            now + BACKOFF[self.failures.min(BACKOFF.len() - 1)]
        };
        if let Some(t) = self.last_stream {
            until = until.max(t + RESTART_AFTER_STREAM);
        }
        self.failures += 1;
        self.restarts += 1;
        self.teardown = true;
        self.phase = Phase::Waiting { until, why };
    }
}

impl Default for Supervisor {
    fn default() -> Self {
        Supervisor::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    /// Meldung ohne Farm.
    fn n(code: i32) -> Input {
        Input::Notice(Notice::new(code, ""))
    }

    /// Farm-Meldung mit Text wie von der TWS.
    fn farm(code: i32, name: &str) -> Input {
        Input::Notice(Notice::new(
            code,
            &format!("Market data farm connection:{name}"),
        ))
    }

    /// Supervisor bis „live“: verbunden, aufgelöst, Stream, End.
    fn live_at(t0: Instant) -> Supervisor {
        let mut s = Supervisor::new();
        assert_eq!(s.step(t0), Step::Connect);
        s.on(1, Input::Connected, t0);
        assert_eq!(s.step(t0), Step::Resolve);
        s.on(1, Input::Resolved, t0);
        assert_eq!(s.step(t0), Step::Stream);
        s.on(1, Input::StreamStarted, t0);
        assert_eq!(s.status(t0), Status::Loading);
        s.on(1, Input::Historical, t0);
        s.on(1, Input::End, t0 + secs(1.0));
        assert_eq!(s.status(t0 + secs(1.0)), Status::Live);
        s
    }

    /// Prüft, dass genau ein Neustart läuft: Abbau verlangt, Wartezeit
    /// `wait` ab `at`, danach Sitzung `session + 1` mit Verbindung ohne
    /// erneutes Auflösen.
    fn assert_restart(s: &mut Supervisor, at: Instant, wait: f64, restarts: u64) {
        assert!(s.take_teardown(), "Abbau verlangt");
        assert!(!s.take_teardown());
        assert_eq!(s.restarts(), restarts);
        let session = s.session();
        assert_eq!(
            s.status(at),
            Status::Disconnected {
                retry_in: wait.ceil() as u64
            }
        );
        assert_eq!(
            s.step(at + secs(wait - 0.01)),
            Step::Wait {
                until: at + secs(wait)
            }
        );
        assert_eq!(s.step(at + secs(wait)), Step::Connect);
        assert_eq!(s.session(), session + 1);
        s.on(session + 1, Input::Connected, at + secs(wait));
        assert_eq!(s.step(at + secs(wait)), Step::Stream);
    }

    #[test]
    fn a_session_reaches_live_and_reads_with_heartbeats() {
        let t0 = Instant::now();
        // Stream-Abfrage bei 0 s, `End` bei 1 s: erstes Lebenszeichen bei
        // 8 s; `End` verschiebt den Takt nicht (Codex S5 R3).
        let mut s = live_at(t0);
        assert_eq!(
            s.step(t0 + secs(2.0)),
            Step::Read {
                until: t0 + secs(2.25)
            }
        );
        // Das Lesen endet am Lebenszeichen.
        assert_eq!(
            s.step(t0 + secs(7.9)),
            Step::Read {
                until: t0 + secs(8.0)
            }
        );
        assert_eq!(s.step(t0 + secs(8.0)), Step::Heartbeat);
        // Das nächste gilt ab dem Senden, auch wenn die Antwort dauert.
        s.on(1, Input::HeartbeatOk, t0 + secs(11.0));
        assert_eq!(
            s.step(t0 + secs(15.9)),
            Step::Read {
                until: t0 + secs(16.0)
            }
        );
        assert_eq!(s.step(t0 + secs(16.0)), Step::Heartbeat);
        assert!(!s.take_teardown());
        assert_eq!(s.restarts(), 0);
    }

    #[test]
    fn the_first_heartbeat_comes_one_interval_after_the_stream_request() {
        // Codex S5 R1: Ein Lebenszeichen darf ein schnelles `End` nicht
        // verdrängen. Codex R2: Ein stiller Abriss während des Snapshots
        // muss trotzdem binnen 15 s auffallen.
        let t0 = Instant::now();
        let mut s = Supervisor::new();
        s.step(t0);
        s.on(1, Input::Connected, t0);
        s.on(1, Input::Resolved, t0);
        s.on(1, Input::StreamStarted, t0 + secs(1.0));
        assert!(matches!(s.step(t0 + secs(5.0)), Step::Read { .. }));
        assert_eq!(
            s.step(t0 + secs(8.0)),
            Step::Read {
                until: t0 + secs(8.25)
            }
        );
        assert_eq!(s.step(t0 + secs(9.0)), Step::Heartbeat);
        // Ohne Antwort: nach höchstens 5 s getrennt, also bei 14 s.
        s.on(1, Input::HeartbeatFailed(Fault::Timeout), t0 + secs(14.0));
        assert_eq!(
            s.status(t0 + secs(14.0)),
            Status::Disconnected { retry_in: 2 }
        );
        // `End` kurz vor dem Lebenszeichen verschiebt es nicht (Codex S5
        // R3: sonst bis zu 16 s ohne Lebenszeichen).
        let mut s = Supervisor::new();
        s.step(t0);
        s.on(1, Input::Connected, t0);
        s.on(1, Input::Resolved, t0);
        s.on(1, Input::StreamStarted, t0);
        s.on(1, Input::End, t0 + secs(7.9));
        assert!(matches!(s.step(t0 + secs(7.95)), Step::Read { .. }));
        assert_eq!(s.step(t0 + secs(8.0)), Step::Heartbeat);
    }

    #[test]
    fn the_deadline_rests_while_the_request_is_repeated() {
        // Codex Leistung R2: Lehnt die TWS die kurze Abfrage ab, wartet der
        // Stream für die volle an der Bremse; die Frist beginnt neu, wenn
        // sie gesendet ist.
        let t0 = Instant::now();
        let mut s = Supervisor::new();
        s.step(t0);
        s.on(1, Input::Connected, t0);
        s.on(1, Input::Resolved, t0);
        s.on(1, Input::StreamStarted, t0);
        s.on(1, Input::StreamRedo, t0 + secs(20.0));
        assert_eq!(s.status(t0 + secs(20.0)), Status::Loading);
        for t in [8.0, 16.0] {
            assert_eq!(s.step(t0 + secs(t)), Step::Heartbeat, "{t}");
            s.on(1, Input::HeartbeatOk, t0 + secs(t));
        }
        for t in [24.0, 32.0, 40.0] {
            assert_eq!(s.step(t0 + secs(t)), Step::Heartbeat, "{t}");
            s.on(1, Input::HeartbeatOk, t0 + secs(t));
            assert!(matches!(s.step(t0 + secs(t + 0.1)), Step::Read { .. }));
        }
        assert!(!s.take_teardown(), "keine Frist beim Warten");
        s.on(1, Input::StreamStarted, t0 + secs(45.0));
        // Jetzt läuft die Frist wieder, ab 45 s.
        let mut again = s.clone();
        for t in [53.0, 61.0, 69.0] {
            assert_eq!(again.step(t0 + secs(t)), Step::Heartbeat, "{t}");
            again.on(1, Input::HeartbeatOk, t0 + secs(t));
        }
        assert_eq!(
            again.step(t0 + secs(74.9)),
            Step::Read {
                until: t0 + secs(75.0)
            }
        );
        again.step(t0 + secs(75.0));
        assert!(again.take_teardown(), "Frist ab dem zweiten Senden");
        s.on(1, Input::End, t0 + secs(50.0));
        assert_eq!(s.status(t0 + secs(50.0)), Status::Live);
        // Nach dem Snapshot ändert eine späte Wiederholung nichts.
        s.on(1, Input::StreamRedo, t0 + secs(51.0));
        assert_eq!(s.status(t0 + secs(51.0)), Status::Live);
    }

    #[test]
    fn reading_before_end_stops_at_the_snapshot_deadline() {
        let t0 = Instant::now();
        let mut s = Supervisor::new();
        s.step(t0);
        s.on(1, Input::Connected, t0);
        s.on(1, Input::Resolved, t0);
        s.on(1, Input::StreamStarted, t0 + secs(25.0));
        // Beantwortete Lebenszeichen bei 33, 41 und 49 s.
        for t in [33.0, 41.0, 49.0] {
            assert_eq!(s.step(t0 + secs(t)), Step::Heartbeat, "{t}");
            s.on(1, Input::HeartbeatOk, t0 + secs(t));
        }
        assert_eq!(
            s.step(t0 + secs(54.9)),
            Step::Read {
                until: t0 + secs(55.0)
            }
        );
    }

    #[test]
    fn every_trigger_alone_restarts_once() {
        let triggers: Vec<(&str, Input)> = vec![
            ("Socket weg", Input::StreamError(Fault::Other)),
            ("Lebenszeichen", Input::HeartbeatFailed(Fault::Other)),
            ("Abo endet", Input::StreamEnded),
            ("162 abgebrochen", Input::StreamError(Fault::Cancelled)),
            (
                "162 Pacing",
                Input::StreamError(Fault::of(Some(ErrorClass::Pacing))),
            ),
            (
                "162 sonst",
                Input::StreamError(Fault::of(Some(ErrorClass::HmdsOther))),
            ),
            (
                "502",
                Input::StreamError(Fault::of(Some(ErrorClass::Connection))),
            ),
            ("502 global", n(502)),
            ("504 global", n(504)),
            ("10182 global", n(10182)),
            ("1101", n(1101)),
        ];
        for (name, trigger) in triggers {
            let t0 = Instant::now();
            let mut s = live_at(t0);
            let at = t0 + secs(20.0);
            s.on(1, trigger.clone(), at);
            // Letzte Stream-Abfrage bei t0, 15 s vorbei: Wartezeit 2 s.
            assert!(s.take_teardown(), "{name}");
            assert_eq!(s.restarts(), 1, "{name}");
            assert_eq!(s.status(at), Status::Disconnected { retry_in: 2 }, "{name}");
        }
    }

    #[test]
    fn missing_snapshot_end_restarts_at_the_deadline() {
        let t0 = Instant::now();
        let mut s = Supervisor::new();
        s.step(t0);
        s.on(1, Input::Connected, t0);
        s.on(1, Input::Resolved, t0);
        s.on(1, Input::StreamStarted, t0);
        // Die TWS antwortet auf die Lebenszeichen, liefert aber kein `End`.
        for t in [8.0, 16.0, 24.0] {
            assert_eq!(s.step(t0 + secs(t)), Step::Heartbeat, "{t}");
            s.on(1, Input::HeartbeatOk, t0 + secs(t));
        }
        assert!(matches!(s.step(t0 + secs(29.9)), Step::Read { .. }));
        // Frist 30 s: Neustart, wegen der Stream-Abfrage bei t0 bis 30 + 2 s.
        assert_eq!(
            s.step(t0 + secs(30.0)),
            Step::Wait {
                until: t0 + secs(32.0)
            }
        );
        assert_restart(&mut s, t0 + secs(30.0), 2.0, 1);
    }

    #[test]
    fn lost_connection_1100_then_1102_restarts() {
        let t0 = Instant::now();
        let mut s = live_at(t0);
        let at = t0 + secs(20.0);
        s.on(1, n(1100), at);
        assert_eq!(s.status(at), Status::Stale);
        assert!(!s.take_teardown());
        s.on(1, n(1102), at + secs(3.0));
        assert_restart(&mut s, at + secs(3.0), 2.0, 1);
    }

    #[test]
    fn a_1102_without_1100_is_only_a_hint() {
        let t0 = Instant::now();
        let mut s = live_at(t0);
        s.on(1, n(1102), t0 + secs(20.0));
        assert!(!s.take_teardown());
        assert_eq!(s.status(t0 + secs(20.0)), Status::Live);
    }

    #[test]
    fn a_broken_farm_is_stale_until_it_returns_then_restarts() {
        // Jede Störung einzeln mit jeder Erholung (Gemini S5 R1).
        for broken in [2103, 2105] {
            for back in [2104, 2106, 2107, 2108] {
                let t0 = Instant::now();
                let mut s = live_at(t0);
                let at = t0 + secs(20.0);
                s.on(1, farm(broken, "usfarm"), at);
                assert_eq!(s.status(at), Status::Stale, "{broken}/{back}");
                assert!(!s.take_teardown());
                // Eine andere Farm meldet sich: nichts.
                s.on(1, farm(back, "eufarm"), at + secs(0.5));
                assert!(!s.take_teardown(), "{broken}/{back}");
                s.on(1, farm(back, "usfarm"), at + secs(1.0));
                assert_restart(&mut s, at + secs(1.0), 2.0, 1);
                // In der neuen Sitzung ist die Farm wieder in Ordnung.
                s.on(2, Input::StreamStarted, at + secs(3.0));
                s.on(2, Input::End, at + secs(4.0));
                assert_eq!(s.status(at + secs(4.0)), Status::Live);
            }
        }
    }

    #[test]
    fn an_inactive_farm_after_an_outage_restarts() {
        // 2105 mit Doppelpunkt, 2107 mit „demand.“: dieselbe Farm.
        let t0 = Instant::now();
        let mut s = live_at(t0);
        s.on(
            1,
            Input::Notice(Notice::new(
                2105,
                "HMDS data farm connection is broken:ushmds",
            )),
            t0 + secs(20.0),
        );
        assert_eq!(s.status(t0 + secs(20.0)), Status::Stale);
        s.on(
            1,
            Input::Notice(Notice::new(
                2107,
                "HMDS data farm connection is inactive but should be available upon demand.ushmds",
            )),
            t0 + secs(25.0),
        );
        assert_restart(&mut s, t0 + secs(25.0), 2.0, 1);
    }

    #[test]
    fn a_farm_broken_at_connect_does_not_restart_each_session() {
        // Gemini S5 R1: Beim Verbinden meldet die TWS alle Farmen; ist eine
        // fremde gestört und eine andere in Ordnung, gibt es keinen Neustart.
        let t0 = Instant::now();
        let mut s = Supervisor::new();
        s.step(t0);
        s.on(1, Input::Connected, t0);
        s.on(1, Input::Resolved, t0);
        s.on(1, Input::StreamStarted, t0);
        s.on(1, farm(2103, "hfarm"), t0);
        s.on(1, farm(2104, "usfarm"), t0);
        s.on(1, farm(2106, "ushmds"), t0);
        s.on(1, Input::End, t0 + secs(1.0));
        assert!(!s.take_teardown());
        assert_eq!(s.status(t0 + secs(1.0)), Status::Stale);
        // Kommt die gestörte Farm zurück, einmal neu.
        s.on(1, farm(2104, "hfarm"), t0 + secs(30.0));
        assert_restart(&mut s, t0 + secs(30.0), 2.0, 1);
    }

    #[test]
    fn a_known_outage_shows_stale_before_end_too() {
        // Codex S5 R1: 1100 oder eine gestörte Farm während des Snapshots.
        for input in [n(1100), farm(2105, "ushmds")] {
            let t0 = Instant::now();
            let mut s = Supervisor::new();
            s.step(t0);
            s.on(1, Input::Connected, t0);
            s.on(1, Input::Resolved, t0);
            s.on(1, Input::StreamStarted, t0);
            assert_eq!(s.status(t0), Status::Loading);
            s.on(1, input.clone(), t0 + secs(1.0));
            assert_eq!(s.status(t0 + secs(1.0)), Status::Stale, "{input:?}");
        }
    }

    #[test]
    fn delayed_data_is_not_live() {
        for code in DELAYED_CODES {
            let t0 = Instant::now();
            let mut s = Supervisor::new();
            s.step(t0);
            s.on(1, Input::Connected, t0);
            s.on(1, Input::Resolved, t0);
            s.on(1, Input::StreamStarted, t0);
            s.on(1, n(code), t0);
            assert_eq!(s.status(t0), Status::Loading);
            s.on(1, Input::End, t0 + secs(1.0));
            assert_eq!(s.status(t0 + secs(1.0)), Status::Delayed, "{code}");
            assert_eq!(Status::Delayed.text(), "verzögert");
            assert!(!s.take_teardown());
            // Eine neue Sitzung beginnt wieder ohne den Hinweis.
            s.on(1, Input::StreamEnded, t0 + secs(20.0));
            assert_restart(&mut s, t0 + secs(20.0), 2.0, 1);
            s.on(2, Input::StreamStarted, t0 + secs(22.0));
            s.on(2, Input::End, t0 + secs(23.0));
            assert_eq!(s.status(t0 + secs(23.0)), Status::Live);
            // Wiederholt der Stream die Abfrage, gilt ihr eigener Hinweis
            // (Codex und Gemini Leistung R2).
            let mut s = Supervisor::new();
            s.step(t0);
            s.on(1, Input::Connected, t0);
            s.on(1, Input::Resolved, t0);
            s.on(1, Input::StreamStarted, t0);
            s.on(1, n(code), t0);
            s.on(1, Input::StreamRedo, t0 + secs(1.0));
            s.on(1, Input::StreamStarted, t0 + secs(3.0));
            s.on(1, Input::End, t0 + secs(4.0));
            assert_eq!(s.status(t0 + secs(4.0)), Status::Live, "{code}");
            // Codex Leistung R3: Ein Hinweis vor „gesendet“ (ohne
            // Abfrage-Bezug gelesen) bleibt.
            let mut s = Supervisor::new();
            s.step(t0);
            s.on(1, Input::Connected, t0);
            s.on(1, Input::Resolved, t0);
            s.on(1, n(code), t0);
            s.on(1, Input::StreamStarted, t0 + secs(1.0));
            s.on(1, Input::End, t0 + secs(2.0));
            assert_eq!(s.status(t0 + secs(2.0)), Status::Delayed, "{code}");
        }
    }

    #[test]
    fn farm_ok_without_a_broken_farm_and_secdef_notices_are_hints() {
        let t0 = Instant::now();
        let mut s = live_at(t0);
        for code in [2104, 2106, 2107, 2108, 2157, 2158, 2119, 399, 162, 354] {
            s.on(1, farm(code, "usfarm"), t0 + secs(20.0));
            s.on(1, n(code), t0 + secs(20.0));
        }
        assert!(!s.take_teardown());
        assert_eq!(s.status(t0 + secs(20.0)), Status::Live);
    }

    #[test]
    fn farm_names_come_from_the_text() {
        assert_eq!(
            Notice::new(2104, "Market data farm connection is OK:usfarm").farm,
            "usfarm"
        );
        assert_eq!(
            Notice::new(2105, "HMDS data farm connection is broken: euhmds ").farm,
            "euhmds"
        );
        // Wortlaut aus echten Mitschnitten und, für 2107/2108, aus Protokollen
        // der TWS (Codex S5 R2).
        assert_eq!(
            Notice::new(2104, "Market data farm connection is OK:usfarm.nj").farm,
            "usfarm.nj"
        );
        assert_eq!(
            Notice::new(
                2107,
                "HMDS data farm connection is inactive but should be available upon demand.ushmds"
            )
            .farm,
            "ushmds"
        );
        assert_eq!(
            Notice::new(
                2108,
                "Market data farm connection is inactive but should be available upon demand.usfarm.nj"
            )
            .farm,
            "usfarm.nj"
        );
        assert_eq!(
            Notice::new(2103, "Market data farm connection is broken:usfarm").farm,
            "usfarm"
        );
        assert_eq!(Notice::new(2103, "").farm, "");
        assert_eq!(Notice::new(1100, "a:b").farm, "");
        // Mit Leerzeichen nach dem Doppelpunkt bleibt der ganze Name, damit
        // die Erholung „OK:usfarm.nj“ dieselbe Farm trifft (Codex S5 R3).
        assert_eq!(
            Notice::new(2103, "Market data farm connection is broken: usfarm.nj").farm,
            "usfarm.nj"
        );
    }

    #[test]
    fn several_triggers_of_one_outage_give_one_restart() {
        let t0 = Instant::now();
        let mut s = live_at(t0);
        let at = t0 + secs(20.0);
        s.on(1, n(1100), at);
        s.on(1, Input::StreamError(Fault::Other), at + secs(0.1));
        s.on(1, Input::HeartbeatFailed(Fault::Other), at + secs(0.2));
        s.on(1, Input::StreamEnded, at + secs(0.3));
        s.on(1, n(1101), at + secs(0.4));
        // Wartezeit von der ersten Störung an gerechnet.
        assert_restart(&mut s, at + secs(0.1), 2.0, 1);
    }

    #[test]
    fn inputs_of_an_old_session_are_dropped() {
        let t0 = Instant::now();
        let mut s = live_at(t0);
        s.on(1, Input::StreamEnded, t0 + secs(20.0));
        assert_restart(&mut s, t0 + secs(20.0), 2.0, 1);
        // Sitzung 2 verbindet; späte Meldungen von Sitzung 1 zählen nicht.
        s.on(1, Input::HeartbeatFailed(Fault::Other), t0 + secs(22.5));
        s.on(1, n(1101), t0 + secs(22.5));
        assert!(!s.take_teardown());
        assert_eq!(s.restarts(), 1);
        assert_eq!(s.step(t0 + secs(22.5)), Step::Stream);
    }

    #[test]
    fn waits_grow_2_5_15_30_and_reset_after_live() {
        let t0 = Instant::now();
        let mut s = Supervisor::new();
        let mut at = t0;
        assert_eq!(s.step(at), Step::Connect);
        // Die Verbindung scheitert jedes Mal; eine Stream-Abfrage gab es nie.
        for wait in [2.0, 5.0, 15.0, 30.0, 30.0] {
            s.on(s.session(), Input::ConnectFailed(Fault::Other), at);
            assert!(s.take_teardown());
            assert_eq!(
                s.step(at),
                Step::Wait {
                    until: at + secs(wait)
                }
            );
            at += secs(wait);
            assert_eq!(s.step(at), Step::Connect);
        }
        assert_eq!((s.restarts(), s.session()), (5, 6));
        // Live setzt die Folge zurück.
        let n = s.session();
        s.on(n, Input::Connected, at);
        s.on(n, Input::Resolved, at);
        s.on(n, Input::StreamStarted, at);
        s.on(n, Input::End, at + secs(1.0));
        s.on(n, Input::StreamEnded, at + secs(20.0));
        assert_restart(&mut s, at + secs(20.0), 2.0, 6);
    }

    #[test]
    fn a_restart_waits_15_s_after_the_last_stream_request() {
        let t0 = Instant::now();
        let mut s = live_at(t0);
        // Abbruch 3 s nach der Stream-Abfrage: 2 s reichen nicht, 15 s ab t0.
        s.on(1, Input::StreamEnded, t0 + secs(3.0));
        assert!(s.take_teardown());
        assert_eq!(
            s.step(t0 + secs(3.0)),
            Step::Wait {
                until: t0 + secs(15.0)
            }
        );
        assert_eq!(
            s.status(t0 + secs(3.0)),
            Status::Disconnected { retry_in: 12 }
        );
        assert_eq!(s.step(t0 + secs(15.0)), Step::Connect);
    }

    #[test]
    fn final_states_do_not_restart() {
        let cases = [
            (Input::StreamError(Fault::NoData), Status::NoData),
            (
                Input::StreamError(Fault::NoPermission),
                Status::NoPermission,
            ),
            (
                Input::ResolveFailed(Fault::UnknownContract),
                Status::UnknownContract,
            ),
            (
                Input::ResolveFailed(Fault::NoPermission),
                Status::NoPermission,
            ),
            (
                Input::ConnectFailed(Fault::ClientIdInUse),
                Status::ClientIdInUse,
            ),
            (
                Input::StreamFailed(Fault::UnknownContract),
                Status::UnknownContract,
            ),
        ];
        for (input, status) in cases {
            let t0 = Instant::now();
            let mut s = Supervisor::new();
            s.step(t0);
            if !matches!(input, Input::ConnectFailed(_)) {
                s.on(1, Input::Connected, t0);
            }
            if matches!(input, Input::StreamError(_) | Input::StreamFailed(_)) {
                s.on(1, Input::Resolved, t0);
                s.on(1, Input::StreamStarted, t0);
            }
            s.on(1, input.clone(), t0 + secs(1.0));
            assert!(s.take_teardown(), "{input:?}");
            assert_eq!(s.status(t0 + secs(100.0)), status, "{input:?}");
            assert!(status.is_final());
            assert_eq!(s.step(t0 + secs(100.0)), Step::Idle);
            // Weitere Ereignisse ändern nichts.
            s.on(1, n(1101), t0 + secs(101.0));
            assert_eq!(s.restarts(), 0);
            assert!(!s.take_teardown());
        }
    }

    #[test]
    fn client_id_in_use_after_an_own_attempt_retries() {
        // Codex und Gemini S5 R1: Nach einem stillen Abriss kann die TWS die
        // eigene alte Verbindung noch halten.
        let t0 = Instant::now();
        let mut s = live_at(t0);
        s.on(1, Input::HeartbeatFailed(Fault::Other), t0 + secs(20.0));
        assert!(s.take_teardown());
        assert_eq!(s.step(t0 + secs(22.0)), Step::Connect);
        s.on(
            2,
            Input::ConnectFailed(Fault::ClientIdInUse),
            t0 + secs(22.0),
        );
        assert!(s.take_teardown());
        assert_eq!(
            s.status(t0 + secs(22.0)),
            Status::ClientIdWait { retry_in: 5 }
        );
        assert_eq!(
            Status::ClientIdWait { retry_in: 5 }.text(),
            "Client-ID belegt, neuer Versuch in 5 s"
        );
        assert!(!s.status(t0 + secs(22.0)).is_final());
        assert_eq!(s.step(t0 + secs(27.0)), Step::Connect);
        s.on(3, Input::Connected, t0 + secs(27.0));
        assert_eq!(s.step(t0 + secs(27.0)), Step::Stream);
    }

    #[test]
    fn a_chart_that_joins_later_knows_the_held_client_id() {
        // Codex Mehrere Charts R1: Ein neues Fenster während eines
        // Neuaufbaus hat keine eigene Vorgeschichte; der Hub gibt sie.
        let t0 = Instant::now();
        let mut s = Supervisor::new();
        s.step(t0);
        s.hold_id(t0 + ID_GRACE);
        s.hold_id(t0 + secs(1.0));
        s.on(1, Input::ConnectFailed(Fault::ClientIdInUse), t0);
        assert_eq!(s.status(t0), Status::ClientIdWait { retry_in: 2 });
        assert!(s.take_teardown());
        // Nach der Frist ist „belegt“ wieder endgültig.
        assert_eq!(s.step(t0 + secs(2.0)), Step::Connect);
        s.on(
            2,
            Input::ConnectFailed(Fault::ClientIdInUse),
            t0 + ID_GRACE + secs(1.0),
        );
        assert_eq!(s.status(t0 + ID_GRACE + secs(1.0)), Status::ClientIdInUse);
    }

    #[test]
    fn a_refused_attempt_does_not_hold_the_client_id() {
        // Codex S5 R2: TWS aus, dann TWS an und ein anderes Programm hat
        // die ID. Der abgewiesene Versuch kam nie bis zur Anmeldung.
        let t0 = Instant::now();
        let mut s = Supervisor::new();
        s.step(t0);
        s.on(1, Input::ConnectFailed(Fault::Other), t0);
        assert_eq!(s.step(t0 + secs(2.0)), Step::Connect);
        s.on(
            2,
            Input::ConnectFailed(Fault::ClientIdInUse),
            t0 + secs(2.0),
        );
        assert_eq!(s.status(t0 + secs(2.0)), Status::ClientIdInUse);
        // Nach einem Versuch ohne Antwort kann die TWS die ID haben.
        let mut s = Supervisor::new();
        s.step(t0);
        s.on(1, Input::ConnectFailed(Fault::Timeout), t0);
        assert_eq!(s.step(t0 + secs(2.0)), Step::Connect);
        s.on(
            2,
            Input::ConnectFailed(Fault::ClientIdInUse),
            t0 + secs(2.0),
        );
        assert_eq!(
            s.status(t0 + secs(2.0)),
            Status::ClientIdWait { retry_in: 5 }
        );
    }

    #[test]
    fn the_own_claim_on_the_client_id_expires() {
        // Codex S5 R3: TWS neu gestartet, ein anderes Programm hat die ID;
        // nach der Frist ist „belegt“ wieder endgültig.
        let grace = ID_GRACE.as_secs_f64();
        let t0 = Instant::now();
        let mut s = live_at(t0);
        s.on(1, Input::StreamEnded, t0 + secs(20.0));
        let mut t = 20.0;
        let mut session = 1;
        loop {
            let Step::Wait { until } = s.step(t0 + secs(t)) else {
                panic!("keine Wartezeit bei {t} s");
            };
            t = (until - t0).as_secs_f64();
            assert_eq!(s.step(until), Step::Connect);
            session += 1;
            s.on(session, Input::ConnectFailed(Fault::ClientIdInUse), until);
            if s.status(until).is_final() {
                break;
            }
            assert!(t < 20.0 + grace, "bei {t} s noch nicht endgültig");
        }
        assert_eq!(s.status(t0 + secs(t)), Status::ClientIdInUse);
        assert!(t >= 20.0 + grace, "schon bei {t} s endgültig");
    }

    #[test]
    fn a_switch_keeps_the_connection_and_starts_a_new_session() {
        let t0 = Instant::now();
        let mut s = live_at(t0);
        s.on(1, n(DELAYED_CODES[0]), t0 + secs(4.0));
        assert_eq!(s.status(t0 + secs(4.0)), Status::Delayed);
        // Anderes Symbol: neu auflösen, ohne neu zu verbinden.
        s.switch(false);
        assert_eq!(s.session(), 2);
        assert!(!s.take_teardown(), "Verbindung bleibt");
        assert_eq!(s.status(t0 + secs(5.0)), Status::Loading);
        assert_eq!(s.step(t0 + secs(5.0)), Step::Resolve);
        // Eingaben der alten Sitzung bewirken nichts mehr.
        s.on(1, Input::StreamEnded, t0 + secs(5.0));
        assert_eq!(s.step(t0 + secs(5.0)), Step::Resolve);
        s.on(2, Input::Resolved, t0 + secs(6.0));
        assert_eq!(s.step(t0 + secs(6.0)), Step::Stream);
        s.on(2, Input::StreamStarted, t0 + secs(6.0));
        s.on(2, Input::End, t0 + secs(7.0));
        assert_eq!(s.status(t0 + secs(7.0)), Status::Live);
        // Nur die Kerzengröße: gleich den Stream anfragen.
        s.switch(true);
        assert_eq!(s.session(), 3);
        assert_eq!(s.step(t0 + secs(8.0)), Step::Stream);
        assert_eq!(s.restarts(), 0);
    }

    #[test]
    fn a_switch_after_an_unknown_contract_connects_again() {
        let t0 = Instant::now();
        let mut s = Supervisor::new();
        assert_eq!(s.step(t0), Step::Connect);
        s.on(1, Input::Connected, t0);
        assert_eq!(s.step(t0), Step::Resolve);
        s.on(1, Input::ResolveFailed(Fault::UnknownContract), t0);
        assert_eq!(s.status(t0), Status::UnknownContract);
        assert!(s.take_teardown());
        assert_eq!(s.step(t0), Step::Idle);
        s.switch(false);
        assert_eq!(s.status(t0 + secs(3.0)), Status::Loading);
        assert_eq!(s.step(t0 + secs(3.0)), Step::Connect);
        assert_eq!(s.session(), 2);
        // Die eben getrennte eigene Verbindung kann die ID noch halten.
        s.on(
            2,
            Input::ConnectFailed(Fault::ClientIdInUse),
            t0 + secs(3.5),
        );
        assert!(matches!(
            s.status(t0 + secs(3.5)),
            Status::ClientIdWait { .. }
        ));
    }

    #[test]
    fn a_switch_while_waiting_keeps_the_wait() {
        let t0 = Instant::now();
        let mut s = live_at(t0);
        s.on(1, Input::StreamEnded, t0 + secs(10.0));
        let Step::Wait { until } = s.step(t0 + secs(10.0)) else {
            panic!("keine Wartezeit");
        };
        s.switch(false);
        assert_eq!(s.step(t0 + secs(11.0)), Step::Wait { until });
        assert_eq!(s.step(until), Step::Connect);
        s.on(2, Input::Connected, until);
        assert_eq!(s.step(until), Step::Resolve, "neues Symbol wird aufgelöst");
    }

    #[test]
    fn a_heartbeat_failing_with_10197_waits_60_s() {
        // Codex S5 R1: 10197 kann als Fehler des Lebenszeichens ankommen.
        let t0 = Instant::now();
        let mut s = live_at(t0);
        s.on(
            1,
            Input::HeartbeatFailed(Fault::CompetingSession),
            t0 + secs(20.0),
        );
        assert_eq!(
            s.status(t0 + secs(20.0)),
            Status::CompetingSession { retry_in: 60 }
        );
    }

    #[test]
    fn a_failed_stream_request_counts_for_the_15_s_rule() {
        // Gemini S5 R1: Die Bremse hat die Abfrage schon eingetragen.
        let t0 = Instant::now();
        let mut s = Supervisor::new();
        s.step(t0);
        s.on(1, Input::Connected, t0);
        s.on(1, Input::Resolved, t0);
        s.on(1, Input::StreamFailed(Fault::Other), t0);
        assert_eq!(s.status(t0), Status::Disconnected { retry_in: 15 });
    }

    #[test]
    fn a_competing_session_retries_every_60_s() {
        let t0 = Instant::now();
        let mut s = live_at(t0);
        s.on(1, n(10197), t0 + secs(20.0));
        assert!(s.take_teardown());
        assert_eq!(
            s.status(t0 + secs(20.0)),
            Status::CompetingSession { retry_in: 60 }
        );
        assert_eq!(s.step(t0 + secs(80.0)), Step::Connect);
        // Auch als Fehler auf dem Abo.
        s.on(2, Input::Connected, t0 + secs(80.0));
        s.on(2, Input::StreamStarted, t0 + secs(80.0));
        s.on(
            2,
            Input::StreamError(Fault::of(Some(ErrorClass::CompetingSession))),
            t0 + secs(81.0),
        );
        assert_eq!(
            s.status(t0 + secs(81.0)),
            Status::CompetingSession { retry_in: 60 }
        );
    }

    #[test]
    fn the_instrument_is_resolved_only_once() {
        let t0 = Instant::now();
        let mut s = live_at(t0);
        s.on(1, Input::StreamEnded, t0 + secs(20.0));
        assert_restart(&mut s, t0 + secs(20.0), 2.0, 1);
    }

    #[test]
    fn a_failed_first_connect_still_resolves_later() {
        let t0 = Instant::now();
        let mut s = Supervisor::new();
        s.step(t0);
        s.on(1, Input::ConnectFailed(Fault::Other), t0);
        assert!(s.take_teardown());
        assert_eq!(s.step(t0 + secs(2.0)), Step::Connect);
        s.on(2, Input::Connected, t0 + secs(2.0));
        assert_eq!(s.step(t0 + secs(2.0)), Step::Resolve);
    }

    #[test]
    fn status_texts() {
        assert_eq!(Status::Loading.text(), "lädt");
        assert_eq!(
            Status::Disconnected { retry_in: 15 }.text(),
            "getrennt, neuer Versuch in 15 s"
        );
        assert_eq!(Status::ClientIdInUse.text(), "Client-ID belegt");
        assert!(!Status::Live.is_final() && !Status::Delayed.is_final());
    }
}
