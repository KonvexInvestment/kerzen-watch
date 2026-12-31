//! HTTP/1 nur auf Loopback. TLS und Identitätsheader kommen von Serve.
//! Der Netzwerk-Thread wartet auf die GUI, die GUI nie auf einen Client.
use super::{Query, Snapshot, auth::Access};
use flate2::{Compression, write::GzEncoder};
use http_body_util::Full;
use hyper::body::{Body, Bytes, Incoming};
use hyper::header::{ACCEPT_ENCODING, CONTENT_ENCODING, HeaderValue, VARY};
use hyper::{
    Method, Request, Response, StatusCode as Status, server::conn::http1, service::service_fn,
};
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use std::io::{self, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, oneshot};
use tokio::time::timeout;

pub const PORT: u16 = 39181;
type ResponseBody = Response<Full<Bytes>>;
type Post = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Debug)]
pub enum Event {
    Read(Query, oneshot::Sender<Snapshot>),
    PairingChanged,
}

pub struct Server {
    pub access: Arc<Mutex<Access>>,
    _stop: oneshot::Sender<()>,
}

impl Server {
    pub fn bind() -> io::Result<TcpListener> {
        TcpListener::bind((Ipv4Addr::LOCALHOST, PORT))
    }

    pub fn start(
        listener: TcpListener,
        access: Access,
        post: impl Fn(Event) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        listener.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (stop, closed) = oneshot::channel();
        let server = Self {
            access: Arc::new(Mutex::new(access)),
            _stop: stop,
        };
        let access = server.access.clone();
        let post: Post = Arc::new(post);
        std::thread::Builder::new()
            .name("mobil".into())
            .spawn(move || {
                // Der Abbruchkanal beendet auch halb offene Verbindungen beim Ausschalten.
                runtime.block_on(async move {
                    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                        return;
                    };
                    tokio::spawn(accept(listener, access, post));
                    let _ = closed.await;
                });
            })?;
        Ok(server)
    }
}

async fn accept(listener: tokio::net::TcpListener, access: Arc<Mutex<Access>>, post: Post) {
    let slots = Arc::new(Semaphore::new(12));
    loop {
        let Ok(slot) = slots.clone().acquire_owned().await else {
            return;
        };
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(250)).await;
            continue;
        };
        let auth = access.clone();
        let send = post.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let handler = service_fn(move |request| handle(request, auth.clone(), send.clone()));
            let mut http = http1::Builder::new();
            http.keep_alive(false).max_buf_size(16_384).max_headers(48);
            let connection = http.serve_connection(TokioIo::new(stream), handler);
            let _ = timeout(Duration::from_secs(8), connection).await;
        });
    }
}

fn response(status: Status, body: impl Into<Bytes>) -> ResponseBody {
    Response::builder()
        .status(status)
        .header("Content-Type", "application/json; charset=utf-8")
        .header("Cache-Control", "private, no-store")
        .header("X-Content-Type-Options", "nosniff")
        .body(Full::new(body.into()))
        .expect("statische Header")
}

// Die komplette Reihe wird im Vordergrund regelmäßig abgerufen. Nur die
// Kursdaten komprimieren, niemals Kopplungsantworten oder Zugangsdaten.
fn accepts_gzip(value: &str) -> bool {
    value.split(',').any(|entry| {
        let mut parts = entry.trim().split(';');
        let coding = parts.next().unwrap_or_default().trim();
        coding.eq_ignore_ascii_case("gzip")
            && parts.next().is_none_or(|quality| {
                quality
                    .trim()
                    .strip_prefix("q=")
                    .and_then(|q| q.parse::<f32>().ok())
                    .is_some_and(|q| q > 0. && q <= 1.)
            })
    })
}

fn compressed(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
    gzip.write_all(bytes)?;
    gzip.finish()
}

fn market_response(bytes: Vec<u8>, gzip: bool) -> ResponseBody {
    let mut result = if gzip
        && bytes.len() >= 1024
        && let Ok(smaller) = compressed(&bytes)
        && smaller.len() < bytes.len()
    {
        let mut reply = response(Status::OK, smaller);
        reply
            .headers_mut()
            .insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        reply
    } else {
        response(Status::OK, bytes)
    };
    result
        .headers_mut()
        .insert(VARY, HeaderValue::from_static("Accept-Encoding"));
    result
}

fn single_header<'a>(request: &'a Request<Incoming>, key: &str) -> &'a [u8] {
    let mut values = request.headers().get_all(key).iter();
    match (values.next(), values.next()) {
        (Some(v), None) => v.as_bytes(),
        _ => b"",
    }
}

async fn handle(
    request: Request<Incoming>,
    access: Arc<Mutex<Access>>,
    post: Post,
) -> Result<ResponseBody, Infallible> {
    let empty = |s| Ok(response(s, "{}"));
    if request.headers().contains_key("origin") || !request.body().is_end_stream() {
        return empty(Status::BAD_REQUEST);
    }
    let who = single_header(&request, "tailscale-user-login");
    let header = single_header(&request, "authorization");
    let (number, include_depot);
    let token = header.strip_prefix(b"Bearer ").unwrap_or_default();
    {
        let Ok(mut auth) = access.lock() else {
            return empty(Status::SERVICE_UNAVAILABLE);
        };
        if !auth.is_owner(who) {
            return empty(Status::FORBIDDEN);
        }
        if request.method() == Method::POST && request.uri() == "/v1/pair" {
            let Some(code) = header.strip_prefix(b"Pair ") else {
                return empty(Status::UNAUTHORIZED);
            };
            let now = Instant::now();
            let had_code = auth.challenge(now).is_some();
            let result = auth.pair(code, now);
            let consumed = had_code && auth.challenge(now).is_none();
            drop(auth);
            if consumed {
                post(Event::PairingChanged);
            }
            return match result {
                Ok(Some(token)) => Ok(response(
                    Status::OK,
                    serde_json::json!({"token":token}).to_string(),
                )),
                Ok(None) => empty(Status::UNAUTHORIZED),
                Err(_) => empty(Status::INTERNAL_SERVER_ERROR),
            };
        }
        let Some(device) = auth.identify(token, single_header(&request, "x-kerzen-device")) else {
            return empty(Status::UNAUTHORIZED);
        };
        number = device;
        include_depot = auth.depot_for(number);
    }
    if request.uri().path() != "/v1/snapshot" {
        return empty(Status::NOT_FOUND);
    }
    if request.method() != Method::GET {
        return empty(Status::METHOD_NOT_ALLOWED);
    }
    let query = request.uri().query().unwrap_or("");
    if query.len() > 7_168 {
        return empty(Status::BAD_REQUEST);
    }
    let Ok(mut query) = serde_urlencoded::from_str::<Query>(query) else {
        return empty(Status::BAD_REQUEST);
    };
    if query
        .symbol
        .as_ref()
        .is_some_and(|s| s.is_empty() || s.len() > 128)
        || (!query.grid.is_empty() && (query.symbol.is_some() || query.compact))
        || (query.symbol.is_some() || !query.grid.is_empty()) != query.interval.is_some()
    {
        return empty(Status::BAD_REQUEST);
    }
    let (tx, rx) = oneshot::channel();
    query.include_depot = include_depot;
    query.device = number;
    post(Event::Read(query, tx));
    let answer = timeout(Duration::from_secs(3), rx).await;
    // Während der Mac die Kurse zusammenstellte, kann er das Gerät getrennt
    // oder ihm das Depot entzogen haben. Der Schlüssel entscheidet, die
    // Nummer kann schon wieder vergeben sein.
    {
        let Ok(auth) = access.lock() else {
            return empty(Status::SERVICE_UNAVAILABLE);
        };
        if !auth.authorized(token) {
            return empty(Status::UNAUTHORIZED);
        }
        if include_depot && !auth.allows_depot(token) {
            return empty(Status::FORBIDDEN);
        }
    }
    let Ok(Ok(mut snapshot)) = answer else {
        return empty(Status::SERVICE_UNAVAILABLE);
    };
    snapshot.device = Some(super::DeviceInfo {
        number,
        depot: include_depot,
        depot_pending: snapshot.depot_pending,
    });
    let gzip = request
        .headers()
        .get_all(ACCEPT_ENCODING)
        .iter()
        .any(|value| value.to_str().is_ok_and(accepts_gzip));
    match serde_json::to_vec(&snapshot) {
        Ok(bytes) => Ok(market_response(bytes, gzip)),
        Err(_) => empty(Status::INTERNAL_SERVER_ERROR),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};

    fn request(addr: SocketAddr, route: &str, user: &str, authorization: &str) -> String {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(stream, "{route} HTTP/1.1\r\nHost: localhost\r\nTailscale-User-Login: {user}\r\nAuthorization: {authorization}\r\nContent-Length: 0\r\n\r\n").unwrap();
        let mut result = String::new();
        stream.read_to_string(&mut result).unwrap();
        result
    }

    /// Das Trennen wirkt auch auf eine Anfrage, deren Kurse der Mac gerade
    /// zusammenstellt, selbst wenn der Platz schon wieder belegt ist.
    #[test]
    fn revoking_a_device_stops_its_running_request_but_not_the_others() {
        let temp = tempfile::tempdir().unwrap();
        let mut auth = Access::new(temp.path().join("mobil.json"), "owner");
        let pair = |auth: &mut Access| {
            let now = Instant::now();
            auth.issue(now).unwrap();
            let code = auth.challenge(now).unwrap().0.to_owned();
            let token = auth.pair(code.as_bytes(), now).unwrap().unwrap();
            format!("Bearer {token}")
        };
        let bearers = [pair(&mut auth), pair(&mut auth), pair(&mut auth)];
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, events) = std::sync::mpsc::channel();
        let server = Server::start(listener, auth, move |event| {
            let _ = tx.send(event);
        })
        .unwrap();
        let start = |bearer: &String| {
            let bearer = bearer.clone();
            std::thread::spawn(move || request(addr, "GET /v1/snapshot", "owner", &bearer))
        };
        let next = || match events.recv_timeout(Duration::from_secs(5)) {
            Ok(Event::Read(query, reply)) => (query, reply),
            other => panic!("{other:?}"),
        };
        let answer = |query: &Query, reply: oneshot::Sender<Snapshot>| {
            let list = crate::watchlist::Watchlist::standard();
            let _ = reply.send(super::super::overview(&list, std::iter::empty(), query).0);
        };
        for (device, renewed) in [(1, false), (2, true)] {
            let caller = start(&bearers[device - 1]);
            let (query, reply) = next();
            assert_eq!(query.device, device);
            {
                let mut auth = server.access.lock().unwrap();
                auth.revoke(device).unwrap();
                if renewed {
                    pair(&mut auth);
                }
            }
            answer(&query, reply);
            let result = caller.join().unwrap();
            assert!(result.starts_with("HTTP/1.1 401"), "{result}");
            assert!(!result.contains("SPY"));
        }
        let caller = start(&bearers[2]);
        let (query, reply) = next();
        answer(&query, reply);
        let result = caller.join().unwrap();
        assert!(result.starts_with("HTTP/1.1 200"), "{result}");
        assert!(result.contains(r#""device":{"number":3,"#));
        for bearer in &bearers[..2] {
            assert!(request(addr, "GET /v1/snapshot", "owner", bearer).starts_with("HTTP/1.1 401"));
        }
    }

    #[test]
    fn compress_only_requested_market_data_and_keep_prices_exact() {
        use http_body_util::BodyExt;

        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        assert!(accepts_gzip("br, gzip, deflate"));
        assert!(accepts_gzip("GZIP; q=0.8, br"));
        assert!(!accepts_gzip("gzip;q=0, br"));
        assert!(!accepts_gzip("br, deflate"));
        assert!(!accepts_gzip("x-gzip-test"));
        for (symbol, compact) in [(None, false), (Some("ALFA"), false), (Some("ALFA"), true)] {
            let query = Query {
                symbol: symbol.map(String::from),
                interval: symbol.map(|_| kw_core::BarSize::M5),
                compact,
                ..Query::default()
            };
            let snapshot = super::super::simulator::example(&query);
            let bytes = serde_json::to_vec(&snapshot).unwrap();
            let raw = market_response(bytes.clone(), false);
            assert!(!raw.headers().contains_key(CONTENT_ENCODING));
            let reply = market_response(bytes.clone(), true);
            assert_eq!(reply.headers()[CONTENT_ENCODING], "gzip");
            let zipped = rt.block_on(reply.into_body().collect()).unwrap().to_bytes();
            let length = zipped.len();
            assert!(length < bytes.len());
            let mut plain = Vec::new();
            flate2::read::GzDecoder::new(&zipped[..])
                .read_to_end(&mut plain)
                .unwrap();
            assert_eq!(plain, bytes);
            println!(
                "Chart {} kompakt {compact}: {} auf {length} Bytes",
                symbol.is_some(),
                bytes.len()
            );
        }
        assert!(
            !market_response(b"{}".to_vec(), true)
                .headers()
                .contains_key(CONTENT_ENCODING)
        );
    }

    #[test]
    fn loopback_api_requires_identity_and_device_and_only_exposes_reads() {
        let temp = tempfile::tempdir().unwrap();
        let mut auth = Access::new(temp.path().join("mobil.json"), "owner");
        let now = Instant::now();
        auth.issue(now).unwrap();
        let code = auth.challenge(now).unwrap().0.to_owned();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let reported = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let known = reported.clone();
        let server = Server::start(listener, auth, move |event| {
            if let Event::Read(query, reply) = event {
                let mut list = crate::watchlist::Watchlist::standard();
                if known.load(std::sync::atomic::Ordering::SeqCst) {
                    list.set_depot(&[kw_core::holdings::DepotTarget {
                        currency: None,
                        label: "ALFA".into(),
                        key: kw_core::holdings::DepotKey::Symbol("ALFA".into()),
                        con_id: Some(12),
                    }]);
                }
                let (data, _) = super::super::overview(&list, std::iter::empty(), &query);
                let _ = reply.send(data);
            }
        })
        .unwrap();
        let call = |route: &str, user: &str, authorization: &str| {
            request(addr, route, user, authorization)
        };
        let get = "GET /v1/snapshot";
        let pair = "POST /v1/pair";
        let challenge = format!("Pair {code}");
        assert!(call(pair, "other", &challenge).starts_with("HTTP/1.1 403"));
        assert!(call(get, "owner", "").starts_with("HTTP/1.1 401"));
        let paired = call(pair, "owner", &challenge);
        assert!(paired.starts_with("HTTP/1.1 200"));
        let json: serde_json::Value =
            serde_json::from_str(paired.split_once("\r\n\r\n").unwrap().1).unwrap();
        let bearer = format!("Bearer {}", json["token"].as_str().unwrap());
        assert!(call(pair, "owner", &challenge).starts_with("HTTP/1.1 401"));
        assert!(call(get, "", &bearer).starts_with("HTTP/1.1 403"));
        assert!(call("GET /v1/snapshot?interval=6m", "owner", &bearer).starts_with("HTTP/1.1 400"));
        let page = "grid=%5B%22SPY%22%2C%22%3DSPY%2BQQQ%22%5D";
        let raster = format!("{get}?{page}&interval=5m");
        assert!(call(&raster, "owner", "").starts_with("HTTP/1.1 401"));
        assert!(call(&raster, "owner", &bearer).starts_with("HTTP/1.1 200"));
        for malformed in [
            format!("{get}?{page}"),
            format!("{raster}&symbol=SPY"),
            format!("{raster}&compact=true"),
            format!("{raster}&include_depot=true"),
            format!("{raster}&{page}"),
            format!("{get}?interval=5m&grid=%5B%5D"),
            format!("{get}?interval=5m&grid=%5B%22SPY%22%2C%22SPY%22%5D"),
            format!("{get}?interval=5m&grid=%5B%22{}%22%5D", "A".repeat(129)),
            format!(
                "{get}?interval=5m&grid=%5B{}%5D",
                (0..17)
                    .map(|i| format!("%22S{i}%22"))
                    .collect::<Vec<_>>()
                    .join("%2C")
            ),
        ] {
            assert!(
                call(&malformed, "owner", &bearer).starts_with("HTTP/1.1 400"),
                "{malformed}"
            );
        }
        assert!(call("POST /v1/snapshot", "owner", &bearer).starts_with("HTTP/1.1 405"));
        assert!(call("GET /", "owner", &bearer).starts_with("HTTP/1.1 404"));
        let body = call(get, "owner", &bearer);
        assert!(body.starts_with("HTTP/1.1 200"));
        assert!(body.contains("no-store"));
        assert!(body.contains("SPY"));
        assert!(!body.contains("token"));
        assert!(!body.contains("Depot"));
        assert!(body.contains(r#""device":{"number":1,"depot":false}"#));
        assert!(call("GET /v1/snapshot?device=1", "owner", &bearer).starts_with("HTTP/1.1 400"));
        assert!(
            call("GET /v1/snapshot?include_depot=true", "owner", &bearer)
                .starts_with("HTTP/1.1 400")
        );
        server.access.lock().unwrap().toggle_depot_for(1).unwrap();
        assert!(call("GET /v1/positions", "owner", &bearer).starts_with("HTTP/1.1 404"));
        // Vor der ersten Meldung der TWS: freigegeben, aber noch nicht geladen.
        let early = call(get, "owner", &bearer);
        assert!(early.contains(r#""device":{"number":1,"depot":true,"depotPending":true}"#));
        assert!(!early.contains("Depot\""));
        reported.store(true, std::sync::atomic::Ordering::SeqCst);
        let result = call(get, "owner", &bearer);
        assert!(result.contains("Depot") && result.contains("ALFA"));
        assert!(!result.contains("depotPending"));
        for key in [
            "pnl", "quantity", "avg_cost", "holdings", "account", "con_id",
        ] {
            assert!(!result.contains(key));
        }
        let tv_bearer = {
            let mut auth = server.access.lock().unwrap();
            auth.issue(now).unwrap();
            let code = auth.challenge(now).unwrap().0.to_string();
            let token = auth.pair(code.as_bytes(), now).unwrap().unwrap();
            format!("Bearer {token}")
        };
        let tv = call(get, "owner", &tv_bearer);
        assert!(tv.contains(r#""device":{"number":2,"depot":false}"#));
        assert!(!tv.contains("Depot"));
        server.access.lock().unwrap().toggle_depot_for(2).unwrap();
        let tv = call(get, "owner", &tv_bearer);
        assert!(tv.contains(r#""device":{"number":2,"depot":true}"#) && tv.contains("ALFA"));
        assert!(call(get, "owner", &bearer).contains("Depot"));
        server.access.lock().unwrap().toggle_depot_for(1).unwrap();
        assert!(!call(get, "owner", &bearer).contains("Depot"));
        assert!(call(get, "owner", &tv_bearer).contains("Depot"));
    }
}
