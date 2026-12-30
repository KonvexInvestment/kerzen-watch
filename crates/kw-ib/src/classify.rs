//! Fehlerklassen für TWS-Meldungen (Plan S1.5).
//!
//! Quelle der Kennungen: offizielle IB-Liste „Understanding Message Codes“,
//! <https://www.interactivebrokers.com/docs/tws-api/doc/error/codes>, sowie
//! die Konstanten in `ibapi` 6.3.1 (`messages/notice.rs`: 162 HMDS,
//! 200 keine Sicherheitsdefinition, 321 Prüffehler der Anfrage, 1100–1102
//! Verbindung, 2103/2105/2157 Farm gestört, 2104/2106/2158 Farm in Ordnung,
//! 2107/2108 Farm inaktiv, 326 Client-ID belegt).
//!
//! 162 ist ein Sammelcode des Historiendienstes (HMDS). Die Unterfälle
//! unterscheidet nur der Text; die Muster stehen in [`hmds_kind`]. Die Probe
//! (`kw-probe check`) meldet jeden Text wörtlich, damit neue Wortlaute auffallen.

/// Klasse einer TWS-Meldung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorClass {
    /// Nur Hinweis, etwa „Farm in Ordnung“ (2104, 2106, 2107, 2108, 2158).
    Info,
    /// Eine Datenfarm ist gestört (2103, 2105, 2157).
    FarmBroken,
    /// Verbindung gestört oder wiederhergestellt (502, 504, 1100, 1101, 1102, 10182).
    Connection,
    /// Eine andere Sitzung desselben Nutzers ist aktiv (10197).
    CompetingSession,
    /// Keine Marktdaten-Berechtigung (354, 10089; 162 mit Berechtigungstext).
    Permission,
    /// Abfragegrenze verletzt (162 mit Pacing-Text).
    Pacing,
    /// Alle Datenlinien des Benutzers sind belegt (101).
    LineLimit,
    /// Abfrage liefert keine Daten (162 mit „keine Daten“).
    NoData,
    /// Abfrage abgebrochen (162 mit „abgebrochen“).
    Cancelled,
    /// Kontrakt unbekannt oder Anfrage ungültig (200, 321).
    Contract,
    /// Client-ID belegt (326, in `ibapi` `Error::ClientIdInUse`).
    ClientIdInUse,
    /// 162 mit einem Text, der zu keinem bekannten Unterfall passt.
    HmdsOther,
    /// Jede andere Kennung.
    Other,
}

/// Unterfall eines 162-Textes. Groß- und Kleinschreibung spielt keine Rolle.
///
/// Bekannte Wortlaute (Präfix „Historical Market Data Service error message:“):
/// - „Historical data request pacing violation“ → Pacing
/// - „No market data permissions for …“ → Berechtigung
/// - „HMDS query returned no data: …“ → keine Daten
/// - „API historical data query cancelled: …“ → abgebrochen
pub fn hmds_kind(text: &str) -> ErrorClass {
    let t = text.to_ascii_lowercase();
    if t.contains("pacing violation") {
        ErrorClass::Pacing
    } else if t.contains("permission") {
        ErrorClass::Permission
    } else if t.contains("returned no data") || t.contains("no data") {
        ErrorClass::NoData
    } else if t.contains("cancelled") || t.contains("canceled") {
        ErrorClass::Cancelled
    } else {
        ErrorClass::HmdsOther
    }
}

/// Ordnet eine TWS-Meldung ihrer Klasse zu.
pub fn classify(code: i32, text: &str) -> ErrorClass {
    match code {
        2104 | 2106 | 2107 | 2108 | 2158 => ErrorClass::Info,
        2103 | 2105 | 2157 => ErrorClass::FarmBroken,
        502 | 504 | 1100 | 1101 | 1102 | 10182 => ErrorClass::Connection,
        10197 => ErrorClass::CompetingSession,
        // 10089: Die TWS schickt danach nichts mehr, `ibapi` beendet das Abo.
        354 | 10089 => ErrorClass::Permission,
        101 => ErrorClass::LineLimit,
        162 => hmds_kind(text),
        200 | 321 => ErrorClass::Contract,
        326 => ErrorClass::ClientIdInUse,
        _ => ErrorClass::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = "Historical Market Data Service error message:";

    #[test]
    fn every_listed_code_has_its_class() {
        let table: &[(&[i32], ErrorClass)] = &[
            (&[2104, 2106, 2107, 2108, 2158], ErrorClass::Info),
            (&[2103, 2105, 2157], ErrorClass::FarmBroken),
            (&[502, 504, 1100, 1101, 1102, 10182], ErrorClass::Connection),
            (&[10197], ErrorClass::CompetingSession),
            (&[354, 10089], ErrorClass::Permission),
            (&[101], ErrorClass::LineLimit),
            (&[200, 321], ErrorClass::Contract),
            (&[326], ErrorClass::ClientIdInUse),
            (&[0, 165, 300, 2100, 10090, 10167], ErrorClass::Other),
        ];
        for (codes, class) in table {
            for &code in *codes {
                assert_eq!(classify(code, "beliebig"), *class, "{code}");
            }
        }
    }

    #[test]
    fn all_162_sub_cases() {
        let cases = [
            (
                format!("{P}Historical data request pacing violation"),
                ErrorClass::Pacing,
            ),
            (
                format!("{P}No market data permissions for CFE FUT"),
                ErrorClass::Permission,
            ),
            (
                format!("{P}No market data permissions."),
                ErrorClass::Permission,
            ),
            (
                format!("{P}HMDS query returned no data: VXZ6@CFE Trades"),
                ErrorClass::NoData,
            ),
            (
                format!("{P}API historical data query cancelled: 4"),
                ErrorClass::Cancelled,
            ),
            (
                format!("{P}API historical data query canceled: 4"),
                ErrorClass::Cancelled,
            ),
            (format!("{P}Some new wording"), ErrorClass::HmdsOther),
            (String::new(), ErrorClass::HmdsOther),
        ];
        for (text, class) in cases {
            assert_eq!(classify(162, &text), class, "{text}");
        }
    }

    #[test]
    fn sub_case_matching_ignores_case() {
        assert_eq!(
            hmds_kind("HISTORICAL DATA REQUEST PACING VIOLATION"),
            ErrorClass::Pacing
        );
        assert_eq!(hmds_kind("hmds query RETURNED NO DATA"), ErrorClass::NoData);
    }

    #[test]
    fn pacing_wins_over_other_words() {
        // Ein Pacing-Text, der zufällig „cancelled“ enthält, bleibt Pacing.
        assert_eq!(
            hmds_kind("pacing violation, request cancelled"),
            ErrorClass::Pacing
        );
    }
}
