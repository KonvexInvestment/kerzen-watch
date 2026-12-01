//! Erkennung privater Angaben im Text: IB-Kontonummern, IPv4- und
//! IPv6-Adressen. Gemeinsam für `check-public` (nur private Adressen) und
//! die Ausgabe von `kw-probe` (jede Adresse).
//!
//! Eine Angabe zählt, wenn sie nicht in Buchstaben oder Ziffern eingebettet
//! ist. Unterstrich, Punkt, Bindestrich, Doppelpunkt und Schrägstrich
//! trennen also, anders als `\b` in regulären Ausdrücken, das `_` zum Wort
//! zählt (`<Konto>_export.csv`).
//!
//! - Kontonummer: optional `D`, dann `U`, `F` oder `I`, dann sieben oder acht Ziffern.
//! - IPv4: vier Gruppen mit je ein bis drei Ziffern bis 255; privat heißt
//!   RFC 1918 (10/8, 172.16/12, 192.168/16).
//! - IPv6: was `std` als Adresse liest, optional mit Zone (`%en0`); privat
//!   heißt Unique Local (Präfix fc00/7) oder Link-Local (Präfix fe80/10).

use std::net::{Ipv4Addr, Ipv6Addr};
use std::ops::Range;

/// Art einer Fundstelle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Account,
    Ipv4,
    Ipv6,
}

/// Eine Fundstelle (Bytebereich im Text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub range: Range<usize>,
    pub kind: Kind,
    /// Bei Adressen: liegt sie in einem privaten Bereich? Kontonummern sind immer privat.
    pub private: bool,
}

fn embedded(b: Option<&u8>) -> bool {
    b.is_some_and(u8::is_ascii_alphanumeric)
}

/// Alle Fundstellen, nach Anfang sortiert, ohne Überlappung.
pub fn scan(text: &[u8]) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if i > 0 && embedded(text.get(i - 1)) {
            i += 1;
            continue;
        }
        if let Some(hit) = account_at(text, i)
            .or_else(|| ipv6_at(text, i))
            .or_else(|| ipv4_at(text, i))
        {
            i = hit.range.end;
            hits.push(hit);
        } else {
            i += 1;
        }
    }
    hits
}

fn account_at(text: &[u8], start: usize) -> Option<Hit> {
    let mut j = start;
    if text.get(j) == Some(&b'D') {
        j += 1;
    }
    if !matches!(text.get(j), Some(b'U' | b'F' | b'I')) {
        return None;
    }
    j += 1;
    let digits = text[j..].iter().take_while(|b| b.is_ascii_digit()).count();
    let end = j + digits;
    ((7..=8).contains(&digits) && !embedded(text.get(end))).then_some(Hit {
        range: start..end,
        kind: Kind::Account,
        private: true,
    })
}

fn ipv4_at(text: &[u8], start: usize) -> Option<Hit> {
    // Nach „Ziffer.“ steckt die Gruppe in einer längeren Zahlenfolge
    // (`1.2.3.4.5`); nach „Buchstabe.“ beginnt sie einen Namensteil
    // (`chart.<Adresse>.json`, Codex S5 R3).
    let inside_number = start >= 2 && text[start - 1] == b'.' && text[start - 2].is_ascii_digit();
    if !text.get(start)?.is_ascii_digit() || inside_number {
        return None;
    }
    let len = text[start..]
        .iter()
        .take_while(|b| b.is_ascii_digit() || **b == b'.')
        .count();
    // Ein Punkt am Ende gehört zum Satz, nicht zur Adresse.
    let mut run = &text[start..start + len];
    while run.last() == Some(&b'.') {
        run = &run[..run.len() - 1];
    }
    let end = start + run.len();
    if embedded(text.get(end)) {
        return None;
    }
    let parts: Vec<&[u8]> = run.split(|b| *b == b'.').collect();
    if parts.len() != 4 || parts.iter().any(|p| p.is_empty() || p.len() > 3) {
        return None;
    }
    let mut octets = [0u8; 4];
    for (o, p) in octets.iter_mut().zip(&parts) {
        *o = std::str::from_utf8(p).ok()?.parse().ok()?;
    }
    Some(Hit {
        range: start..end,
        kind: Kind::Ipv4,
        private: Ipv4Addr::from(octets).is_private(),
    })
}

fn ipv6_at(text: &[u8], start: usize) -> Option<Hit> {
    let is_part = |b: &u8| b.is_ascii_hexdigit() || *b == b':' || *b == b'.';
    if !is_part(text.get(start)?) || (start > 0 && text[start - 1] == b':') {
        return None;
    }
    let len = text[start..].iter().take_while(|b| is_part(b)).count();
    let mut run = &text[start..start + len];
    // Satzzeichen am Ende abstreifen: Punkt am Satzende, Doppelpunkt vor einem Port.
    while run.len() > 2 && matches!(run.last(), Some(b'.' | b':')) && !run.ends_with(b"::") {
        run = &run[..run.len() - 1];
    }
    if run.iter().filter(|b| **b == b':').count() < 2 {
        return None;
    }
    let addr: Ipv6Addr = std::str::from_utf8(run).ok()?.parse().ok()?;
    let mut end = start + run.len();
    if text.get(end) == Some(&b'%') {
        let zone = text[end + 1..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if zone > 0 {
            end += 1 + zone;
        }
    }
    if embedded(text.get(end)) {
        return None;
    }
    Some(Hit {
        range: start..end,
        kind: Kind::Ipv6,
        private: addr.is_unique_local() || addr.is_unicast_link_local(),
    })
}

/// Ersetzt Kontonummern durch `<Konto>` und Adressen durch `<IP>`; mit
/// `all_addresses = false` nur private Adressen.
pub fn redact(text: &str, all_addresses: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for hit in scan(text.as_bytes()) {
        let wanted = hit.kind == Kind::Account || all_addresses || hit.private;
        if !wanted {
            continue;
        }
        out.push_str(&text[last..hit.range.start]);
        out.push_str(if hit.kind == Kind::Account {
            "<Konto>"
        } else {
            "<IP>"
        });
        last = hit.range.end;
    }
    out.push_str(&text[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Künstliche Werte, zur Laufzeit zusammengesetzt, damit der Quelltext
    /// selbst nicht auf die Muster passt.
    fn join(parts: &[&str], sep: &str) -> String {
        parts.join(sep)
    }

    fn kinds(text: &str) -> Vec<(Kind, bool)> {
        scan(text.as_bytes())
            .into_iter()
            .map(|h| (h.kind, h.private))
            .collect()
    }

    #[test]
    fn account_forms_and_separators() {
        let acct = join(&["U", "1234567"], "");
        for text in [
            format!("Konto {acct} hier"),
            format!("{acct}_export.csv"),
            format!("notes/{acct}.txt"),
            format!("x-{acct}-y"),
            join(&["DU", "7654321"], ""),
            join(&["DF", "12345678"], ""),
            join(&["I", "1234567"], ""),
        ] {
            assert_eq!(kinds(&text), vec![(Kind::Account, true)], "{text}");
        }
        for text in [
            join(&["U", "123456"], ""),
            join(&["U", "123456789"], ""),
            join(&["XU", "1234567"], ""),
            join(&["u", "1234567"], ""),
            join(&["A", "1234567"], ""),
            join(&["U", "1234567x"], ""),
        ] {
            assert!(kinds(&text).is_empty(), "{text}");
        }
    }

    #[test]
    fn ipv4_private_and_public() {
        let private = join(&["192", "168", "1", "20"], ".");
        assert_eq!(
            kinds(&format!("host {private}:7496")),
            vec![(Kind::Ipv4, true)]
        );
        assert_eq!(
            kinds(&format!("{private}_dump.txt")),
            vec![(Kind::Ipv4, true)]
        );
        assert_eq!(kinds(&format!("an {private}.")), vec![(Kind::Ipv4, true)]);
        // Als Namensteil hinter einem Punkt (Codex S5 R3).
        assert_eq!(
            kinds(&format!("chart.{private}.json")),
            vec![(Kind::Ipv4, true)]
        );
        assert_eq!(kinds(&format!(".{private}")), vec![(Kind::Ipv4, true)]);
        for public in [
            join(&["8", "8", "8", "8"], "."),
            join(&["172", "32", "0", "1"], "."),
            join(&["127", "0", "0", "1"], "."),
        ] {
            assert_eq!(kinds(&public), vec![(Kind::Ipv4, false)], "{public}");
        }
        for not_ip in [
            "10.1.2",
            "1.2.3.4.5",
            "chart.1.2.3.4.5.json",
            "v10.0.0.1",
            "300.1.1.1",
            "ibapi 5.8.0",
        ] {
            assert!(kinds(not_ip).is_empty(), "{not_ip}");
        }
    }

    #[test]
    fn ipv6_private_and_public() {
        let ula = join(&["fd12", "3456", "789a", "", "1"], ":");
        let link = join(&["fe80", "", "1"], ":");
        assert_eq!(kinds(&format!("--host {ula}")), vec![(Kind::Ipv6, true)]);
        assert_eq!(
            kinds(&format!("[{link}%en0]:7496")),
            vec![(Kind::Ipv6, true)]
        );
        assert_eq!(kinds(&format!("{ula}_x")), vec![(Kind::Ipv6, true)]);
        assert_eq!(kinds("::1"), vec![(Kind::Ipv6, false)]);
        assert_eq!(
            kinds(&join(&["2001", "db8", "", "5"], ":")),
            vec![(Kind::Ipv6, false)]
        );
        // Uhrzeiten, Rust-Pfade und Zeitstempel sind keine Adressen.
        // Der Rust-Pfad wird zusammengesetzt, damit der Nur-lesen-Test von
        // kw-ib ihn nicht als Client-Typ zählt.
        let rust_path = join(&["kw_ib", "ib", "Session"], "::");
        for text in [
            "20261216 08:00:00 US/Central",
            rust_path.as_str(),
            "std::net::Ipv6Addr",
            "2026-11-30T07:29:19Z",
            "12:34",
            "Feld 6: \"abc\"",
        ] {
            assert!(kinds(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn redact_masks_only_what_is_asked() {
        let acct = join(&["U", "1234567"], "");
        let private = join(&["10", "0", "0", "5"], ".");
        let public = join(&["8", "8", "4", "4"], ".");
        let ula = join(&["fd00", "", "2"], ":");
        let text = format!("{acct}_a {private} {public} {ula} 08:00:00");
        assert_eq!(
            redact(&text, false),
            format!("<Konto>_a <IP> {public} <IP> 08:00:00")
        );
        assert_eq!(redact(&text, true), "<Konto>_a <IP> <IP> <IP> 08:00:00");
    }
}
