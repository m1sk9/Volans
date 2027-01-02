use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode, get_current_timestamp};
use serde_json::{Value, json};
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tower::ServiceExt;
use volans::access::{Access, Settings, Source};
use volans::cli::{self, Options};
use volans::library::Library;
use volans::scan::SETTLE_TIME;
use volans::store::Scope;
use volans::web::{self, Guard};

// Made for these tests and used nowhere else. Files, because no approved
// dependency can make an RSA key.
const KEY_A: &[u8] = include_bytes!("keys/test-only-a.der");
const KEY_B: &[u8] = include_bytes!("keys/test-only-b.der");

const TEAM: &str = "team.cloudflareaccess.com";
const ISSUER: &str = "https://team.cloudflareaccess.com";
const TAG: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const LONG: Duration = Duration::from_secs(3600);
const RETRY: Duration = Duration::from_millis(300);

async fn soon<T>(work: impl Future<Output = T>) -> T {
    let limit = Duration::from_secs(10);
    let result = tokio::time::timeout(limit, work).await;
    result.expect("still waiting after 10 seconds")
}

fn key(der: &[u8]) -> EncodingKey {
    EncodingKey::from_rsa_der(der)
}

fn certs(keys: &[(&str, &[u8])]) -> String {
    let keys: Vec<_> = keys
        .iter()
        .map(|(kid, der)| {
            let mut jwk = Jwk::from_encoding_key(&key(der), Algorithm::RS256).unwrap();
            jwk.common.key_id = Some((*kid).to_owned());
            jwk
        })
        .collect();
    json!({ "keys": keys }).to_string()
}

struct Certs {
    answer: Mutex<(StatusCode, String)>,
    downloads: Mutex<usize>,
}

impl Certs {
    fn set(&self, status: StatusCode, body: String) {
        *self.answer.lock().unwrap() = (status, body);
    }

    fn downloads(&self) -> usize {
        *self.downloads.lock().unwrap()
    }
}

/// Stands in for the team domain.
async fn serve_certs(body: String) -> (Arc<Certs>, String) {
    async fn answer(State(certs): State<Arc<Certs>>) -> Response {
        *certs.downloads.lock().unwrap() += 1;
        let (status, body) = certs.answer.lock().unwrap().clone();
        (status, [(header::LOCATION, "/elsewhere")], body).into_response()
    }
    async fn elsewhere() -> String {
        certs(&[("a", KEY_A)])
    }
    let state = Arc::new(Certs {
        answer: Mutex::new((StatusCode::OK, body)),
        downloads: Mutex::new(0),
    });
    let router = Router::new()
        .route("/certs", get(answer))
        .route("/elsewhere", get(elsewhere))
        .with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/certs", listener.local_addr().unwrap());
    tokio::spawn(async { axum::serve(listener, router).await });
    (state, url)
}

struct App {
    _folders: [TempDir; 2],
    id: String,
    library: Arc<Library>,
    access: Arc<Access>,
    router: Router,
}

impl App {
    fn new(url: String, min_interval: Duration) -> Self {
        let root = TempDir::new().unwrap();
        let data = TempDir::new().unwrap();
        fs::create_dir(root.path().join("book")).unwrap();
        fs::write(root.path().join("book/1.png"), b"\x89PNG\r\n\x1a\n1").unwrap();
        fs::write(root.path().join("a.pdf"), b"%PDF-1.7\n").unwrap();
        let path = fs::canonicalize(root.path()).unwrap();
        let library = Arc::new(Library::open(path, data.path()).unwrap());
        library
            .rescan_at(SystemTime::now() + SETTLE_TIME * 2)
            .unwrap();
        let id = library.store().entries(Scope::All).unwrap()[0].id.clone();
        let source = Source {
            url,
            timeout: Duration::from_millis(500),
            min_interval,
            retry_interval: min_interval.min(RETRY),
        };
        let access = Arc::new(Access::new(&Settings::new(TEAM, TAG).unwrap(), source));
        Self {
            _folders: [root, data],
            id,
            router: web::router(library.clone(), Guard::Access(access.clone())),
            library,
            access,
        }
    }

    async fn status(&self, method: Method, path: &str, token: Option<&str>) -> StatusCode {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "books.example");
        if let Some(token) = token {
            request = request.header("Cf-Access-Jwt-Assertion", token);
        }
        let request = request.body(Body::empty()).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        response.status()
    }

    async fn open(&self, token: &str) -> StatusCode {
        self.status(Method::GET, "/", Some(token)).await
    }
}

fn claims() -> Value {
    let now = get_current_timestamp();
    json!({
        "aud": [TAG],
        "iss": ISSUER,
        "exp": now + 60,
        "nbf": now,
        "email": "someone@example.com",
    })
}

fn with(name: &str, value: Value) -> Value {
    let mut claims = claims();
    claims[name] = value;
    claims
}

fn without(name: &str) -> Value {
    let mut claims = claims();
    claims.as_object_mut().unwrap().remove(name);
    claims
}

fn sign(kid: Option<&str>, der: &[u8], claims: &Value) -> String {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = kid.map(str::to_owned);
    encode(&header, claims, &key(der)).unwrap()
}

fn valid(kid: &str, der: &[u8]) -> String {
    sign(Some(kid), der, &claims())
}

#[tokio::test]
async fn a_valid_token_opens_the_library_under_any_host_name() {
    let (_, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, LONG);
    assert_eq!(app.open(&valid("a", KEY_A)).await, StatusCode::OK);
    for claims in [
        with("aud", json!(TAG)),
        with("aud", json!(["other", TAG])),
        without("nbf"),
    ] {
        let token = sign(Some("a"), KEY_A, &claims);
        assert_eq!(app.open(&token).await, StatusCode::OK, "{claims}");
    }
}

#[tokio::test]
async fn tokens_with_wrong_claims_are_refused() {
    let (_, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, LONG);
    let now = get_current_timestamp();
    for claims in [
        with("exp", json!(now - 3600)),
        with("exp", json!("soon")),
        without("exp"),
        with("nbf", json!(now + 3600)),
        with("nbf", json!("later")),
        with("aud", json!(["other"])),
        with("aud", json!([])),
        without("aud"),
        with("iss", json!("https://other.cloudflareaccess.com")),
        with("iss", json!("http://team.cloudflareaccess.com")),
        without("iss"),
    ] {
        let token = sign(Some("a"), KEY_A, &claims);
        assert_eq!(app.open(&token).await, StatusCode::FORBIDDEN, "{claims}");
    }
}

#[tokio::test]
async fn a_clock_may_be_off_by_30_seconds() {
    let (_, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, LONG);
    // Time goes on during the test. Where that would change the answer, a few
    // seconds are left to the limit.
    for (name, offset, status) in [
        ("exp", -25, StatusCode::OK),
        ("exp", -31, StatusCode::FORBIDDEN),
        ("nbf", 30, StatusCode::OK),
        ("nbf", 36, StatusCode::FORBIDDEN),
    ] {
        let time = get_current_timestamp().checked_add_signed(offset).unwrap();
        let token = sign(Some("a"), KEY_A, &with(name, json!(time)));
        assert_eq!(app.open(&token).await, status, "{name} {offset}");
    }
}

#[tokio::test]
async fn tokens_not_signed_by_the_named_key_are_refused() {
    let (certs, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, Duration::ZERO);

    let mut symmetric = Header::new(Algorithm::HS256);
    symmetric.kid = Some("a".into());
    let secret = EncodingKey::from_secret(KEY_A).unwrap();
    let symmetric = encode(&symmetric, &claims(), &secret).unwrap();
    let mut other_hash = Header::new(Algorithm::RS512);
    other_hash.kid = Some("a".into());
    let other_hash = encode(&other_hash, &claims(), &key(KEY_A)).unwrap();
    let good = valid("a", KEY_A);
    let (_, signed) = good.split_once('.').unwrap();
    // {"alg":"none","kid":"a"}
    let none = format!("eyJhbGciOiJub25lIiwia2lkIjoiYSJ9.{signed}");
    let unsigned = format!("{}.", none.rsplit_once('.').unwrap().0);
    let without_kid = sign(None, KEY_A, &claims());
    for token in [
        &symmetric,
        &other_hash,
        &none,
        &unsigned,
        &without_kid,
        "",
        "a.b.c",
    ] {
        assert_eq!(app.open(token).await, StatusCode::FORBIDDEN, "{token}");
    }
    assert_eq!(certs.downloads(), 0);

    assert_eq!(app.open(&valid("a", KEY_B)).await, StatusCode::FORBIDDEN);
    assert_eq!(
        app.open(&valid("unknown", KEY_A)).await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn everything_but_the_health_check_needs_a_token() {
    let (_, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, LONG);
    let id = &app.id;
    let author = format!(
        "/authors/{}",
        app.library.authors(Scope::All).unwrap()[0].id
    );
    for path in [
        "/",
        "/authors",
        &author,
        "/issues",
        "/search",
        "/hidden",
        "/hidden/authors",
        &format!("/hidden{author}"),
        "/hidden/issues",
        "/hidden/search",
        &format!("/api/works/{id}/hidden"),
        &format!("/api{author}/hidden"),
        &format!("/works/{id}"),
        &format!("/api/works/{id}"),
        &format!("/api/works/{id}/pages/1"),
        &format!("/api/works/{id}/file"),
        &format!("/api/works/{id}/thumb"),
        &format!("/api/works/{id}/progress"),
        "/api/rescan",
        "/static/style.css",
        "/static/reader.js",
        "/static/pdfjs/pdf.min.mjs",
        "/favicon.ico",
        "/no-such-route",
        "/healthz/",
        "//healthz",
        "/%68ealthz",
        "/healthz/../",
    ] {
        for method in [Method::GET, Method::HEAD, Method::POST, Method::OPTIONS] {
            let status = app.status(method.clone(), path, None).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
        }
    }
    let health = app.status(Method::GET, "/healthz", None).await;
    assert_eq!(health, StatusCode::OK);
}

fn options(args: &[&str], team_domain: Option<&str>, audience: Option<&str>) -> Options {
    let args = [&["--library", "a", "--data", "b"], args].concat();
    let variable = |name| match name {
        cli::TEAM_DOMAIN => team_domain.map(Into::into),
        cli::AUDIENCE => audience.map(Into::into),
        _ => None,
    };
    cli::parse(args.into_iter().map(Into::into), variable).unwrap()
}

#[tokio::test]
async fn access_settings_always_lead_to_the_token_check() {
    let app = App::new(String::new(), LONG);
    for (listen, host) in [
        ("127.0.0.1:4870", "127.0.0.1:4870"),
        ("0.0.0.0:4870", "127.0.0.1:4870"),
        ("0.0.0.0:4870", "localhost:4870"),
    ] {
        let options = options(&["--listen", listen], Some(TEAM), Some(TAG));
        let guard = Guard::new(&options);
        assert!(matches!(guard, Guard::Access(_)));
        // No token, so nothing is downloaded from the real address.
        let request = Request::get("/").header(header::HOST, host);
        let request = request.body(Body::empty()).unwrap();
        let router = web::router(app.library.clone(), guard);
        let response = router.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    let local = options(&["--no-auth", "--listen", "127.0.0.1:5000"], None, None);
    assert!(matches!(
        Guard::new(&local),
        Guard::ThisMachine { port: 5000 }
    ));
}

#[tokio::test]
async fn a_refusal_and_the_health_check_say_nothing() {
    let (_, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, LONG);
    for path in ["/", "/healthz"] {
        let request = Request::get(path).body(Body::empty()).unwrap();
        let response = app.router.clone().oneshot(request).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), 100).await;
        assert!(body.unwrap().is_empty());
    }
}

#[tokio::test]
async fn posts_from_other_sites_are_refused_even_with_a_token() {
    let (_, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, LONG);
    for (site, status) in [
        ("cross-site", StatusCode::FORBIDDEN),
        ("same-origin", StatusCode::SEE_OTHER),
    ] {
        let request = Request::post("/api/rescan")
            .header("Cf-Access-Jwt-Assertion", valid("a", KEY_A))
            .header("sec-fetch-site", site)
            .body(Body::empty())
            .unwrap();
        let response = app.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
    }
}

#[tokio::test]
async fn a_new_key_is_picked_up_and_a_withdrawn_one_stops_working() {
    let (server, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, Duration::ZERO);
    assert_eq!(app.open(&valid("a", KEY_A)).await, StatusCode::OK);

    server.set(StatusCode::OK, certs(&[("a", KEY_A), ("b", KEY_B)]));
    assert_eq!(app.open(&valid("b", KEY_B)).await, StatusCode::OK);
    assert_eq!(app.open(&valid("a", KEY_A)).await, StatusCode::OK);
    assert_eq!(server.downloads(), 2);

    server.set(StatusCode::OK, certs(&[("b", KEY_B)]));
    let refreshing = tokio::spawn(app.access.clone().refresh_every(LONG));
    soon(async {
        while server.downloads() < 3 || app.open(&valid("a", KEY_A)).await == StatusCode::OK {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    refreshing.abort();
    assert_eq!(app.open(&valid("b", KEY_B)).await, StatusCode::OK);
}

#[tokio::test]
async fn keys_are_downloaded_again_every_period() {
    let (server, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, Duration::ZERO);
    let period = Duration::from_millis(20);
    let refreshing = tokio::spawn(app.access.clone().refresh_every(period));
    wait_for_downloads(&server, 3).await;
    refreshing.abort();
}

async fn wait_for_downloads(server: &Certs, count: usize) {
    soon(async {
        while server.downloads() < count {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
}

#[tokio::test]
async fn a_failed_or_skipped_refresh_does_not_wait_for_the_next_period() {
    let interval = Duration::from_millis(200);
    let (server, url) = serve_certs(String::new()).await;
    let app = App::new(url, interval);
    let refreshing = tokio::spawn(app.access.clone().refresh_every(LONG));
    wait_for_downloads(&server, 1).await;
    server.set(StatusCode::OK, certs(&[("a", KEY_A)]));
    wait_for_downloads(&server, 2).await;
    tokio::time::sleep(interval * 3).await;
    assert_eq!(server.downloads(), 2);
    refreshing.abort();

    let (server, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, interval);
    assert_eq!(app.open(&valid("a", KEY_A)).await, StatusCode::OK);
    let refreshing = tokio::spawn(app.access.clone().refresh_every(LONG));
    tokio::time::sleep(interval / 4).await;
    assert_eq!(server.downloads(), 1);
    wait_for_downloads(&server, 2).await;
    refreshing.abort();
}

#[tokio::test]
async fn unknown_keys_do_not_cause_a_download_each() {
    let (server, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, Duration::from_millis(1000));
    let tokens: Vec<_> = (0..20)
        .map(|at| valid(&format!("unknown-{at}"), KEY_A))
        .collect();
    let mut requests = tokio::task::JoinSet::new();
    for token in tokens {
        let access = app.access.clone();
        requests.spawn(async move { access.check(token.as_bytes()).await });
    }
    assert!(requests.join_all().await.iter().all(Result::is_err));
    assert_eq!(server.downloads(), 1);

    tokio::time::sleep(Duration::from_millis(1100)).await;
    app.open(&valid("unknown", KEY_A)).await;
    assert_eq!(server.downloads(), 2);
}

#[tokio::test]
async fn a_failed_download_keeps_the_keys_at_hand() {
    let good = certs(&[("a", KEY_A)]);
    let (server, url) = serve_certs(good.clone()).await;
    let app = App::new(url, Duration::ZERO);
    assert_eq!(app.open(&valid("a", KEY_A)).await, StatusCode::OK);
    for (status, body) in [
        (StatusCode::INTERNAL_SERVER_ERROR, String::new()),
        (StatusCode::OK, "<html>".to_owned()),
        (StatusCode::OK, json!({ "keys": [] }).to_string()),
        (StatusCode::OK, good + &" ".repeat(300 * 1024)),
        (StatusCode::FOUND, String::new()),
    ] {
        server.set(status, body);
        let before = server.downloads();
        let unknown = app.open(&valid("unknown", KEY_A)).await;
        assert_eq!(unknown, StatusCode::FORBIDDEN);
        assert_eq!(server.downloads(), before + 1);
        assert_eq!(app.open(&valid("a", KEY_A)).await, StatusCode::OK);
    }
}

#[tokio::test]
async fn nothing_opens_without_any_key() {
    let (server, url) = serve_certs(String::new()).await;
    for (status, body) in [
        (StatusCode::INTERNAL_SERVER_ERROR, String::new()),
        // Where it points to would answer with the right key.
        (StatusCode::FOUND, String::new()),
        (
            StatusCode::OK,
            certs(&[("a", KEY_A)]) + &" ".repeat(300 * 1024),
        ),
    ] {
        server.set(status, body);
        let app = App::new(url.clone(), LONG);
        assert_eq!(app.open(&valid("a", KEY_A)).await, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn only_a_failed_download_is_soon_followed_by_another() {
    let (server, url) = serve_certs(String::new()).await;
    let app = App::new(url, LONG);
    assert_eq!(app.open(&valid("a", KEY_A)).await, StatusCode::FORBIDDEN);
    server.set(StatusCode::OK, certs(&[("a", KEY_A)]));
    assert_eq!(app.open(&valid("a", KEY_A)).await, StatusCode::FORBIDDEN);
    assert_eq!(server.downloads(), 1);

    tokio::time::sleep(RETRY + RETRY / 3).await;
    assert_eq!(app.open(&valid("a", KEY_A)).await, StatusCode::OK);
    assert_eq!(server.downloads(), 2);

    tokio::time::sleep(RETRY + RETRY / 3).await;
    app.open(&valid("unknown", KEY_A)).await;
    assert_eq!(server.downloads(), 2);
}

// One thread: a download that blocked it would stop everything else.
#[tokio::test(flavor = "current_thread")]
async fn a_silent_key_server_holds_up_neither_the_app_nor_the_request_for_long() {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/certs", silent.local_addr().unwrap());
    let app = App::new(url, LONG);
    let access = app.access.clone();
    let token = valid("a", KEY_A);
    let started = Instant::now();
    let waiting = tokio::spawn(async move { access.check(token.as_bytes()).await });
    let (_connection, _) = silent.accept().await.unwrap();

    let health = app.status(Method::GET, "/healthz", None).await;
    assert_eq!(health, StatusCode::OK);
    assert!(!waiting.is_finished());

    assert!(soon(waiting).await.unwrap().is_err());
    assert!(started.elapsed() < Duration::from_secs(5));

    // The wait before the next download starts only now.
    let status = tokio::time::timeout(RETRY / 2, app.open(&valid("a", KEY_A))).await;
    assert_eq!(status, Ok(StatusCode::FORBIDDEN));
}

#[tokio::test]
async fn a_download_outlives_the_request_that_asked_for_it() {
    let (server, url) = serve_certs(certs(&[("a", KEY_A)])).await;
    let app = App::new(url, LONG);
    let token = valid("a", KEY_A);
    let access = app.access.clone();
    let first = token.clone();
    let request = tokio::spawn(async move { access.check(first.as_bytes()).await });
    soon(async {
        while server.downloads() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    request.abort();
    assert_eq!(app.open(&token).await, StatusCode::OK);
    assert_eq!(server.downloads(), 1);
}
