//! Nur lesende Begleiter. Bereits geöffnete Charts haben Vorrang. Andere
//! Kerzengrößen laufen kurz an derselben Hub-Verbindung, ohne Fenster,
//! Änderungen am gespeicherten Raster, Alarmquellen oder weitere TWS-Clients.

use super::panel::{Action, Page};
use super::*;
use crate::mobile::{
    Helper, MAX_GRID, Query, Series, overview,
    server::{Event, Server},
    tailscale::{self, Ready, Tunnel},
};

mod panel_view;
pub(super) use panel_view::Panel;

const IDLE: Duration = Duration::from_secs(45);
const RETRY: Duration = Duration::from_secs(30);
const CHECK: Duration = Duration::from_secs(10);
const MOBILE_STREAMS: usize = 6;
/// Die erste Antwort kann schon vorhandene Charts zeigen. Weitere Reihen
/// rollen in kleinen Gruppen an, ohne einen Verbindungssturm auszulösen.
const GRID_STARTS: usize = 4;
const GRID_PENDING: &str = "Raster wird geladen";
const MIN_HOLD: Duration = Duration::from_secs(3);
const POWER_ERROR: &str = "Wachhalten nicht aktiv. Ruhezustand am Mac prüfen.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Command {
    Pair,
    Power,
    Depot,
    Devices(usize),
    Share(usize),
    Done,
    Revoke,
    Confirm,
    Cancel,
}

pub(super) struct Lease {
    pub pane: Pane,
    expires: Instant,
    grid: bool,
}

struct Session {
    tunnel: Tunnel,
    server: Server,
    awake: Option<Helper>,
}

impl Session {
    fn power(&mut self, toggle: bool) -> Result<(), &'static str> {
        let mut auth = self.server.access.lock().map_err(|_| POWER_ERROR)?;
        let enabled = auth.keep_awake() != toggle;
        if !enabled || auth.count() > 0 {
            let child = enabled
                .then(Helper::keep_awake)
                .transpose()
                .map_err(|_| POWER_ERROR)?;
            if toggle {
                auth.set_keep_awake(enabled)
                    .map_err(|_| "Einstellung nicht gespeichert.")?;
            }
            self.awake = child;
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Mobile {
    session: Option<Session>,
    pub leases: Vec<Lease>,
    watching_until: Option<Instant>,
    check: Option<Instant>,
    starting: bool,
    remembered: bool,
    pending_pair: bool,
    device_page: Option<usize>,
    confirm: bool,
    notice: Option<&'static str>,
    code_until: Option<Instant>,
    qr: Option<Rc<qrcodegen::QrCode>>,
}

impl Mobile {
    pub fn watching(&self) -> bool {
        self.watching_until.is_some()
    }

    fn issue(&mut self) {
        let Some(s) = &self.session else { return };
        let Ok(mut auth) = s.server.access.lock() else {
            return;
        };
        let now = Instant::now();
        self.notice = auth.issue(now).err();
        if let Some((code, until)) = auth.challenge(now) {
            self.code_until = Some(until);
            let link = format!("kerzenwatch://pair?host={}&code={code}", s.tunnel.host);
            self.qr = qrcodegen::QrCode::encode_text(&link, qrcodegen::QrCodeEcc::Medium)
                .ok()
                .map(Rc::new);
        }
    }

    fn cancel(&mut self) {
        self.pending_pair = false;
        self.device_page = None;
        self.confirm = false;
        self.qr = None;
        self.code_until = None;
        if let Some(s) = &self.session
            && let Ok(mut auth) = s.server.access.lock()
        {
            auth.cancel();
            self.remembered = auth.count() > 0;
        }
        if !self.remembered {
            self.session = None;
            self.check = None;
        }
    }

    fn trim(&mut self, now: Instant, capacity: usize) -> bool {
        let old = self.leases.len();
        self.leases.retain(|l| l.expires > now);
        while self.leases.iter().map(|l| l.pane.streams()).sum::<usize>() > capacity {
            if let Some((i, _)) = self
                .leases
                .iter()
                .enumerate()
                .min_by_key(|(_, l)| (!l.grid, l.expires))
            {
                self.leases.swap_remove(i);
            }
        }
        old != self.leases.len()
    }

    /// Bei schnellem Durchblättern nicht laufend gerade angelegte Worker
    /// verwerfen und neu starten. Lokale Fenster haben immer Vorrang.
    fn reserve(
        &mut self,
        now: Instant,
        slots: usize,
        need: usize,
        grid: bool,
    ) -> Result<(), &'static str> {
        let pool = if grid { MAX_GRID } else { MOBILE_STREAMS };
        if need > slots.min(pool) {
            return Err("Alle Chartplätze am Mac sind belegt.");
        }
        let mut used = need;
        let mut pool_used = need;
        let mut older = vec![];
        for (index, lease) in self.leases.iter().enumerate() {
            let count = lease.pane.streams();
            used += count;
            if lease.grid == grid {
                pool_used += count;
            }
            // Raster dürfen nie aktive Einzelabrufe vom iPhone verdrängen.
            if (!grid || lease.grid)
                && lease.expires.saturating_duration_since(now) <= IDLE - MIN_HOLD
            {
                older.push((index, lease.expires, count, lease.grid == grid));
            }
        }
        if used <= slots && pool_used <= pool {
            return Ok(());
        }
        older.sort_by_key(|&(_, expires, _, same)| (!same, expires));
        let mut release = vec![];
        for (index, _, count, same) in older {
            if same {
                pool_used -= count;
            }
            used -= count;
            release.push(index);
            if used <= slots && pool_used <= pool {
                release.sort_unstable();
                for index in release.into_iter().rev() {
                    self.leases.swap_remove(index);
                }
                return Ok(());
            }
        }
        Err("Der Mac lädt weitere Charts. Neuer Versuch in wenigen Sekunden.")
    }
}

impl App {
    pub fn restore_mobile(&mut self) {
        if tailscale::path().is_some_and(|p| p.is_file()) {
            self.mobile.remembered = true;
            self.start_mobile();
        }
    }

    fn start_mobile(&mut self) {
        if self.mobile.starting || self.mobile.session.is_some() {
            return;
        }
        self.mobile.starting = true;
        self.mobile.check = None;
        self.mobile.notice = None;
        let proxy = self.proxy.clone();
        if std::thread::Builder::new()
            .name("mobil-serve".into())
            .spawn(move || {
                let _ = proxy.send_event(UserEvent::MobileReady(tailscale::connect()));
            })
            .is_err()
        {
            self.mobile_ready(Err("Tailscale konnte nicht gestartet werden."));
        }
    }

    pub(super) fn mobile_ready(&mut self, ready: Result<Box<Ready>, &'static str>) {
        self.mobile.starting = false;
        if !(self.mobile.pending_pair || self.mobile.remembered) {
            return;
        }
        let proxy = self.proxy.clone();
        let result = ready.and_then(|ready| {
            let Ready {
                listener,
                tunnel,
                access,
            } = *ready;
            let server = Server::start(listener, access, move |event| {
                let _ = proxy.send_event(UserEvent::Mobile(event));
            })
            .map_err(|_| "Lokaler Zugriff nicht verfügbar.")?;
            Ok(Session {
                server,
                tunnel,
                awake: None,
            })
        });
        match result {
            Ok(mut session) => {
                self.mobile.notice = session.power(false).err();
                self.mobile.session = Some(session);
                self.mobile.check = Some(Instant::now() + CHECK);
                if self.mobile.pending_pair {
                    self.mobile.issue();
                }
            }
            Err(error) => {
                self.mobile.notice = Some(error);
                self.mobile.check = self.mobile.remembered.then(|| Instant::now() + RETRY);
            }
        }
        self.mobile.pending_pair = false;
        self.refresh_mobile_panel();
    }

    pub(super) fn mobile_command(&mut self, command: Command) {
        match command {
            Command::Depot | Command::Share(_) => {
                if let Some(session) = self.mobile.session.as_mut()
                    && let Ok(mut auth) = session.server.access.lock()
                {
                    if command == Command::Depot && auth.count() > 1 {
                        self.mobile.device_page = Some(0);
                        self.mobile.notice = None;
                    } else {
                        let number = match command {
                            Command::Share(n) => n,
                            _ => 1,
                        };
                        self.mobile.notice = auth
                            .toggle_depot_for(number)
                            .err()
                            .map(|_| "Depotfreigabe nicht gespeichert.");
                    }
                }
            }
            Command::Devices(page) => self.mobile.device_page = Some(page),
            Command::Done => {
                self.mobile.device_page = None;
                self.mobile.notice = None;
            }
            Command::Power => {
                if let Some(session) = self.mobile.session.as_mut() {
                    self.mobile.notice = session.power(true).err();
                }
            }
            Command::Pair if !self.mobile.starting => {
                if self.mobile.session.is_some() {
                    self.mobile.issue();
                } else {
                    self.mobile.pending_pair = true;
                    self.start_mobile();
                }
            }
            Command::Revoke => {
                if let Some(s) = &self.mobile.session
                    && let Ok(mut auth) = s.server.access.lock()
                {
                    auth.cancel();
                }
                self.mobile.qr = None;
                self.mobile.code_until = None;
                self.mobile.confirm = true;
            }
            Command::Cancel => self.mobile.confirm = false,
            Command::Confirm if self.mobile.confirm => {
                let deleted = if let Some(s) = self.mobile.session.as_ref() {
                    s.server
                        .access
                        .lock()
                        .is_ok_and(|mut a| a.revoke_all().is_ok())
                } else {
                    tailscale::path()
                        .is_some_and(|p| !p.exists() || std::fs::remove_file(p).is_ok())
                };
                self.mobile = Mobile::default();
                if !deleted {
                    self.mobile.remembered = true;
                    self.mobile.notice =
                        Some("Zugriff gestoppt. mobil.json vor Neustart entfernen.");
                }
                self.sync_weekend_charts();
                self.sync_market();
            }
            _ => {}
        }
        self.refresh_mobile_panel();
    }

    pub(super) fn mobile_panel_closed(&mut self) {
        if !self
            .windows
            .iter()
            .any(|w| w.dashboard.page == Some(Page::Mobile))
        {
            self.mobile.cancel();
        }
    }

    fn refresh_mobile_panel(&mut self) {
        for w in &mut self.windows {
            if w.dashboard.page == Some(Page::Mobile) {
                w.dashboard.hits = panel::Hits::default();
                w.want_frame();
            }
        }
    }

    pub(super) fn mobile_event(&mut self, event: Event) {
        if self.mobile.session.is_none() {
            return;
        }
        match event {
            Event::PairingChanged => {
                if let Some(s) = &self.mobile.session
                    && let Ok(a) = s.server.access.lock()
                {
                    self.mobile.remembered = a.count() > 0;
                    if a.challenge(Instant::now()).is_none() {
                        self.mobile.qr = None;
                        self.mobile.code_until = None;
                    }
                }
                self.refresh_mobile_panel();
            }
            Event::Read(query, reply) => {
                if reply.is_closed() {
                    return;
                }
                let now = Instant::now();
                if self.mobile.watching_until.replace(now + IDLE).is_none() {
                    self.sync_market();
                }
                let (mut snapshot, items) = overview(
                    &self.watchlist,
                    self.windows.iter().flat_map(|w| &w.panes),
                    &query,
                );
                let grid = !query.grid.is_empty();
                if let Some(interval) = query.interval {
                    // Bereits gelieferte Kacheln vor der Platzvergabe schützen,
                    // auch bei einer neuen Seite mit überlappenden Symbolen.
                    if grid {
                        for lease in &mut self.mobile.leases {
                            if lease.pane.bar_size() == Some(interval)
                                && lease
                                    .pane
                                    .current_item()
                                    .is_some_and(|it| items.contains(&it))
                            {
                                lease.expires = now + IDLE;
                            }
                        }
                    }
                    if items.is_empty() && query.symbol.is_some() {
                        snapshot.note = Some("Symbol am Mac nicht mehr verfügbar.");
                    }
                    let mut starts = 0;
                    for item in &items {
                        match self.mobile_series(item, interval, &query, now, &mut starts) {
                            Ok(chart) if grid => snapshot.attach_tile(item, chart),
                            Ok(chart) => snapshot.attach_chart(item, chart),
                            Err(note) => snapshot.note = Some(note),
                        }
                    }
                    if starts > 0 {
                        self.sync_chart_sources();
                    }
                }
                let _ = reply.send(snapshot);
            }
        }
    }

    fn mobile_series(
        &mut self,
        item: &Item,
        interval: BarSize,
        query: &Query,
        now: Instant,
        starts: &mut usize,
    ) -> Result<Series, &'static str> {
        let grid = !query.grid.is_empty();
        let compact = query.compact || grid;
        let matches =
            |p: &Pane| p.bar_size() == Some(interval) && p.current_item().as_ref() == Some(item);
        let visible = self
            .windows
            .iter()
            .map(ChartWindow::current)
            .chain(self.windows.iter().flat_map(|w| &w.panes))
            .find(|p| matches(p));
        if let Some(p) = visible {
            return Ok(Series::from_pane(item, p, compact));
        }
        if let Some(lease) = self.mobile.leases.iter_mut().find(|l| matches(&l.pane)) {
            lease.expires = now + IDLE;
            return Ok(Series::from_pane(item, &lease.pane, compact));
        }
        let slots = MAX_CHARTS.saturating_sub(self.charts());
        let need = spec_streams(&item.symbol);
        if grid && *starts > 0 && *starts + need > GRID_STARTS {
            return Err(GRID_PENDING);
        }
        self.mobile.reserve(now, slots, need, grid)?;
        *starts += need;
        let pane = self
            .spec_pane(&item.chart_spec(interval), false)
            .map_err(|_| "Chart konnte am Mac nicht gestartet werden.")?;
        let series = Series::from_pane(item, &pane, compact);
        self.mobile.leases.push(Lease {
            pane,
            expires: now + IDLE,
            grid,
        });
        Ok(series)
    }

    pub(super) fn mobile_tick(&mut self, now: Instant) -> Option<Instant> {
        if self.mobile.code_until.is_some_and(|t| t <= now) {
            self.mobile.cancel();
            self.refresh_mobile_panel();
        }
        if self.mobile.check.is_some_and(|t| t <= now) {
            if self
                .mobile
                .session
                .as_mut()
                .is_some_and(|s| s.tunnel.running())
            {
                self.mobile.check = Some(now + CHECK);
                if let Some(s) = &mut self.mobile.session
                    && s.awake.as_mut().is_some_and(|p| !p.running())
                {
                    s.awake = None;
                    self.mobile.notice = Some(POWER_ERROR);
                    self.refresh_mobile_panel();
                }
            } else {
                self.mobile.session = None;
                self.mobile.cancel();
                if self.mobile.remembered {
                    self.start_mobile();
                }
                self.refresh_mobile_panel();
            }
        }
        if self.mobile.watching_until.is_some_and(|t| t <= now) {
            self.mobile.watching_until = None;
            self.sync_market();
        }
        if !self.mobile.leases.is_empty()
            && self
                .mobile
                .trim(now, MAX_CHARTS.saturating_sub(self.charts()))
        {
            self.sync_weekend_charts();
        }
        self.mobile
            .leases
            .iter()
            .map(|l| l.expires)
            .chain(self.mobile.check)
            .chain(self.mobile.watching_until)
            .chain(self.mobile.code_until)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_leases_share_the_limit_expire_and_yield_to_local_windows() {
        let now = Instant::now();
        let mut state = Mobile::default();
        for id in 0..MOBILE_STREAMS {
            let live = Live::new("TEST", BarSize::M5, None);
            let pane = Pane::new(
                id as u64,
                live.empty_chart(),
                Some(live),
                kw_render::metrics(),
            );
            state.leases.push(Lease {
                pane,
                expires: now + IDLE,
                grid: false,
            });
        }
        assert!(state.reserve(now, MOBILE_STREAMS, 1, false).is_err());
        assert!(state.reserve(now, 0, 1, false).is_err());
        assert_eq!(state.leases.len(), MOBILE_STREAMS);
        assert!(
            state
                .reserve(now + MIN_HOLD, MOBILE_STREAMS, 2, false)
                .is_ok()
        );
        assert_eq!(state.leases.len(), MOBILE_STREAMS - 2);
        assert!(state.trim(now + MIN_HOLD, 1));
        assert_eq!(state.leases.len(), 1);
        assert!(state.trim(now + IDLE, MOBILE_STREAMS));
        assert!(state.leases.is_empty());
    }
    #[test]
    fn grid_reservations_yield_to_other_clients_and_do_not_evict_the_current_page() {
        let start = Instant::now();
        let now = start + MIN_HOLD;
        let mut state = Mobile::default();
        for index in 0..MAX_GRID + 1 {
            let live = Live::new("SIM", BarSize::M5, None);
            state.leases.push(Lease {
                pane: Pane::new(
                    index as u64,
                    live.empty_chart(),
                    Some(live),
                    kw_render::metrics(),
                ),
                expires: if index == 0 { start + IDLE } else { now + IDLE },
                grid: index != 0,
            });
        }
        let count = state.leases.len();
        assert!(state.reserve(now, MAX_CHARTS, 1, true).is_err());
        assert_eq!(state.leases.len(), count);
        state.leases[1].expires = start + IDLE;
        // Für zwei Plätze darf ein einzelner freier Platz nicht verloren gehen.
        assert!(state.reserve(now, count, 2, true).is_err());
        assert_eq!(state.leases.len(), count);
        assert!(state.reserve(now, count, 1, true).is_ok());
        assert!(state.leases.iter().any(|lease| !lease.grid));
        assert_eq!(state.leases.len(), count - 1);
        assert!(state.trim(now, 1));
        assert!(!state.leases[0].grid);
    }
}
