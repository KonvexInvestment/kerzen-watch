//! Formeln aus Tickern: Summen, Differenzen, Verhältnisse und reine Zahlen,
//! etwa `SPY/QQQ`, `ES-NQ`, `(AAPL+MSFT)/2`, `GLD*10+5`, `1/VIX`,
//! `#756733/ES` oder `SAP@IBIS/SPY`.
//!
//! - [`Formula::parse`] liest den Text: Zahlen, Ticker, `+ - * /` mit
//!   üblichem Vorrang (Punkt vor Strich, gleichrangige von links), Klammern
//!   und vorangestelltes Minus. Der Ausdruck wird dabei in eine Folge von
//!   Rechenschritten in umgekehrter polnischer Schreibweise übersetzt;
//!   weder Lesen noch Rechnen ist rekursiv, auch tief geschachtelte
//!   Eingaben brauchen keinen Aufrufstapel.
//! - [`combine`] rechnet die Formel je gemeinsamer Kerze aller Ticker
//!   getrennt für Eröffnung, Hoch, Tief und Schluss; Hoch und Tief der
//!   Formelkerze sind danach das Größte und Kleinste der vier Werte, denn
//!   bei Differenz und Division kehrt sich die Ordnung um (`1/VIX`: das
//!   Hoch von VIX gibt das Tief der Formel). Das Volumen ist 0.
//! - Formelkerzen dürfen negativ sein (`ES-NQ`); sie gehen deshalb nicht
//!   durch die Prüfregeln von [`Bar::validate`].

use std::fmt;

use jiff::Timestamp;
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;

use crate::bar::{Bar, BarSize, Change};

/// Höchstens so viele verschiedene Ticker je Formel.
pub const MAX_FORMULA_SYMBOLS: usize = 6;

/// Längste conId hinter `#` in Ziffern (wie beim Öffnen eines Kontrakts
/// über `#<conId>`).
const MAX_CON_ID_DIGITS: usize = 18;

/// Ziffern unter der Größenordnung der Werte, die der Tick einer
/// Formelreihe mindestens auflöst ([`formula_tick`]).
const TICK_DIGITS_BELOW: i32 = 4;

/// Kleinster Tick einer Formelreihe.
const MIN_FORMULA_TICK: f64 = 1e-8;

/// Größte Zehnerpotenz als Tick einer Formelreihe (bei riesigen Werten);
/// so bleibt der Tick für [`crate::Tick::of`] lesbar.
const MAX_TICK_POWER: i32 = 18;

/// Tick, wenn weder Teile noch Kerzen etwas sagen.
const FALLBACK_TICK: f64 = 0.01;

/// Ein Ticker der Formel.
///
/// `symbol` ist groß geschrieben, etwa `SPY` oder `BRK.B`, oder `#` und
/// die conId ohne führende Nullen (`#756733`); `exchange` die Börse hinter
/// `@`, ebenfalls groß (`SAP@IBIS`), bei einer conId immer `None`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FormulaSymbol {
    pub symbol: String,
    pub exchange: Option<String>,
}

/// Eine gelesene Formel mit ihrer Normalform, ihren Tickern und den
/// Rechenschritten.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    /// Normalform ([`Formula::text`]).
    text: String,
    /// Verschiedene Ticker in der Reihenfolge des ersten Auftretens.
    symbols: Vec<FormulaSymbol>,
    /// Rechenschritte in umgekehrter polnischer Schreibweise.
    program: Vec<Step>,
    /// Größte Tiefe des Wertestapels beim Rechnen.
    depth: usize,
}

/// Ein Rechenschritt auf dem Wertestapel.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// Zahl auf den Stapel.
    Number(f64),
    /// Wert des Tickers `symbols[i]` auf den Stapel.
    Symbol(usize),
    /// Oberstes Element negieren.
    Negate,
    /// Die beiden obersten Elemente verknüpfen.
    Apply(Op),
}

/// Zweistelliges Rechenzeichen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

impl Op {
    fn of(c: char) -> Option<Op> {
        match c {
            '+' => Some(Op::Add),
            '-' => Some(Op::Sub),
            '*' => Some(Op::Mul),
            '/' => Some(Op::Div),
            _ => None,
        }
    }

    fn sign(self) -> char {
        match self {
            Op::Add => '+',
            Op::Sub => '-',
            Op::Mul => '*',
            Op::Div => '/',
        }
    }

    /// Bindungsstärke: Punkt vor Strich.
    fn precedence(self) -> u8 {
        match self {
            Op::Add | Op::Sub => 1,
            Op::Mul | Op::Div => 2,
        }
    }

    /// `None` bei Division durch 0.
    fn apply(self, a: f64, b: f64) -> Option<f64> {
        match self {
            Op::Add => Some(a + b),
            Op::Sub => Some(a - b),
            Op::Mul => Some(a * b),
            Op::Div if b == 0.0 => None,
            Op::Div => Some(a / b),
        }
    }
}

/// Bindungsstärke des vorangestellten Minus: stärker als jedes
/// zweistellige Zeichen, `-ES+NQ` ist `(-ES)+NQ`.
const NEGATE_PRECEDENCE: u8 = 3;

impl Formula {
    /// Liest eine Formel.
    ///
    /// Fehler, wenn kein Rechenzeichen vorkommt (ein einzelnes Symbol oder
    /// eine Zahl, auch in Klammern, ist keine Formel:
    /// [`FormulaError::NotAFormula`]), wenn kein Ticker vorkommt
    /// ([`FormulaError::NoSymbol`]), bei mehr als [`MAX_FORMULA_SYMBOLS`]
    /// verschiedenen Tickern und bei Syntaxfehlern. Von mehreren
    /// Syntaxfehlern gilt der erste von links.
    ///
    /// - Zahl: Ziffern, wahlweise `.` oder `,` und weitere Ziffern (`10`,
    ///   `1.25`, `0,5`); kein Exponent.
    /// - Ticker: ein Buchstabe, dann Buchstaben, Ziffern und `.`, wahlweise
    ///   `@` und eine Börse aus denselben Zeichen; oder `#` und die conId.
    ///   Groß- und Kleinschreibung zählt nicht.
    /// - `+ - * /`, Klammern und vorangestelltes Minus (`-ES+NQ`,
    ///   `2*-SPY`); ein vorangestelltes Plus und ein Malzeichen ohne Zeichen
    ///   (`2SPY`) sind Fehler.
    pub fn parse(text: &str) -> Result<Formula, FormulaError> {
        let mut lexer = Lexer::new(text);
        let mut parser = Parser::default();
        let mut empty = true;
        while let Some(token) = lexer.next_token()? {
            empty = false;
            parser.feed(token)?;
        }
        if empty {
            return Err(FormulaError::NotAFormula);
        }
        parser.finish()?;
        if parser.operators == 0 {
            return Err(FormulaError::NotAFormula);
        }
        if parser.symbols.is_empty() {
            return Err(FormulaError::NoSymbol);
        }
        if parser.symbols.len() > MAX_FORMULA_SYMBOLS {
            return Err(FormulaError::TooManySymbols);
        }
        Ok(Formula {
            text: lexer.text,
            symbols: parser.symbols,
            program: parser.program,
            depth: parser.max_depth,
        })
    }

    /// Schnelltest für die Eingabe: enthält der Text (nach Trimmen) eines
    /// der Zeichen `+ - * / ( )`?
    ///
    /// Ein führendes `/` ist ein Indikator (`/sma 50`) und `#` vor etwas
    /// anderem als einer Ziffer eine Gruppe der Watchlist (`#Ideen-2`);
    /// beides zählt nicht als Formel. Ob der Text wirklich eine Formel ist,
    /// sagt erst [`Formula::parse`].
    pub fn looks_like(text: &str) -> bool {
        let t = text.trim();
        if t.starts_with('/') {
            return false;
        }
        if let Some(rest) = t.strip_prefix('#')
            && !rest.starts_with(|c: char| c.is_ascii_digit())
        {
            return false;
        }
        t.contains(['+', '-', '*', '/', '(', ')'])
    }

    /// Normalform ohne Leerzeichen, Symbole und Börsen groß, Dezimalkomma
    /// als Punkt, Klammern wie getippt: `(aapl + msft) / 2` wird
    /// `(AAPL+MSFT)/2`, `0,5*spy` wird `0.5*SPY`. `Formula::parse` ergibt
    /// daraus dieselbe Formel.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Verschiedene Ticker in der Reihenfolge des ersten Auftretens.
    pub fn symbols(&self) -> &[FormulaSymbol] {
        &self.symbols
    }

    /// Wert mit `values[i]` für `symbols()[i]`; `None` bei Division durch 0,
    /// nicht endlichem Ergebnis oder falscher Länge von `values`.
    pub fn eval(&self, values: &[f64]) -> Option<f64> {
        let mut stack = Vec::with_capacity(self.depth);
        self.run(values, &mut stack)
    }

    /// Wie [`Formula::eval`] mit einem Stapel, den der Aufrufer
    /// wiederverwendet.
    fn run(&self, values: &[f64], stack: &mut Vec<f64>) -> Option<f64> {
        if values.len() != self.symbols.len() {
            return None;
        }
        stack.clear();
        for step in &self.program {
            let x = match *step {
                Step::Number(x) => x,
                Step::Symbol(i) => *values.get(i)?,
                Step::Negate => -stack.pop()?,
                Step::Apply(op) => {
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    op.apply(a, b)?
                }
            };
            stack.push(x);
        }
        let x = stack.pop()?;
        (stack.is_empty() && x.is_finite()).then_some(x)
    }
}

/// Grund, warum eine Formel nicht gelesen werden konnte.
#[derive(Debug, Clone, PartialEq)]
pub enum FormulaError {
    /// Kein Rechenzeichen: ein einzelnes Symbol, eine Zahl oder nichts.
    NotAFormula,
    /// Nur Zahlen, kein Ticker.
    NoSymbol,
    /// Mehr als [`MAX_FORMULA_SYMBOLS`] verschiedene Ticker.
    TooManySymbols,
    /// Zeichen an dieser Stelle nicht erwartet; `at` zählt Zeichen (nicht
    /// Bytes) ab 0 im getippten Text, `found` ist das Zeichen wie getippt.
    Unexpected { at: usize, found: char },
    /// Der Text endet, wo noch ein Wert fehlt (`SPY+`, `SPY@`).
    UnexpectedEnd,
    /// Eine Klammer ohne Gegenstück.
    Unbalanced,
    /// Zahl ohne Ziffern nach dem Komma (`1.`), mit zweitem Komma
    /// (`1.2.3`) oder conId mit zu vielen Ziffern.
    BadNumber,
}

impl fmt::Display for FormulaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FormulaError::NotAFormula => f.write_str("keine Formel: es fehlt ein Rechenzeichen"),
            FormulaError::NoSymbol => f.write_str("Formel ohne Ticker"),
            FormulaError::TooManySymbols => {
                write!(f, "höchstens {MAX_FORMULA_SYMBOLS} Ticker je Formel")
            }
            FormulaError::Unexpected { at, found } => {
                write!(f, "unerwartetes „{found}“ an Stelle {}", at + 1)
            }
            FormulaError::UnexpectedEnd => f.write_str("Formel endet zu früh"),
            FormulaError::Unbalanced => f.write_str("Klammern passen nicht zusammen"),
            FormulaError::BadNumber => f.write_str("ungültige Zahl"),
        }
    }
}

impl std::error::Error for FormulaError {}

/// Ein Baustein des Textes.
#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Number(f64),
    Symbol(FormulaSymbol),
    Op(Op),
    Open,
    Close,
}

#[derive(Debug, Clone, PartialEq)]
struct Token {
    kind: Kind,
    /// Stelle des ersten Zeichens in Zeichen ab 0.
    at: usize,
    /// Erstes Zeichen wie getippt.
    first: char,
}

impl Token {
    fn unexpected(&self) -> FormulaError {
        FormulaError::Unexpected {
            at: self.at,
            found: self.first,
        }
    }
}

/// Zerlegt den Text in Bausteine und schreibt dabei die Normalform.
struct Lexer {
    chars: Vec<char>,
    i: usize,
    /// Normalform der bisher gelesenen Bausteine.
    text: String,
}

impl Lexer {
    fn new(text: &str) -> Lexer {
        Lexer {
            chars: text.chars().collect(),
            i: 0,
            text: String::with_capacity(text.len()),
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.i).copied()
    }

    /// Fehler für das Zeichen an der aktuellen Stelle bzw. das Textende.
    fn stop(&self) -> FormulaError {
        match self.peek() {
            Some(found) => FormulaError::Unexpected { at: self.i, found },
            None => FormulaError::UnexpectedEnd,
        }
    }

    /// Liest Zeichen, solange `keep` gilt.
    fn take_while(&mut self, keep: impl Fn(char) -> bool) -> &[char] {
        let start = self.i;
        while self.peek().is_some_and(&keep) {
            self.i += 1;
        }
        &self.chars[start..self.i]
    }

    fn next_token(&mut self) -> Result<Option<Token>, FormulaError> {
        self.take_while(char::is_whitespace);
        let at = self.i;
        let Some(first) = self.peek() else {
            return Ok(None);
        };
        let kind = match first {
            '0'..='9' => self.number()?,
            '#' => self.contract()?,
            c if c.is_ascii_alphabetic() => self.symbol()?,
            '(' | ')' => {
                self.i += 1;
                self.text.push(first);
                if first == '(' {
                    Kind::Open
                } else {
                    Kind::Close
                }
            }
            c => match Op::of(c) {
                Some(op) => {
                    self.i += 1;
                    self.text.push(op.sign());
                    Kind::Op(op)
                }
                None => return Err(FormulaError::Unexpected { at, found: c }),
            },
        };
        Ok(Some(Token { kind, at, first }))
    }

    /// Zahl: Ziffern, wahlweise `.` oder `,` und Ziffern.
    fn number(&mut self) -> Result<Kind, FormulaError> {
        let start = self.text.len();
        let whole: String = self.take_while(|c| c.is_ascii_digit()).iter().collect();
        self.text.push_str(&whole);
        if matches!(self.peek(), Some('.' | ',')) {
            self.i += 1;
            let fraction: String = self.take_while(|c| c.is_ascii_digit()).iter().collect();
            if fraction.is_empty() {
                return Err(FormulaError::BadNumber);
            }
            self.text.push('.');
            self.text.push_str(&fraction);
        }
        if matches!(self.peek(), Some('.' | ',')) {
            return Err(FormulaError::BadNumber);
        }
        let value: f64 = self.text[start..]
            .parse()
            .map_err(|_| FormulaError::BadNumber)?;
        if !value.is_finite() {
            return Err(FormulaError::BadNumber);
        }
        Ok(Kind::Number(value))
    }

    /// `#` und die conId; ohne Börse.
    fn contract(&mut self) -> Result<Kind, FormulaError> {
        self.i += 1;
        let digits: String = self.take_while(|c| c.is_ascii_digit()).iter().collect();
        if digits.is_empty() {
            return Err(self.stop());
        }
        if digits.len() > MAX_CON_ID_DIGITS {
            return Err(FormulaError::BadNumber);
        }
        let id: u64 = digits.parse().map_err(|_| FormulaError::BadNumber)?;
        let symbol = format!("#{id}");
        self.text.push_str(&symbol);
        Ok(Kind::Symbol(FormulaSymbol {
            symbol,
            exchange: None,
        }))
    }

    /// Ticker mit wahlweise `@` und Börse.
    fn symbol(&mut self) -> Result<Kind, FormulaError> {
        let symbol_char = |c: char| c.is_ascii_alphanumeric() || c == '.';
        let symbol: String = self
            .take_while(symbol_char)
            .iter()
            .map(char::to_ascii_uppercase)
            .collect();
        self.text.push_str(&symbol);
        let mut exchange = None;
        if self.peek() == Some('@') {
            self.i += 1;
            let name: String = self
                .take_while(symbol_char)
                .iter()
                .map(char::to_ascii_uppercase)
                .collect();
            if name.is_empty() {
                return Err(self.stop());
            }
            self.text.push('@');
            self.text.push_str(&name);
            exchange = Some(name);
        }
        Ok(Kind::Symbol(FormulaSymbol { symbol, exchange }))
    }
}

/// Noch nicht ausgegebenes Zeichen im Rangierverfahren.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pending {
    Open,
    Negate,
    Apply(Op),
}

impl Pending {
    /// Bindungsstärke; `None` für eine offene Klammer.
    fn precedence(self) -> Option<u8> {
        match self {
            Pending::Open => None,
            Pending::Negate => Some(NEGATE_PRECEDENCE),
            Pending::Apply(op) => Some(op.precedence()),
        }
    }

    /// Rechenschritt; `None` für eine offene Klammer.
    fn step(self) -> Option<Step> {
        match self {
            Pending::Open => None,
            Pending::Negate => Some(Step::Negate),
            Pending::Apply(op) => Some(Step::Apply(op)),
        }
    }
}

/// Übersetzt Bausteine nach dem Rangierverfahren in Rechenschritte, ohne
/// Rekursion.
#[derive(Debug, Default)]
struct Parser {
    program: Vec<Step>,
    pending: Vec<Pending>,
    symbols: Vec<FormulaSymbol>,
    /// Als Nächstes kommt ein Operator oder `)` (sonst ein Wert, `(` oder
    /// vorangestelltes Minus).
    after_value: bool,
    /// Zahl der Rechenzeichen samt vorangestelltem Minus.
    operators: usize,
    depth: usize,
    max_depth: usize,
}

impl Parser {
    fn emit(&mut self, step: Step) {
        match step {
            Step::Number(_) | Step::Symbol(_) => {
                self.depth += 1;
                self.max_depth = self.max_depth.max(self.depth);
            }
            Step::Negate => {}
            Step::Apply(_) => self.depth = self.depth.saturating_sub(1),
        }
        self.program.push(step);
    }

    fn feed(&mut self, token: Token) -> Result<(), FormulaError> {
        match (self.after_value, &token.kind) {
            (false, Kind::Number(x)) => {
                self.emit(Step::Number(*x));
                self.after_value = true;
            }
            (false, Kind::Symbol(symbol)) => {
                let i = match self.symbols.iter().position(|s| s == symbol) {
                    Some(i) => i,
                    None => {
                        self.symbols.push(symbol.clone());
                        self.symbols.len() - 1
                    }
                };
                self.emit(Step::Symbol(i));
                self.after_value = true;
            }
            (false, Kind::Open) => self.pending.push(Pending::Open),
            (false, Kind::Op(Op::Sub)) => {
                self.pending.push(Pending::Negate);
                self.operators += 1;
            }
            (true, Kind::Op(op)) => {
                while let Some(&top) = self.pending.last() {
                    match (top.precedence(), top.step()) {
                        (Some(p), Some(step)) if p >= op.precedence() => {
                            self.pending.pop();
                            self.emit(step);
                        }
                        _ => break,
                    }
                }
                self.pending.push(Pending::Apply(*op));
                self.operators += 1;
                self.after_value = false;
            }
            (true, Kind::Close) => loop {
                match self.pending.pop() {
                    Some(Pending::Open) => break,
                    Some(other) => {
                        if let Some(step) = other.step() {
                            self.emit(step);
                        }
                    }
                    None => return Err(FormulaError::Unbalanced),
                }
            },
            _ => return Err(token.unexpected()),
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), FormulaError> {
        if !self.after_value {
            return Err(FormulaError::UnexpectedEnd);
        }
        while let Some(top) = self.pending.pop() {
            match top.step() {
                Some(step) => self.emit(step),
                None => return Err(FormulaError::Unbalanced),
            }
        }
        Ok(())
    }
}

/// Kerzen eines Tickers mit seiner Börsenzeitzone.
#[derive(Debug, Clone, Copy)]
pub struct PartBars<'a> {
    pub bars: &'a [Bar],
    pub zone: &'a TimeZone,
}

/// Formelkerzen aus den Teilen (`parts[i]` gehört zu `symbols()[i]`),
/// aufsteigend; leer, wenn die Zahl der Teile nicht passt.
///
/// Die Kerzen jedes Teils sollen aufsteigen (wie in einer
/// [`crate::Series`]); die Ausgabe steigt in jedem Fall streng.
///
/// - Intraday (`!bar_size.is_dated()`): eine Formelkerze je Zeitstempel,
///   den alle Teile haben.
/// - Tages- und Wochenkerzen: IB datiert sie auf Mitternacht der jeweiligen
///   Börsenzeitzone (Wochen auf Montag), ES (Chicago) und SPY (New York)
///   also mit verschiedenen Zeitstempeln. Abgleich deshalb über das
///   Kalenderdatum in der Zone des Teils; die Formelkerze bekommt
///   Mitternacht dieses Datums in `zone`.
///
/// Je Kerze wird die Formel für Eröffnung, Hoch, Tief und Schluss getrennt
/// gerechnet, danach `high = max(o, h, l, c)` und `low = min(o, h, l, c)`.
/// Kerzen, bei denen eine der vier Rechnungen `None` ergibt, fallen weg.
pub fn combine(
    formula: &Formula,
    parts: &[PartBars<'_>],
    bar_size: BarSize,
    zone: &TimeZone,
) -> Vec<Bar> {
    if parts.len() != formula.symbols.len() || parts.is_empty() {
        return Vec::new();
    }
    let lens: Vec<usize> = parts.iter().map(|p| p.bars.len()).collect();
    let mut builder = Builder::new(formula, parts);
    if bar_size.is_dated() {
        let days: Vec<Vec<Option<Date>>> = parts
            .iter()
            .map(|p| p.bars.iter().map(|b| date_of(b.time, p.zone)).collect())
            .collect();
        common_keys(
            &lens,
            |p, i| days[p][i],
            |at, day| {
                if let Some(time) = midnight(day, zone) {
                    builder.push(at, time);
                }
            },
        );
    } else {
        common_keys(
            &lens,
            |p, i| Some(parts[p].bars[i].time),
            |at, time| builder.push(at, time),
        );
    }
    builder.out
}

/// Kalenderdatum einer Zeit in `zone`.
fn date_of(time: i64, zone: &TimeZone) -> Option<Date> {
    Some(zone.to_datetime(Timestamp::from_second(time).ok()?).date())
}

/// Mitternacht von `day` in `zone` als Unix-Sekunden (fällt Mitternacht in
/// eine Zeitumstellung, der Beginn des Tages danach).
fn midnight(day: Date, zone: &TimeZone) -> Option<i64> {
    zone.to_timestamp(day.to_datetime(Time::midnight()))
        .ok()
        .map(|t| t.as_second())
}

/// Ruft `emit` für jeden Schlüssel, den alle Folgen haben, mit der Stelle
/// je Folge. `key(p, i)` ist der Schlüssel der Kerze `i` des Teils `p`;
/// Kerzen ohne Schlüssel zählen nicht. Bei aufsteigenden Folgen in einem
/// Durchgang, O(Summe der Längen); jeder Schritt rückt mindestens eine
/// Stelle vor, auch bei ungeordneten Folgen endet die Suche.
fn common_keys<K: Ord + Copy>(
    lens: &[usize],
    key: impl Fn(usize, usize) -> Option<K>,
    mut emit: impl FnMut(&[usize], K),
) {
    let mut at = vec![0usize; lens.len()];
    loop {
        // Größter aktueller Schlüssel über alle Teile.
        let mut target: Option<K> = None;
        for (p, (i, &len)) in at.iter_mut().zip(lens).enumerate() {
            let k = loop {
                if *i >= len {
                    return;
                }
                match key(p, *i) {
                    Some(k) => break k,
                    None => *i += 1,
                }
            };
            target = Some(target.map_or(k, |t| t.max(k)));
        }
        let Some(target) = target else {
            return;
        };
        // Alle Teile bis zum Ziel vorrücken.
        let mut all = true;
        for (p, (i, &len)) in at.iter_mut().zip(lens).enumerate() {
            loop {
                if *i >= len {
                    return;
                }
                match key(p, *i) {
                    Some(k) if k >= target => {
                        all &= k == target;
                        break;
                    }
                    _ => *i += 1,
                }
            }
        }
        if all {
            emit(&at, target);
            for i in &mut at {
                *i += 1;
            }
        }
    }
}

/// Sammelt die Formelkerzen.
struct Builder<'f, 'p, 'b> {
    formula: &'f Formula,
    parts: &'p [PartBars<'b>],
    values: Vec<f64>,
    stack: Vec<f64>,
    out: Vec<Bar>,
}

impl<'f, 'p, 'b> Builder<'f, 'p, 'b> {
    fn new(formula: &'f Formula, parts: &'p [PartBars<'b>]) -> Self {
        Builder {
            formula,
            parts,
            values: vec![0.0; parts.len()],
            stack: Vec::with_capacity(formula.depth),
            out: Vec::new(),
        }
    }

    /// Formelkerze zur Zeit `time` aus den Kerzen an den Stellen `at`.
    fn push(&mut self, at: &[usize], time: i64) {
        if self.out.last().is_some_and(|b| b.time >= time) {
            return;
        }
        let fields: [fn(&Bar) -> f64; 4] = [|b| b.open, |b| b.high, |b| b.low, |b| b.close];
        let mut prices = [0.0; 4];
        for (price, field) in prices.iter_mut().zip(fields) {
            for (value, (part, &i)) in self.values.iter_mut().zip(self.parts.iter().zip(at)) {
                *value = field(&part.bars[i]);
            }
            match self.formula.run(&self.values, &mut self.stack) {
                Some(x) => *price = x,
                None => return,
            }
        }
        let [open, high, low, close] = prices;
        self.out.push(Bar {
            time,
            open,
            high: open.max(high).max(low).max(close),
            low: open.min(high).min(low).min(close),
            close,
            volume: 0.0,
        });
    }
}

/// Art der Änderung von `old` zu `new` für Indikatoren und Achsen
/// ([`Change`]): gleich bis auf die letzte Kerze mit gleicher Zeit →
/// [`Change::LastBar`]; `old` unverändert vorn und genau eine Kerze mehr →
/// [`Change::Appended`]; sonst [`Change::Full`]. `None`, wenn beide gleich
/// sind.
pub fn change_between(old: &[Bar], new: &[Bar]) -> Option<Change> {
    if old == new {
        return None;
    }
    if let (Some((last_old, head_old)), Some((last_new, head_new))) =
        (old.split_last(), new.split_last())
        && head_old == head_new
        && last_old.time == last_new.time
    {
        return Some(Change::LastBar);
    }
    if new.len() == old.len() + 1 && new.starts_with(old) {
        return Some(Change::Appended);
    }
    Some(Change::Full)
}

/// Tick für Preisformat und Achse einer Formelreihe.
///
/// Das Kleinere aus dem kleinsten Tick der Teile (`part_ticks`) und
/// `10^(⌊log10 m⌋ − 4)`, wobei `m` der Median der Beträge der
/// Schlusskurse von `bars` ist; ohne Kerzen oder bei `m = 0` nur der Tick
/// der Teile. Regeln im Einzelnen bei [`value_tick`], das dieselbe Rechnung
/// mit einem Wert statt des Medians macht.
///
/// Beispiele: `SPY/QQQ` (um 1,2, Ticks 0,01) → 0,0001; `ES-NQ` (um
/// −15000, Ticks 0,25) → 0,25; `(AAPL+MSFT)/2` (um 300) → 0,01.
pub fn formula_tick(part_ticks: &[f64], bars: &[Bar]) -> f64 {
    tick_for_size(part_ticks, median_abs_close(bars))
}

/// Tick für einen einzelnen Formelwert, etwa den Kurs einer Formelzeile in
/// der Watchlist: dieselbe Regel wie [`formula_tick`] mit `|value|` statt
/// des Medians.
///
/// - Teil-Ticks zählen nur, wenn [`crate::Tick::of`] sie annimmt
///   (endlich, positiv, höchstens [`crate::decimal::MAX_TICK_DECIMALS`]
///   Stellen).
/// - Ist `value` 0 oder nicht endlich, gilt der kleinste Teil-Tick, ohne
///   Teile `0.01`.
/// - Das Ergebnis ist genau der Teil-Tick oder der nächste `f64` zu einer
///   Zehnerpotenz von höchstens `10^18`, mindestens `1e-8`, und damit
///   immer ein Tick, den [`crate::Tick::of`] annimmt.
pub fn value_tick(part_ticks: &[f64], value: f64) -> f64 {
    tick_for_size(part_ticks, Some(value.abs()))
}

/// Gemeinsame Rechnung von [`formula_tick`] und [`value_tick`]; `size` ist
/// die Größe der Werte (Betrag, `None` wenn unbekannt).
fn tick_for_size(part_ticks: &[f64], size: Option<f64>) -> f64 {
    let part = part_ticks
        .iter()
        .copied()
        .filter(|&t| crate::decimal::Tick::of(t).is_some())
        .reduce(f64::min);
    let size = size
        .filter(|m| m.is_finite() && *m > 0.0)
        .map(|m| power_of_ten((magnitude(m) - TICK_DIGITS_BELOW).min(MAX_TICK_POWER)));
    let tick = match (part, size) {
        (Some(p), Some(s)) => p.min(s),
        (Some(p), None) => p,
        (None, Some(s)) => s,
        (None, None) => FALLBACK_TICK,
    };
    tick.max(MIN_FORMULA_TICK)
}

/// Median der Beträge der endlichen Schlusskurse; bei gerader Anzahl die
/// Mitte der beiden mittleren.
fn median_abs_close(bars: &[Bar]) -> Option<f64> {
    let mut values: Vec<f64> = bars
        .iter()
        .map(|b| b.close.abs())
        .filter(|x| x.is_finite())
        .collect();
    if values.is_empty() {
        return None;
    }
    let n = values.len();
    let (lower, &mut upper, _) = values.select_nth_unstable_by(n / 2, f64::total_cmp);
    if n.is_multiple_of(2) {
        let below = lower.iter().copied().reduce(f64::max)?;
        Some(below + (upper - below) / 2.0)
    } else {
        Some(upper)
    }
}

/// `⌊log10 m⌋` für endliches `m > 0`, an Zehnerpotenzen exakt.
fn magnitude(m: f64) -> i32 {
    // Begrenzt auf den Bereich von f64 samt subnormalen Zahlen.
    let mut k = (m.log10().floor() as i32).clamp(-330, 310);
    while k > -330 && power_of_ten(k) > m {
        k -= 1;
    }
    while k < 310 && power_of_ten(k + 1) <= m {
        k += 1;
    }
    k
}

/// Nächster `f64` zu `10^k`.
fn power_of_ten(k: i32) -> f64 {
    format!("1e{k}").parse().unwrap_or(f64::INFINITY)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::decimal::Tick;
    use jiff::civil::date;
    use proptest::prelude::*;

    fn sym(symbol: &str) -> FormulaSymbol {
        FormulaSymbol {
            symbol: symbol.to_owned(),
            exchange: None,
        }
    }

    fn listed(symbol: &str, exchange: &str) -> FormulaSymbol {
        FormulaSymbol {
            symbol: symbol.to_owned(),
            exchange: Some(exchange.to_owned()),
        }
    }

    fn eval(text: &str, values: &[f64]) -> Option<f64> {
        Formula::parse(text)
            .unwrap_or_else(|e| panic!("{text}: {e}"))
            .eval(values)
    }

    /// Eingangskerze (mit Volumen, das in der Formel nicht zählt).
    fn bar(time: i64, open: f64, high: f64, low: f64, close: f64) -> Bar {
        Bar {
            time,
            open,
            high,
            low,
            close,
            volume: 100.0,
        }
    }

    fn flat(time: i64, price: f64) -> Bar {
        bar(time, price, price, price, price)
    }

    /// Formelkerze: Volumen 0.
    fn out(time: i64, open: f64, high: f64, low: f64, close: f64) -> Bar {
        Bar {
            time,
            open,
            high,
            low,
            close,
            volume: 0.0,
        }
    }

    fn out_flat(time: i64, price: f64) -> Bar {
        out(time, price, price, price, price)
    }

    fn zone(name: &str) -> TimeZone {
        TimeZone::get(name).unwrap()
    }

    fn midnight(y: i16, m: i8, d: i8, zone: &TimeZone) -> i64 {
        zone.to_timestamp(date(y, m, d).at(0, 0, 0, 0))
            .unwrap()
            .as_second()
    }

    fn part<'a>(bars: &'a [Bar], zone: &'a TimeZone) -> PartBars<'a> {
        PartBars { bars, zone }
    }

    #[test]
    fn examples_parse_to_their_normal_form() {
        let cases = [
            ("SPY/QQQ", "SPY/QQQ", vec![sym("SPY"), sym("QQQ")]),
            ("es - nq", "ES-NQ", vec![sym("ES"), sym("NQ")]),
            (
                "(aapl + msft) / 2",
                "(AAPL+MSFT)/2",
                vec![sym("AAPL"), sym("MSFT")],
            ),
            ("GLD*10+5", "GLD*10+5", vec![sym("GLD")]),
            ("1/VIX", "1/VIX", vec![sym("VIX")]),
            ("#756733/ES", "#756733/ES", vec![sym("#756733"), sym("ES")]),
            (
                "sap@ibis / spy",
                "SAP@IBIS/SPY",
                vec![listed("SAP", "IBIS"), sym("SPY")],
            ),
            ("0,5*spy", "0.5*SPY", vec![sym("SPY")]),
            ("1.25 * spy", "1.25*SPY", vec![sym("SPY")]),
            ("brk.b / spy", "BRK.B/SPY", vec![sym("BRK.B"), sym("SPY")]),
            ("-es + nq", "-ES+NQ", vec![sym("ES"), sym("NQ")]),
            ("2 * -spy", "2*-SPY", vec![sym("SPY")]),
            ("( (spy) )", "((SPY))", vec![]),
            // Führende Nullen der conId fallen weg: derselbe Kontrakt.
            ("#0756733 - 1", "#756733-1", vec![sym("#756733")]),
            // Leerzeichen jeder Art, auch geschützte.
            ("\u{a0}spy\t/ qqq ", "SPY/QQQ", vec![sym("SPY"), sym("QQQ")]),
        ];
        for (input, text, symbols) in cases {
            if symbols.is_empty() {
                // `((SPY))` ist keine Formel; der Fall prüft nur, dass
                // Klammern allein kein Rechenzeichen sind.
                assert_eq!(Formula::parse(input), Err(FormulaError::NotAFormula));
                continue;
            }
            let f = Formula::parse(input).unwrap_or_else(|e| panic!("{input}: {e}"));
            assert_eq!(f.text(), text, "{input}");
            assert_eq!(f.symbols(), symbols.as_slice(), "{input}");
            assert_eq!(Formula::parse(f.text()), Ok(f.clone()), "Rundweg {input}");
        }
    }

    #[test]
    fn a_ticker_used_twice_counts_once() {
        let f = Formula::parse("SPY/spy").unwrap();
        assert_eq!(f.text(), "SPY/SPY");
        assert_eq!(f.symbols(), [sym("SPY")]);
        assert_eq!(f.eval(&[4.0]), Some(1.0));
        // Mit Börse ist es ein anderer Ticker.
        let f = Formula::parse("SPY - SPY@ARCA").unwrap();
        assert_eq!(f.symbols(), [sym("SPY"), listed("SPY", "ARCA")]);
        assert_eq!(f.eval(&[5.0, 3.0]), Some(2.0));
        // Reihenfolge des ersten Auftretens.
        let f = Formula::parse("QQQ*(SPY+QQQ)/IWM").unwrap();
        assert_eq!(f.symbols(), [sym("QQQ"), sym("SPY"), sym("IWM")]);
        assert_eq!(f.eval(&[2.0, 4.0, 3.0]), Some(4.0));
    }

    #[test]
    fn precedence_parentheses_and_unary_minus() {
        assert_eq!(eval("SPY+2*3", &[1.0]), Some(7.0));
        assert_eq!(eval("(SPY+2)*3", &[1.0]), Some(9.0));
        assert_eq!(eval("SPY-QQQ-1", &[10.0, 3.0]), Some(6.0));
        assert_eq!(eval("SPY-(QQQ-1)", &[10.0, 3.0]), Some(8.0));
        assert_eq!(eval("SPY/QQQ/2", &[8.0, 2.0]), Some(2.0));
        assert_eq!(eval("SPY/QQQ*2", &[8.0, 2.0]), Some(8.0));
        assert_eq!(eval("SPY-QQQ*2", &[10.0, 3.0]), Some(4.0));
        assert_eq!(eval("-ES+NQ", &[5.0, 7.0]), Some(2.0));
        assert_eq!(eval("2*-SPY", &[3.0]), Some(-6.0));
        assert_eq!(eval("-SPY*2+1", &[3.0]), Some(-5.0));
        assert_eq!(eval("SPY--QQQ", &[3.0, 4.0]), Some(7.0));
        assert_eq!(eval("SPY+-QQQ", &[3.0, 4.0]), Some(-1.0));
        assert_eq!(eval("-(SPY-QQQ)", &[3.0, 4.0]), Some(1.0));
        assert_eq!(eval("--SPY", &[3.0]), Some(3.0));
        assert_eq!(eval("((SPY))*((2))", &[3.0]), Some(6.0));
        assert_eq!(eval("GLD*10+5", &[180.0]), Some(1805.0));
        assert_eq!(eval("(AAPL+MSFT)/2", &[200.0, 400.0]), Some(300.0));
        assert_eq!(eval("0,5*SPY", &[600.0]), Some(300.0));
        assert_eq!(eval("1/VIX", &[20.0]), Some(0.05));
        assert_eq!(eval("ES-NQ", &[6000.0, 21000.0]), Some(-15000.0));
        assert_eq!(eval("#756733/ES", &[600.0, 6000.0]), Some(0.1));
    }

    #[test]
    fn division_by_zero_and_bad_values_give_none() {
        assert_eq!(eval("SPY/QQQ", &[1.0, 0.0]), None);
        assert_eq!(eval("SPY/QQQ", &[1.0, -0.0]), None);
        assert_eq!(eval("SPY/(QQQ-2)", &[1.0, 2.0]), None);
        assert_eq!(eval("1/(SPY-SPY)", &[5.0]), None);
        // Null im Zähler ist erlaubt.
        assert_eq!(eval("SPY/QQQ", &[0.0, 2.0]), Some(0.0));
        // Nicht endlich.
        assert_eq!(eval("SPY*QQQ", &[1e200, 1e200]), None);
        assert_eq!(eval("SPY+1", &[f64::NAN]), None);
        assert_eq!(eval("SPY+1", &[f64::INFINITY]), None);
        // Falsche Länge.
        assert_eq!(eval("SPY/QQQ", &[1.0]), None);
        assert_eq!(eval("SPY/QQQ", &[1.0, 2.0, 3.0]), None);
        assert_eq!(eval("SPY/QQQ", &[]), None);
    }

    #[test]
    fn errors_name_the_reason() {
        use FormulaError::*;
        let cases = [
            ("SPY", NotAFormula),
            ("spy@arca", NotAFormula),
            ("5", NotAFormula),
            ("(SPY)", NotAFormula),
            ("", NotAFormula),
            ("   ", NotAFormula),
            ("5+5", NoSymbol),
            ("-5", NoSymbol),
            ("(1,5*2)/3", NoSymbol),
            ("SPY+", UnexpectedEnd),
            ("SPY*-", UnexpectedEnd),
            ("(", UnexpectedEnd),
            ("(SPY", Unbalanced),
            ("SPY)", Unbalanced),
            ("(SPY+QQQ))/2", Unbalanced),
            ("((SPY+QQQ)/2", Unbalanced),
            ("2SPY", Unexpected { at: 1, found: 'S' }),
            ("2 spy", Unexpected { at: 2, found: 's' }),
            ("SPY QQQ", Unexpected { at: 4, found: 'Q' }),
            ("SPY(QQQ)", Unexpected { at: 3, found: '(' }),
            ("(SPY)(QQQ)", Unexpected { at: 5, found: '(' }),
            ("SPY 2", Unexpected { at: 4, found: '2' }),
            ("+SPY", Unexpected { at: 0, found: '+' }),
            ("SPY*/QQQ", Unexpected { at: 4, found: '/' }),
            ("SPY*+QQQ", Unexpected { at: 4, found: '+' }),
            ("()", Unexpected { at: 1, found: ')' }),
            ("(SPY+)", Unexpected { at: 5, found: ')' }),
            ("SPY+$", Unexpected { at: 4, found: '$' }),
            ("SPY/QQQ;", Unexpected { at: 7, found: ';' }),
            ("ÄPY/QQQ", Unexpected { at: 0, found: 'Ä' }),
            (
                "SPY−QQQ",
                Unexpected {
                    at: 3, found: '−'
                },
            ),
            // Stelle in Zeichen, nicht in Bytes.
            ("\u{a0}2SPY", Unexpected { at: 2, found: 'S' }),
            // Der erste Fehler von links zählt.
            ("2SPY+$", Unexpected { at: 1, found: 'S' }),
            ("SPY@/QQQ", Unexpected { at: 4, found: '/' }),
            ("SPY/QQQ@", UnexpectedEnd),
            ("SPY@IBIS@X/QQQ", Unexpected { at: 8, found: '@' }),
            ("#/SPY", Unexpected { at: 1, found: '/' }),
            ("#ab/SPY", Unexpected { at: 1, found: 'a' }),
            ("#123@SMART/SPY", Unexpected { at: 4, found: '@' }),
            ("SPY/#", UnexpectedEnd),
            ("1e5*SPY", Unexpected { at: 1, found: 'e' }),
            (".5*SPY", Unexpected { at: 0, found: '.' }),
            ("1./SPY", BadNumber),
            ("1,/SPY", BadNumber),
            ("1, 5*SPY", BadNumber),
            ("1.2.3*SPY", BadNumber),
            ("#1234567890123456789/SPY", BadNumber),
            ("A+B+C+D+E+F+G", TooManySymbols),
        ];
        for (input, expected) in cases {
            assert_eq!(Formula::parse(input), Err(expected), "{input:?}");
        }
    }

    #[test]
    fn six_tickers_are_the_limit() {
        assert_eq!(MAX_FORMULA_SYMBOLS, 6);
        assert_eq!(Formula::parse("A+B+C+D+E+F").unwrap().symbols().len(), 6);
        // Wiederholte zählen einmal.
        assert_eq!(
            Formula::parse("A+B+C+D+E+F-A*B").unwrap().symbols().len(),
            6
        );
        assert_eq!(
            Formula::parse("(A+B+C)/(D+E+F+G)"),
            Err(FormulaError::TooManySymbols)
        );
    }

    #[test]
    fn errors_read_as_short_german_texts() {
        use FormulaError::*;
        assert_eq!(TooManySymbols.to_string(), "höchstens 6 Ticker je Formel");
        assert_eq!(
            Unexpected { at: 1, found: 'S' }.to_string(),
            "unerwartetes „S“ an Stelle 2"
        );
        for e in [NotAFormula, NoSymbol, UnexpectedEnd, Unbalanced, BadNumber] {
            assert!(!e.to_string().is_empty(), "{e:?}");
        }
        let boxed: Box<dyn std::error::Error> = Box::new(NoSymbol);
        assert_eq!(boxed.to_string(), "Formel ohne Ticker");
    }

    #[test]
    fn looks_like_tells_formulas_from_other_input() {
        for yes in [
            "SPY/QQQ",
            "ES-NQ",
            " (AAPL+MSFT)/2 ",
            "GLD*10+5",
            "1/VIX",
            "#756733/ES",
            "SAP@IBIS/SPY",
            "(SPY",
            "SPY+",
            "-SPY",
            "SPY)",
        ] {
            assert!(Formula::looks_like(yes), "{yes:?}");
        }
        for no in [
            "SPY",
            "spy",
            "/sma 50",
            "  /bb 20 2,5",
            "/macd 12 26 9",
            "5",
            "1h",
            "2x2",
            "#756733",
            // Gruppen der Watchlist dürfen `-` enthalten.
            "#Ideen",
            "#Ideen-2",
            "",
            "SAP@IBIS",
            "BRK.B",
        ] {
            assert!(!Formula::looks_like(no), "{no:?}");
        }
    }

    #[test]
    fn intraday_keeps_only_common_times() {
        let ny = zone("America/New_York");
        let spy = [
            flat(0, 10.0),
            flat(60, 11.0),
            flat(120, 12.0),
            flat(180, 13.0),
        ];
        let qqq = [flat(0, 5.0), flat(120, 4.0), flat(180, 2.0), flat(240, 1.0)];
        let f = Formula::parse("SPY/QQQ").unwrap();
        let got = combine(&f, &[part(&spy, &ny), part(&qqq, &ny)], BarSize::M1, &ny);
        assert_eq!(
            got,
            vec![out_flat(0, 2.0), out_flat(120, 3.0), out_flat(180, 6.5)]
        );
        // Ein Teil ohne Kerzen: keine Formelkerze.
        assert!(combine(&f, &[part(&spy, &ny), part(&[], &ny)], BarSize::M1, &ny).is_empty());
    }

    #[test]
    fn formula_bars_may_be_negative_and_high_low_span_all_four() {
        let chicago = zone("America/Chicago");
        let es = [bar(60, 6000.0, 6010.0, 5990.0, 6005.0)];
        let nq = [bar(60, 21000.0, 21050.0, 20950.0, 21020.0)];
        let f = Formula::parse("ES-NQ").unwrap();
        let got = combine(
            &f,
            &[part(&es, &chicago), part(&nq, &chicago)],
            BarSize::M5,
            &chicago,
        );
        // Hochs minus Hochs ist hier tiefer als Tiefs minus Tiefs.
        assert_eq!(got, vec![out(60, -15000.0, -14960.0, -15040.0, -15015.0)]);
    }

    #[test]
    fn division_turns_high_and_low_around() {
        let ny = zone("America/New_York");
        let vix = [bar(0, 20.0, 25.0, 16.0, 22.0)];
        let f = Formula::parse("1/VIX").unwrap();
        let got = combine(&f, &[part(&vix, &ny)], BarSize::M1, &ny);
        assert_eq!(got, vec![out(0, 0.05, 0.0625, 0.04, 1.0 / 22.0)]);
    }

    #[test]
    fn bars_without_a_value_drop_out() {
        let ny = zone("America/New_York");
        let spy = [flat(0, 10.0), flat(60, 11.0), flat(120, 12.0)];
        let qqq = [flat(0, 5.0), flat(60, 11.0), flat(120, 4.0)];
        let f = Formula::parse("1/(SPY-QQQ)").unwrap();
        let got = combine(&f, &[part(&spy, &ny), part(&qqq, &ny)], BarSize::M1, &ny);
        assert_eq!(got, vec![out_flat(0, 0.2), out_flat(120, 0.125)]);
        // Nur ein Feld ohne Wert genügt.
        let qqq = [bar(0, 5.0, 10.0, 5.0, 5.0)];
        let spy = [bar(0, 10.0, 10.0, 10.0, 10.0)];
        let got = combine(&f, &[part(&spy, &ny), part(&qqq, &ny)], BarSize::M1, &ny);
        assert!(got.is_empty());
    }

    #[test]
    fn parts_must_match_the_symbols() {
        let ny = zone("America/New_York");
        let spy = [flat(0, 10.0)];
        let f = Formula::parse("SPY/QQQ").unwrap();
        assert!(combine(&f, &[part(&spy, &ny)], BarSize::M1, &ny).is_empty());
        assert!(
            combine(
                &f,
                &[part(&spy, &ny), part(&spy, &ny), part(&spy, &ny)],
                BarSize::M1,
                &ny
            )
            .is_empty()
        );
    }

    #[test]
    fn daily_bars_match_by_date_in_their_own_zone() {
        let chicago = zone("America/Chicago");
        let ny = zone("America/New_York");
        let es = [
            flat(midnight(2026, 12, 7, &chicago), 6000.0),
            flat(midnight(2026, 12, 8, &chicago), 6010.0),
            flat(midnight(2026, 12, 9, &chicago), 6020.0),
        ];
        let spy = [
            flat(midnight(2026, 12, 8, &ny), 601.0),
            flat(midnight(2026, 12, 9, &ny), 602.0),
            flat(midnight(2026, 12, 10, &ny), 603.0),
        ];
        // Dieselben Tage stehen eine Stunde auseinander.
        assert_eq!(
            midnight(2026, 12, 8, &chicago) - midnight(2026, 12, 8, &ny),
            3600
        );
        let f = Formula::parse("ES/SPY").unwrap();
        let parts = [part(&es, &chicago), part(&spy, &ny)];
        let got = combine(&f, &parts, BarSize::D1, &ny);
        assert_eq!(
            got,
            vec![
                out_flat(midnight(2026, 12, 8, &ny), 6010.0 / 601.0),
                out_flat(midnight(2026, 12, 9, &ny), 6020.0 / 602.0),
            ]
        );
        // Zielzone Chicago: Mitternacht dort.
        let got = combine(&f, &parts, BarSize::D1, &chicago);
        let times: Vec<i64> = got.iter().map(|b| b.time).collect();
        assert_eq!(
            times,
            [
                midnight(2026, 12, 8, &chicago),
                midnight(2026, 12, 9, &chicago)
            ]
        );
        // Nach Zeitstempeln gäbe es keine gemeinsame Kerze.
        assert!(combine(&f, &parts, BarSize::H1, &ny).is_empty());
    }

    #[test]
    fn weekly_bars_match_on_monday() {
        let chicago = zone("America/Chicago");
        let berlin = zone("Europe/Berlin");
        let ny = zone("America/New_York");
        // Montage 2026-11-30 und 2026-12-07.
        let es = [
            flat(midnight(2026, 11, 30, &chicago), 6000.0),
            flat(midnight(2026, 12, 7, &chicago), 6100.0),
        ];
        let sap = [
            flat(midnight(2026, 11, 23, &berlin), 200.0),
            flat(midnight(2026, 11, 30, &berlin), 210.0),
            flat(midnight(2026, 12, 7, &berlin), 220.0),
        ];
        let f = Formula::parse("ES-SAP@IBIS").unwrap();
        let got = combine(
            &f,
            &[part(&es, &chicago), part(&sap, &berlin)],
            BarSize::W1,
            &ny,
        );
        assert_eq!(
            got,
            vec![
                out_flat(midnight(2026, 11, 30, &ny), 5790.0),
                out_flat(midnight(2026, 12, 7, &ny), 5880.0),
            ]
        );
    }

    #[test]
    fn change_between_names_every_case() {
        let a = out_flat(0, 1.0);
        let b = out_flat(60, 2.0);
        let c = out_flat(120, 3.0);
        let b2 = Bar { close: 2.5, ..b };
        assert_eq!(change_between(&[a, b], &[a, b]), None);
        assert_eq!(change_between(&[], &[]), None);
        // Nur die letzte neu, gleiche Zeit.
        assert_eq!(change_between(&[a, b], &[a, b2]), Some(Change::LastBar));
        assert_eq!(
            change_between(&[a], &[out_flat(0, 1.5)]),
            Some(Change::LastBar)
        );
        // Genau eine dazu, alles davor gleich.
        assert_eq!(change_between(&[a, b], &[a, b, c]), Some(Change::Appended));
        assert_eq!(change_between(&[], &[a]), Some(Change::Appended));
        // Eine dazu, aber die vorige geändert.
        assert_eq!(change_between(&[a, b], &[a, b2, c]), Some(Change::Full));
        // Letzte mit anderer Zeit.
        let moved = Bar { time: 90, ..b };
        assert_eq!(change_between(&[a, b], &[a, moved]), Some(Change::Full));
        // Frühere geändert.
        let a2 = Bar { open: 1.5, ..a };
        assert_eq!(change_between(&[a, b], &[a2, b]), Some(Change::Full));
        // Zwei dazu, eine weg, alles weg, vorne eine dazu.
        let d = out_flat(180, 4.0);
        assert_eq!(change_between(&[a], &[a, b, c]), Some(Change::Full));
        assert_eq!(change_between(&[a, b], &[a]), Some(Change::Full));
        assert_eq!(change_between(&[a, b], &[]), Some(Change::Full));
        assert_eq!(change_between(&[b, c], &[a, b, c]), Some(Change::Full));
        assert_eq!(change_between(&[a, b, c], &[b, c, d]), Some(Change::Full));
    }

    fn closes(values: &[f64]) -> Vec<Bar> {
        values
            .iter()
            .enumerate()
            .map(|(i, &c)| out_flat(i as i64 * 60, c))
            .collect()
    }

    #[test]
    fn tick_follows_the_parts_and_the_size_of_the_values() {
        // SPY/QQQ um 1,2: vier Stellen.
        assert_eq!(
            formula_tick(&[0.01, 0.01], &closes(&[1.19, 1.21, 1.2])),
            0.0001
        );
        // ES−NQ um −15000: der Tick der Teile.
        assert_eq!(
            formula_tick(&[0.25, 0.25], &closes(&[-15000.0, -15010.25, -14990.5])),
            0.25
        );
        // (AAPL+MSFT)/2 um 300.
        assert_eq!(
            formula_tick(&[0.01, 0.01], &closes(&[300.0, 299.5, 301.0])),
            0.01
        );
        // Ohne Kerzen oder bei Median 0 der kleinste Tick der Teile.
        assert_eq!(formula_tick(&[0.25, 0.01], &[]), 0.01);
        assert_eq!(formula_tick(&[0.25], &closes(&[0.0, 0.0, 1.0])), 0.25);
        // Median, kein Mittel: Ausreißer zählen nicht.
        assert_eq!(
            formula_tick(&[1.0], &closes(&[1.2, 1.3, 1.25, 1e9, 1.22])),
            0.0001
        );
        // Gerade Anzahl: Mitte der beiden mittleren (10, nicht 9).
        assert_eq!(formula_tick(&[1.0], &closes(&[11.0, 9.0])), 0.001);
        // Genau eine Zehnerpotenz.
        assert_eq!(formula_tick(&[1.0], &closes(&[1000.0])), 0.1);
        assert_eq!(formula_tick(&[1.0], &closes(&[0.001])), 1e-7);
        assert_eq!(formula_tick(&[1.0], &closes(&[0.00999])), 1e-7);
        // Untergrenze.
        assert_eq!(formula_tick(&[1e-12], &[]), 1e-8);
        assert_eq!(formula_tick(&[1.0], &closes(&[1e-9])), 1e-8);
        // Ungültige Ticks zählen nicht; ohne Ticks die Zehnerpotenz.
        assert_eq!(
            formula_tick(&[0.0, -0.01, f64::NAN, f64::INFINITY], &closes(&[1.2])),
            0.0001
        );
        // Gar nichts bekannt.
        assert_eq!(formula_tick(&[], &[]), 0.01);
        // Als Tick lesbar.
        for t in [
            formula_tick(&[0.01], &closes(&[1.2])),
            formula_tick(&[1.0], &closes(&[0.004])),
            formula_tick(&[1.0], &closes(&[12_345_678.0])),
        ] {
            assert!(Tick::of(t).is_some(), "{t}");
        }
        assert_eq!(
            Tick::of(formula_tick(&[0.01], &closes(&[1.2]))).map(|t| t.decimals()),
            Some(4)
        );
    }

    #[test]
    fn value_tick_uses_one_value_instead_of_the_median() {
        // Die drei Beispiele mit einem Kurs statt der Kerzen.
        assert_eq!(value_tick(&[0.01, 0.01], 1.2), 0.0001);
        assert_eq!(value_tick(&[0.25, 0.25], -15000.0), 0.25);
        assert_eq!(value_tick(&[0.01, 0.01], 300.0), 0.01);
        // Wert 0 oder nicht endlich: kleinster Teil-Tick, ohne Teile 0,01.
        assert_eq!(value_tick(&[0.25, 0.05], 0.0), 0.05);
        assert_eq!(value_tick(&[0.25], -0.0), 0.25);
        assert_eq!(value_tick(&[0.25], f64::NAN), 0.25);
        assert_eq!(value_tick(&[0.25], f64::NEG_INFINITY), 0.25);
        assert_eq!(value_tick(&[], 0.0), 0.01);
        assert_eq!(value_tick(&[], f64::NAN), 0.01);
        // Ohne Teile die Zehnerpotenz.
        assert_eq!(value_tick(&[], 1.2), 0.0001);
        // Dieselbe Regel wie `formula_tick` mit einer Kerze.
        for v in [1.2, -15000.0, 300.0, 0.0, 0.004, 1e-9, 7.5e7] {
            assert_eq!(
                value_tick(&[0.01, 0.25], v),
                formula_tick(&[0.01, 0.25], &closes(&[v])),
                "{v}"
            );
        }
        // Untergrenze.
        assert_eq!(value_tick(&[1e-12], 0.0), 1e-8);
        assert_eq!(value_tick(&[], 1e-9), 1e-8);
        // Ticks mit zu vielen Stellen für `Tick::of` zählen nicht.
        let odd = 0.1 + 0.2;
        assert!(Tick::of(odd).is_none());
        assert_eq!(value_tick(&[odd], 1e6), 100.0);
        assert_eq!(value_tick(&[odd], 0.0), 0.01);
        // Jedes Ergebnis ist als Tick lesbar, auch an den Rändern von f64.
        let empty: &[f64] = &[];
        for (ticks, v) in [
            (empty, 1e300),
            (empty, f64::MAX),
            (empty, f64::MIN_POSITIVE),
            (empty, 5e-324),
            (&[1e-20][..], 1.0),
            (&[1e-20][..], 0.0),
            (&[0.03125][..], 110.0),
        ] {
            let t = value_tick(ticks, v);
            assert!(t >= 1e-8, "{ticks:?} {v}: {t}");
            assert!(Tick::of(t).is_some(), "{ticks:?} {v}: {t}");
            let t = formula_tick(ticks, &closes(&[v]));
            assert!(Tick::of(t).is_some(), "{ticks:?} {v}: {t}");
        }
    }

    proptest! {
        /// Formelkerzen stehen nur zu Zeiten, die alle Teile haben, und
        /// steigen streng; ohne Division durch 0 fehlt keine.
        #[test]
        fn combined_times_are_common_and_strictly_rising(
            a in prop::collection::btree_set(0i64..120, 0..80),
            b in prop::collection::btree_set(0i64..120, 0..80),
            c in prop::collection::btree_set(0i64..120, 0..80),
            prices in prop::collection::vec(1u8..6, 120),
        ) {
            let ny = zone("America/New_York");
            let bars = |set: &BTreeSet<i64>, shift: f64| -> Vec<Bar> {
                set.iter()
                    .map(|&i| {
                        let p = f64::from(prices[i as usize]) + shift;
                        bar(i * 300, p, p + 1.0, p - 0.5, p)
                    })
                    .collect()
            };
            let (sa, sb, sc) = (bars(&a, 0.0), bars(&b, 1.0), bars(&c, 0.0));
            let common: BTreeSet<i64> = a
                .intersection(&b)
                .copied()
                .collect::<BTreeSet<_>>()
                .intersection(&c)
                .map(|i| i * 300)
                .collect();

            let all = Formula::parse("SPY-QQQ+IWM").unwrap();
            let got = combine(
                &all,
                &[part(&sa, &ny), part(&sb, &ny), part(&sc, &ny)],
                BarSize::M5,
                &ny,
            );
            let times: Vec<i64> = got.iter().map(|b| b.time).collect();
            prop_assert_eq!(times, common.iter().copied().collect::<Vec<_>>());

            // Mit möglicher Division durch 0: Teilmenge.
            let ratio = Formula::parse("SPY/(QQQ-1-IWM)").unwrap();
            let got = combine(
                &ratio,
                &[part(&sa, &ny), part(&sb, &ny), part(&sc, &ny)],
                BarSize::M5,
                &ny,
            );
            for w in got.windows(2) {
                prop_assert!(w[0].time < w[1].time);
            }
            for bar in &got {
                prop_assert!(common.contains(&bar.time));
                prop_assert!(bar.low <= bar.open && bar.low <= bar.close);
                prop_assert!(bar.open <= bar.high && bar.close <= bar.high);
                prop_assert_eq!(bar.volume, 0.0);
            }
        }

        /// Tageskerzen in zwei Zonen: je gemeinsamem Datum eine Kerze zur
        /// Mitternacht der Zielzone.
        #[test]
        fn daily_bars_meet_on_common_dates(
            a in prop::collection::btree_set(0i32..60, 0..40),
            b in prop::collection::btree_set(0i32..60, 0..40),
        ) {
            let chicago = zone("America/Chicago");
            let ny = zone("America/New_York");
            // Über den Wechsel der Sommerzeit im März.
            let first = date(2026, 2, 20);
            let day = |i: i32| first.checked_add(jiff::Span::new().days(i)).unwrap();
            let at = |i: i32, z: &TimeZone| {
                z.to_timestamp(day(i).at(0, 0, 0, 0)).unwrap().as_second()
            };
            let es: Vec<Bar> = a.iter().map(|&i| flat(at(i, &chicago), 6000.0)).collect();
            let spy: Vec<Bar> = b.iter().map(|&i| flat(at(i, &ny), 600.0)).collect();
            let f = Formula::parse("ES/SPY").unwrap();
            let got = combine(&f, &[part(&es, &chicago), part(&spy, &ny)], BarSize::D1, &ny);
            let expected: Vec<Bar> = a
                .intersection(&b)
                .map(|&i| out_flat(at(i, &ny), 10.0))
                .collect();
            prop_assert_eq!(got, expected);
        }
    }
}
