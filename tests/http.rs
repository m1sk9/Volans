use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, Response, StatusCode, header};
use http_body_util::BodyExt;
use image::{ImageFormat, Rgb, RgbImage};
use serde_json::{Value, json};
use std::fs;
use std::io::Cursor;
use std::os::unix::fs::symlink;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tempfile::TempDir;
use tower::ServiceExt;
use volans::library::{Library, Thumbnail};
use volans::scan::SETTLE_TIME;
use volans::store::Scope;
use volans::web::{self, Guard};

const PORT: u16 = 4870;
const FOLDER: &str = "<s>&book";

struct App {
    root: TempDir,
    data: TempDir,
    library: Arc<Library>,
    router: Router,
}

impl App {
    fn new() -> Self {
        let root = TempDir::new().unwrap();
        let data = TempDir::new().unwrap();
        let folder = root.path().join(FOLDER);
        fs::create_dir(&folder).unwrap();
        for number in [1, 2, 10] {
            fs::write(folder.join(format!("{number}.png")), png(number)).unwrap();
        }
        let root_path = fs::canonicalize(root.path()).unwrap();
        let library = Arc::new(Library::open(root_path, data.path()).unwrap());
        let app = Self {
            router: web::router(library.clone(), Guard::ThisMachine { port: PORT }),
            root,
            data,
            library,
        };
        app.rescan();
        app
    }

    fn rescan(&self) {
        self.library
            .rescan_at(SystemTime::now() + SETTLE_TIME * 2)
            .unwrap();
    }

    fn id(&self) -> String {
        self.library.store().entries(Scope::All).unwrap()[0]
            .id
            .clone()
    }

    async fn send(&self, request: Request<Body>) -> Response<Body> {
        self.router.clone().oneshot(request).await.unwrap()
    }

    async fn get(&self, path: &str) -> Response<Body> {
        self.send(request(Method::GET, path).body(Body::empty()).unwrap())
            .await
    }

    async fn post(&self, path: &str, body: Value) -> Response<Body> {
        let request = request(Method::POST, path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.send(request).await
    }

    fn replace_cover(&self, body: &[u8]) {
        fs::write(self.root.path().join(FOLDER).join("1.png"), body).unwrap();
        self.rescan();
    }

    fn stored_thumbnails(&self) -> Vec<String> {
        fs::read_dir(self.data.path().join("thumbs"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn add_pdf(&self, name: &str, body: &[u8]) -> String {
        let path = self.root.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
        self.rescan();
        let entries = self.library.store().entries(Scope::All).unwrap();
        let mut entries = entries.into_iter();
        let entry = entries.find(|entry| entry.path == name.as_bytes());
        entry.unwrap().id
    }

    fn add_book(&self, path: &str) {
        let folder = self.root.path().join(path);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("1.png"), picture(30, 40)).unwrap();
        self.rescan();
    }

    /// Where the page of an author that is not there sends the browser.
    async fn leads_to(&self, path: &str) -> String {
        let response = self.get(path).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{path}");
        response.headers()["location"].to_str().unwrap().to_owned()
    }

    async fn html(&self, path: &str) -> String {
        let response = self.get(path).await;
        assert_eq!(response.status(), StatusCode::OK);
        text(response).await
    }

    /// The URLs and names on the page of all authors.
    async fn authors(&self) -> Vec<(String, String)> {
        let page = self.html("/authors").await;
        let urls = between(&page, r#"<a class="open" href="/authors/"#, "\"");
        let names = urls
            .iter()
            .map(|id| between(&page, &format!("{id}\">"), "<").remove(0));
        assert_eq!(urls.len(), names.len());
        urls.iter()
            .map(|id| format!("/authors/{id}"))
            .zip(names)
            .collect()
    }

    async fn author(&self, name: &str) -> String {
        let authors = self.authors().await;
        let found = authors.into_iter().find(|(_, other)| other == name);
        found.unwrap().0
    }

    async fn range(&self, id: &str, range: &str) -> Response<Body> {
        let request = request(Method::GET, &format!("/api/works/{id}/file"))
            .header(header::RANGE, range)
            // What the reader sends along.
            .header(header::IF_MATCH, "*")
            .body(Body::empty())
            .unwrap();
        self.send(request).await
    }

    async fn search(&self, query: &str) -> String {
        self.search_at("/search", query).await
    }

    async fn search_at(&self, path: &str, query: &str) -> String {
        self.ask(path, format!("q={}", percent_encoded(query)))
            .await
    }

    async fn search_with(&self, path: &str, query: &str, hidden: &str) -> String {
        let query = percent_encoded(query);
        self.ask(path, format!("q={query}&hidden={hidden}")).await
    }

    async fn ask(&self, path: &str, body: String) -> String {
        let request = request(Method::POST, path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body))
            .unwrap();
        let response = self.send(request).await;
        assert_eq!(response.status(), StatusCode::OK);
        text(response).await
    }

    /// What the list says can be drawn, as `<id>/<version>`.
    async fn undrawn(&self, path: &str) -> Vec<String> {
        between(&self.html(path).await, "data-draw=\"", "\"")
    }

    async fn version(&self, id: &str) -> String {
        let undrawn = self.undrawn("/").await;
        let found = undrawn.iter().find_map(|item| item.strip_prefix(id));
        found.unwrap().trim_start_matches('/').to_owned()
    }

    async fn draw(&self, id: &str, version: &str, body: Vec<u8>) -> StatusCode {
        let path = format!("/api/works/{id}/thumb?version={version}");
        let request = request(Method::POST, &path)
            .header(header::CONTENT_TYPE, "image/jpeg")
            .body(Body::from(body))
            .unwrap();
        self.send(request).await.status()
    }

    async fn give_up(&self, id: &str, version: &str) -> StatusCode {
        let path = format!("/api/works/{id}/thumb?version={version}&failed=true");
        let request = request(Method::POST, &path).body(Body::empty()).unwrap();
        self.send(request).await.status()
    }

    fn id_at(&self, path: &str) -> String {
        let entries = self.library.store().entries(Scope::All).unwrap();
        let found = entries.iter().find(|entry| entry.path == path.as_bytes());
        found.unwrap().id.clone()
    }

    fn author_id(&self, path: &str) -> String {
        self.library.author_id(path.as_bytes(), false)
    }

    async fn hide(&self, path: &str) -> String {
        let id = self.id_at(path);
        self.set_hidden(&format!("/works/{id}"), true).await;
        id
    }

    /// `path` is the page of a book or an author.
    async fn set_hidden(&self, path: &str, hidden: bool) -> Value {
        self.put(path, json!({"hidden": hidden})).await
    }

    /// Returns what the answer says of the state before.
    async fn put(&self, path: &str, change: Value) -> Value {
        let response = self.post(&format!("/api{path}/hidden"), change).await;
        assert_eq!(response.status(), StatusCode::OK);
        serde_json::from_slice(&body(response).await).unwrap()
    }

    /// Returns to `hidden` what the request with the answer `before` did.
    async fn take_back(&self, path: &str, hidden: bool, before: &Value) -> StatusCode {
        let back = json!({"kept": before["kept"], "rule": before["rule"]});
        let change = json!({"hidden": hidden, "back": back});
        let response = self.post(&format!("/api{path}/hidden"), change).await;
        response.status()
    }

    /// A book whose content differs from that of `add_book` by its `width`.
    fn add_other_book(&self, path: &str, width: u32) {
        let folder = self.root.path().join(path);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("1.png"), picture(width, 40)).unwrap();
        self.rescan();
    }

    /// Everything the shown side says, one page after another.
    async fn shown_pages(&self, query: &str) -> String {
        let mut pages = Vec::new();
        for path in ["/", "/authors", "/issues"] {
            pages.push(self.html(path).await);
        }
        for (url, _) in self.authors().await {
            pages.push(self.html(&url).await);
        }
        // Without the heading, which repeats the query.
        pages.push(self.search(query).await.replace(&format!("“{query}”"), ""));
        pages.concat()
    }

    fn rename(&self, from: &str, to: &str) {
        let root = self.root.path();
        fs::create_dir_all(root.join(to).parent().unwrap()).unwrap();
        fs::rename(root.join(from), root.join(to)).unwrap();
        self.rescan();
    }

    async fn thumbnail(&self) -> Response<Body> {
        self.get(&format!("/api/works/{}/thumb", self.id())).await
    }

    async fn state(&self) -> Value {
        let response = self.get(&format!("/api/works/{}", self.id())).await;
        serde_json::from_slice(&body(response).await).unwrap()
    }
}

fn request(method: Method, path: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
}

fn between(text: &str, start: &str, end: &str) -> Vec<String> {
    text.split(start)
        .skip(1)
        .map(|rest| rest.split_once(end).unwrap().0.to_owned())
        .collect()
}

fn percent_encoded(text: &str) -> String {
    text.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

fn pdf_body() -> Vec<u8> {
    let mut body = b"%PDF-1.7\n".to_vec();
    body.extend((0..1000_u32).flat_map(u32::to_le_bytes));
    body
}

fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let mut body = Cursor::new(Vec::new());
    RgbImage::from_pixel(width, height, Rgb([60, 60, 200]))
        .write_to(&mut body, ImageFormat::Jpeg)
        .unwrap();
    body.into_inner()
}

fn png(number: u32) -> Vec<u8> {
    [b"\x89PNG\r\n\x1a\n", number.to_string().as_bytes()].concat()
}

fn picture(width: u32, height: u32) -> Vec<u8> {
    let mut body = Cursor::new(Vec::new());
    RgbImage::from_pixel(width, height, Rgb([200, 60, 60]))
        .write_to(&mut body, ImageFormat::Png)
        .unwrap();
    body.into_inner()
}

async fn body(response: Response<Body>) -> Vec<u8> {
    let body = response.into_body().collect().await.unwrap();
    body.to_bytes().to_vec()
}

async fn text(response: Response<Body>) -> String {
    String::from_utf8(body(response).await).unwrap()
}

#[tokio::test]
async fn every_response_carries_the_security_headers() {
    let app = App::new();
    app.replace_cover(&picture(30, 40));
    let id = app.id();
    let pdf = app.add_pdf("a.pdf", &pdf_body());
    let mut responses = vec![app.range(&pdf, "bytes=0-1").await];
    responses.push(app.range(&pdf, "bytes=9999999-").await);
    for path in [
        "/",
        "/authors",
        &app.author("&#60;s&#62;&#38;book").await,
        "/authors/none",
        "/issues",
        "/hidden",
        "/hidden/authors",
        "/hidden/authors/none",
        "/hidden/issues",
        "/hidden/search",
        "/healthz",
        "/favicon.ico",
        "/static/style.css",
        "/static/reader.js",
        "/static/list.js",
        "/static/pdfjs/pdf.min.mjs",
        "/static/pdfjs/none",
        &format!("/api/works/{pdf}/file"),
        &format!("/api/works/{id}/file"),
        "/static/none.js",
        "/no-such-route",
        "/api/rescan",
        &format!("/works/{id}"),
        &format!("/api/works/{id}"),
        &format!("/api/works/{id}/pages/1"),
        &format!("/api/works/{id}/pages/99"),
        &format!("/api/works/{id}/thumb"),
    ] {
        responses.push(app.get(path).await);
    }
    let without_host = Request::get("/").body(Body::empty()).unwrap();
    responses.push(app.send(without_host).await);
    for path in ["/api/works/none/hidden", "/api/authors/none/hidden"] {
        responses.push(app.post(path, json!({"hidden": true})).await);
    }

    for response in responses {
        let headers = response.headers();
        assert_eq!(headers["cache-control"], "no-store, no-transform");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(headers["referrer-policy"], "no-referrer");
        assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
        let csp = headers["content-security-policy"].to_str().unwrap();
        assert!(csp.starts_with("default-src 'none'; script-src 'self';"));
        assert!(!csp.contains("unsafe"));
        assert!(!headers.contains_key("content-disposition"));
    }
}

#[tokio::test]
async fn pages_are_served_in_natural_order_with_the_detected_type() {
    let app = App::new();
    let id = app.id();
    for (number, file) in [(1, 1), (2, 2), (3, 10)] {
        let response = app.get(&format!("/api/works/{id}/pages/{number}")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "image/png");
        assert_eq!(body(response).await, png(file));
    }
}

#[tokio::test]
async fn unknown_works_and_pages_are_not_found() {
    let app = App::new();
    let id = app.id();
    for path in [
        "/works/none".to_owned(),
        "/api/works/none".to_owned(),
        "/api/works/none/pages/1".to_owned(),
        "/api/works/none/thumb".to_owned(),
        "/api/works/none/file".to_owned(),
        "/static/pdfjs/..%2F..%2Fsrc%2Fmain.rs".to_owned(),
        "/static/pdfjs/../../Cargo.toml".to_owned(),
        format!("/api/works/{id}/file"),
        "/api/works/..%2F..%2Fvolans.db/thumb".to_owned(),
        "/works/..%2F..%2Fetc%2Fpasswd".to_owned(),
        "/static/..%2FCargo.toml".to_owned(),
        format!("/api/works/{id}/pages/0"),
        format!("/api/works/{id}/pages/4"),
        format!("/api/works/{id}/pages/-1"),
        format!("/api/works/{id}/pages/99999999999999999999"),
        format!("/api/works/{id}/pages/1.png"),
        format!("/api/works/{id}/pages/..%2F1.png"),
    ] {
        let status = app.get(&path).await.status();
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    // The way back from an author that is gone; see `list_author`.
    for path in [
        format!("/authors/{id}"),
        format!("/authors/{}", percent_encoded(FOLDER)),
        "/authors/..%2F..%2Fetc".to_owned(),
    ] {
        assert_eq!(app.leads_to(&path).await, "/authors");
    }
}

#[tokio::test]
async fn a_page_replaced_after_the_scan_is_not_served() {
    let app = App::new();
    let id = app.id();
    let folder = app.root.path().join(FOLDER);
    let outside = app.root.path().join("outside");
    fs::write(&outside, png(0)).unwrap();
    fs::write(folder.join("1.png"), "<script>alert(1)</script>").unwrap();
    fs::remove_file(folder.join("2.png")).unwrap();
    symlink(&outside, folder.join("2.png")).unwrap();
    fs::remove_file(folder.join("10.png")).unwrap();

    for number in 1..=3 {
        let response = app.get(&format!("/api/works/{id}/pages/{number}")).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}

fn state_of_the_book(page: u32) -> Value {
    json!({
        "kind": "images",
        "pageCount": 3,
        "page": page,
        "spread": true,
        "coverAlone": true,
        "wide": [],
    })
}

#[tokio::test]
async fn the_position_and_the_arrangement_are_saved() {
    let app = App::new();
    assert_eq!(app.state().await, state_of_the_book(1));

    let path = format!("/api/works/{}/progress", app.id());
    for change in [
        json!({"page": 2}),
        json!({"spread": false}),
        json!({"coverAlone": false}),
    ] {
        let status = app.post(&path, change).await.status();
        assert_eq!(status, StatusCode::NO_CONTENT);
    }

    let mut expected = state_of_the_book(2);
    expected["spread"] = json!(false);
    expected["coverAlone"] = json!(false);
    assert_eq!(app.state().await, expected);
}

#[tokio::test]
async fn pages_wider_than_tall_are_listed_for_the_reader() {
    let app = App::new();
    fs::write(
        app.root.path().join(FOLDER).join("2.png"),
        picture(300, 200),
    )
    .unwrap();
    app.rescan();
    assert_eq!(app.state().await["wide"], json!([2]));
}

#[tokio::test]
async fn a_pdf_is_served_whole_or_in_the_asked_range() {
    let app = App::new();
    let whole = pdf_body();
    // Neither the name nor its suffix decides the type.
    for name in ["a.pdf", "b.png"] {
        let id = app.add_pdf(name, &whole);
        let response = app.get(&format!("/api/works/{id}/file")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "application/pdf");
        assert_eq!(response.headers()["accept-ranges"], "bytes");
        assert_eq!(response.headers()["content-length"], "4009");
        assert_eq!(body(response).await, whole);

        for (range, expected, content_range) in [
            ("bytes=0-7", &whole[..8], "bytes 0-7/4009"),
            (
                "bytes=1000-1999",
                &whole[1000..2000],
                "bytes 1000-1999/4009",
            ),
            ("bytes=4000-", &whole[4000..], "bytes 4000-4008/4009"),
            ("bytes=-5", &whole[4004..], "bytes 4004-4008/4009"),
            ("bytes=4000-9999", &whole[4000..], "bytes 4000-4008/4009"),
        ] {
            let response = app.range(&id, range).await;
            assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT, "{range}");
            assert_eq!(response.headers()["content-type"], "application/pdf");
            assert_eq!(response.headers()["content-range"], content_range);
            assert_eq!(body(response).await, expected);
        }
        let outside = app.range(&id, "bytes=4009-").await;
        assert_eq!(outside.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(outside.headers()["content-range"], "bytes */4009");
    }
}

#[tokio::test]
async fn a_pdf_replaced_after_the_scan_is_not_served() {
    let app = App::new();
    let id = app.add_pdf("a.pdf", &pdf_body());
    let path = app.root.path().join("a.pdf");
    let outside = TempDir::new().unwrap();
    fs::write(outside.path().join("other.pdf"), pdf_body()).unwrap();

    fs::write(&path, "<script>alert(1)</script>").unwrap();
    let url = format!("/api/works/{id}/file");
    assert_eq!(app.get(&url).await.status(), StatusCode::NOT_FOUND);
    fs::remove_file(&path).unwrap();
    symlink(outside.path().join("other.pdf"), &path).unwrap();
    assert_eq!(app.get(&url).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_renamed_pdf_resumes_where_it_was() {
    let app = App::new();
    let id = app.add_pdf("old.pdf", &pdf_body());
    let list = text(app.get("/").await).await;
    assert!(list.contains("<b>old</b><i>PDF</i>") && !list.contains("Continue reading"));
    app.post(
        &format!("/api/works/{id}/progress"),
        json!({"page": 5, "pageCount": 9}),
    )
    .await;

    fs::rename(
        app.root.path().join("old.pdf"),
        app.root.path().join("new.pdf"),
    )
    .unwrap();
    app.rescan();

    let list = text(app.get("/").await).await;
    assert!(
        list.contains("<b>new</b>") && list.contains("Continue reading") && list.contains("5 / 9")
    );
    let state = app.get(&format!("/api/works/{id}")).await;
    let state: Value = serde_json::from_slice(&body(state).await).unwrap();
    assert_eq!(state["kind"], "pdf");
    assert_eq!(
        (&state["page"], &state["pageCount"]),
        (&json!(5), &json!(9))
    );
}

#[tokio::test]
async fn only_the_pdf_worker_may_compile_webassembly() {
    let app = App::new();
    let csp = |response: Response<Body>| {
        assert_eq!(response.status(), StatusCode::OK);
        response.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .to_owned()
    };
    let worker = csp(app.get("/static/pdfjs/pdf.worker.min.mjs").await);
    assert_eq!(
        worker,
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'"
    );
    for path in ["/", "/static/pdfjs/pdf.min.mjs", "/static/reader.js"] {
        assert!(!csp(app.get(path).await).contains("unsafe"));
    }
    let wasm = app.get("/static/pdfjs/wasm/openjpeg.wasm").await;
    assert_eq!(wasm.headers()["content-type"], "application/wasm");
}

#[tokio::test]
async fn a_search_finds_works_and_pages_in_any_spelling() {
    let app = App::new();
    let folder = app.root.path().join("作者 A/カ\u{3099}ラスの海");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("1.png"), png(1)).unwrap();
    fs::write(folder.join("ＷＡＶＥ.png"), png(2)).unwrap();
    let pdf = app.add_pdf("硝子.pdf", &pdf_body());

    let found = app.search("がらす　a").await;
    assert!(found.contains("<mark>ガラス</mark>の海"));
    assert!(!found.contains("?") && found.contains("(1)") && !found.contains("Files matching"));

    let found = app.search("wave 海").await;
    assert!(found.contains("#page=2\"") && found.contains("<mark>ＷＡＶＥ</mark>.png"));
    assert!(!found.contains("Books and folders matching"));
    let link = &between(&found, "<a class=\"open\" href=\"", "#")[0];
    let reader = app.html(link).await;
    assert!(reader.contains("id=\"list\" href=\"/\""));

    assert!(app.search("硝").await.contains(&pdf));
    assert!(app.search("ない").await.contains("No results for"));

    fs::rename(&folder, app.root.path().join("作者 A/別の名前")).unwrap();
    app.rescan();
    assert!(app.search("がらす").await.contains("No results for"));
}

#[tokio::test]
async fn a_search_escapes_names_and_the_query() {
    let app = App::new();
    let found = app.search("<s>").await;
    assert!(found.contains("<mark>&#60;s&#62;</mark>&#38;book"));
    let missing = app.search("<img src=x>").await;
    assert!(missing.contains("&#60;img src=x&#62;") && !missing.contains("<img"));
}

#[tokio::test]
async fn a_search_is_not_possible_through_the_url() {
    let app = App::new();
    let status = app.get("/search?q=a").await.status();
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn the_list_reserves_the_place_of_each_cover() {
    let app = App::new();
    assert!(!text(app.get("/").await).await.contains("<img"));

    app.replace_cover(&picture(300, 200));

    let list = text(app.get("/").await).await;
    assert!(list.contains(&format!(
        r#"<img class="art" src="/api/works/{}/thumb" width="300" height="200" alt="" loading="lazy""#,
        app.id()
    )));
    assert!(list.contains(r#"class="work is-wide""#));
}

#[tokio::test]
async fn the_switch_for_thumbnails_runs_before_the_first_picture() {
    let app = App::new();
    let list = text(app.get("/").await).await;
    let (head, _) = list.split_once("</head>").unwrap();
    assert!(head.contains(r#"<script src="/static/list.js"></script>"#));
}

#[tokio::test]
async fn every_list_has_a_way_back_to_the_top_that_starts_hidden() {
    let app = App::new();
    let author = app.author("&#60;s&#62;&#38;book").await;
    for path in ["/", "/authors", &author] {
        let list = text(app.get(path).await).await;
        assert!(list.contains(r#"<script type="module" src="/static/top.js"></script>"#));
        let buttons = between(&list, "<button", ">");
        let button = buttons.iter().find(|button| button.contains("to-top"));
        let button = button.unwrap();
        assert!(button.contains(r#"aria-label="Back to top""#));
        assert!(button.ends_with(" hidden"));
        // Without `tabindex` the header would not take the focus from the button.
        assert!(list.contains(r#"id="header" tabindex="-1">"#));
    }
    assert_eq!(app.get("/static/top.js").await.status(), StatusCode::OK);

    let reader = text(app.get(&format!("/works/{}", app.id())).await).await;
    assert!(!reader.contains("to-top"));
}

#[tokio::test]
async fn a_thumbnail_is_made_once_and_kept_outside_the_library() {
    let app = App::new();
    app.replace_cover(&picture(1000, 2000));

    let response = app.thumbnail().await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "image/jpeg");
    let made = body(response).await;
    let picture = image::load_from_memory_with_format(&made, ImageFormat::Jpeg).unwrap();
    assert_eq!((picture.width(), picture.height()), (400, 800));

    assert_eq!(app.stored_thumbnails().len(), 1);
    // The stored copy is what is sent, even if the original is gone.
    fs::remove_file(app.root.path().join(FOLDER).join("1.png")).unwrap();
    assert_eq!(body(app.thumbnail().await).await, made);
}

#[tokio::test]
async fn a_changed_cover_replaces_its_thumbnail() {
    let app = App::new();
    app.replace_cover(&picture(100, 200));
    let first = body(app.thumbnail().await).await;
    let before = app.stored_thumbnails();

    app.replace_cover(&picture(200, 100));

    assert!(app.stored_thumbnails().is_empty());
    assert_ne!(body(app.thumbnail().await).await, first);
    let after = app.stored_thumbnails();
    assert_eq!(after.len(), 1);
    assert_ne!(after, before);
}

#[tokio::test]
async fn an_unchanged_scan_keeps_thumbnails_and_a_vanished_work_loses_them() {
    let app = App::new();
    app.replace_cover(&picture(100, 200));
    app.thumbnail().await;
    let folder = app.root.path().join(FOLDER);
    let before = app.stored_thumbnails();

    app.rescan();
    assert_eq!(app.stored_thumbnails(), before);

    let renamed = app.root.path().join("renamed");
    fs::rename(&folder, &renamed).unwrap();
    app.rescan();
    assert_eq!(app.stored_thumbnails(), before);

    fs::remove_dir_all(renamed).unwrap();
    app.rescan();
    assert!(app.stored_thumbnails().is_empty());
}

#[tokio::test]
async fn a_cover_that_cannot_be_decoded_is_not_found_and_not_tried_again() {
    let app = App::new();
    let mut broken = picture(300, 200);
    let middle = broken.len() / 2;
    broken.truncate(middle);
    broken[45..].fill(0xff);
    app.replace_cover(&broken);

    for _ in 0..2 {
        assert_eq!(app.thumbnail().await.status(), StatusCode::NOT_FOUND);
    }

    let stored = app.stored_thumbnails();
    assert_eq!(stored.len(), 1);
    let marker = app.data.path().join("thumbs").join(&stored[0]);
    assert_eq!(fs::metadata(marker).unwrap().len(), 0);
}

#[tokio::test]
async fn many_thumbnails_asked_for_at_once_all_arrive() {
    let app = App::new();
    for number in 0..24 {
        let folder = app.root.path().join(format!("work {number}"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("1.png"), picture(300 + number, 400)).unwrap();
    }
    app.replace_cover(&picture(6000, 5000));

    let requests: Vec<_> = app
        .library
        .store()
        .entries(Scope::All)
        .unwrap()
        .into_iter()
        .map(|entry| {
            let router = app.router.clone();
            let request = request(Method::GET, &format!("/api/works/{}/thumb", entry.id));
            tokio::spawn(router.oneshot(request.body(Body::empty()).unwrap()))
        })
        .collect();
    assert_eq!(requests.len(), 25);
    for request in requests {
        assert_eq!(request.await.unwrap().unwrap().status(), StatusCode::OK);
    }
    assert_eq!(app.stored_thumbnails().len(), 25);
}

#[tokio::test]
async fn a_cover_replaced_since_the_scan_is_not_decoded_with_too_few_shares() {
    let app = App::new();
    app.replace_cover(&picture(100, 200));
    let (id, cover) = (app.id(), app.root.path().join(FOLDER).join("1.png"));
    assert_eq!(app.library.thumbnail(&id).unwrap(), Thumbnail::Absent(1));

    let mut long = picture(100, 200);
    long.resize(40 * 1024 * 1024, 0);
    for replacement in [picture(4000, 3000), long] {
        fs::write(&cover, replacement).unwrap();
        let refused = app.library.make_thumbnail(&id, 1).unwrap();
        assert_eq!(refused, Thumbnail::Absent(2));
        assert!(app.stored_thumbnails().is_empty());
    }
    let made = app.library.make_thumbnail(&id, 2).unwrap();
    assert!(matches!(made, Thumbnail::Ready(_)));
}

#[tokio::test]
async fn covers_replaced_by_large_ones_since_the_scan_all_arrive() {
    let app = App::new();
    app.replace_cover(&picture(100, 200));
    let covers: Vec<_> = (0..12)
        .map(|number| {
            let folder = app.root.path().join(format!("work {number}"));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("1.png"), picture(300, 400)).unwrap();
            folder.join("1.png")
        })
        .collect();
    app.rescan();
    for (cover, width) in covers.iter().zip([3000, 5000, 7000].into_iter().cycle()) {
        fs::write(cover, picture(width, 4000)).unwrap();
    }

    let requests: Vec<_> = app
        .library
        .store()
        .entries(Scope::All)
        .unwrap()
        .into_iter()
        .map(|entry| {
            let router = app.router.clone();
            let request = request(Method::GET, &format!("/api/works/{}/thumb", entry.id));
            tokio::spawn(router.oneshot(request.body(Body::empty()).unwrap()))
        })
        .collect();
    let all = async {
        for request in requests {
            assert_eq!(request.await.unwrap().unwrap().status(), StatusCode::OK);
        }
    };
    let patience = Duration::from_secs(60);
    tokio::time::timeout(patience, all)
        .await
        .expect("a cover waits forever");
    assert_eq!(app.stored_thumbnails().len(), 13);
}

#[tokio::test]
async fn a_thumbnail_left_unfinished_is_removed_at_the_next_start() {
    let app = App::new();
    fs::write(app.data.path().join("thumbs/3.tmp"), b"half").unwrap();

    app.rescan();
    assert_eq!(app.stored_thumbnails(), ["3.tmp"]);

    Library::open(app.root.path().to_owned(), app.data.path()).unwrap();
    assert!(app.stored_thumbnails().is_empty());
}

#[tokio::test]
async fn invalid_positions_are_refused() {
    let app = App::new();
    let path = format!("/api/works/{}/progress", app.id());
    for change in [
        json!({"page": 0}),
        json!({"page": 4}),
        json!({"page": -1}),
        json!({"page": "2"}),
        json!({}),
        json!({"spread": "yes"}),
        json!({"direction": "ltr"}),
        json!({"page": 4, "pageCount": 9}),
        json!({"path": "x"}),
    ] {
        assert!(app.post(&path, change).await.status().is_client_error());
    }
    let unknown = app
        .post("/api/works/none/progress", json!({"page": 1}))
        .await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_renamed_work_resumes_under_the_same_url() {
    let app = App::new();
    let id = app.id();
    app.post(&format!("/api/works/{id}/progress"), json!({"page": 2}))
        .await;

    fs::rename(
        app.root.path().join(FOLDER),
        app.root.path().join("renamed"),
    )
    .unwrap();
    app.rescan();

    assert_eq!(app.id(), id);
    assert_eq!(app.state().await["page"], 2);
    let list = text(app.get("/").await).await;
    assert!(list.contains("renamed") && list.contains("Continue reading"));
    let page = app.get(&format!("/api/works/{id}/pages/2")).await;
    assert_eq!(page.status(), StatusCode::OK);
}

#[tokio::test]
async fn names_are_escaped_and_stay_out_of_the_document_title() {
    let app = App::new();
    let reader = format!("/works/{}", app.id());
    let author = app.author("&#60;s&#62;&#38;book").await;
    for path in ["/", reader.as_str(), "/authors", author.as_str()] {
        let html = text(app.get(path).await).await;
        assert!(html.contains("<title>Volans</title>"));
        assert!(!html.contains("<s>"));
        assert!(html.contains("&#60;s&#62;&#38;book"));
    }
}

#[tokio::test]
async fn requests_from_other_sites_are_refused() {
    let app = App::new();
    for host in ["evil.example:4870", "127.0.0.1", "127.0.0.1:1", ""] {
        let request = Request::get("/")
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap();
        assert_eq!(app.send(request).await.status(), StatusCode::FORBIDDEN);
    }
    for (site, status) in [
        ("cross-site", StatusCode::FORBIDDEN),
        ("same-site", StatusCode::FORBIDDEN),
        ("same-origin", StatusCode::SEE_OTHER),
    ] {
        let request = request(Method::POST, "/api/rescan")
            .header("sec-fetch-site", site)
            .body(Body::empty())
            .unwrap();
        assert_eq!(app.send(request).await.status(), status);
    }
}

#[tokio::test]
async fn requests_from_a_cloudflare_tunnel_are_refused_without_authentication() {
    let app = App::new();
    assert_eq!(app.get("/").await.status(), StatusCode::OK);
    for name in ["Cf-Ray", "Cf-Connecting-Ip", "Cf-Access-Jwt-Assertion"] {
        for (path, value) in [("/", "a"), ("/", ""), ("/healthz", "a")] {
            let request = request(Method::GET, path)
                .header(name, value)
                .body(Body::empty())
                .unwrap();
            let status = app.send(request).await.status();
            assert_eq!(status, StatusCode::FORBIDDEN, "{name} {path}");
        }
    }
}

#[tokio::test]
async fn using_the_app_never_changes_the_library() {
    let app = App::new();
    app.replace_cover(&picture(30, 40));
    let id = app.id();
    let snapshot = || {
        let mut files: Vec<_> = [app.root.path().to_owned(), app.root.path().join(FOLDER)]
            .into_iter()
            .flat_map(|folder| fs::read_dir(folder).unwrap())
            .map(|entry| {
                let entry = entry.unwrap();
                let metadata = entry.metadata().unwrap();
                (entry.path(), metadata.len(), metadata.modified().unwrap())
            })
            .collect();
        files.sort();
        files
    };
    let before = snapshot();

    app.get("/").await;
    app.get(&app.author("&#60;s&#62;&#38;book").await).await;
    app.get(&format!("/api/works/{id}/pages/1")).await;
    assert_eq!(app.thumbnail().await.status(), StatusCode::OK);
    app.post(&format!("/api/works/{id}/progress"), json!({"page": 2}))
        .await;
    app.hide(FOLDER).await;
    let author = app.author_id(FOLDER);
    app.set_hidden(&format!("/authors/{author}"), true).await;
    app.get("/hidden").await;
    app.post("/api/rescan", json!({})).await;
    app.set_hidden(&format!("/authors/{author}"), false).await;

    assert_eq!(snapshot(), before);
}

#[tokio::test]
async fn authors_are_the_topmost_folders_in_natural_order() {
    let app = App::new();
    app.add_pdf("0 loose.pdf", &pdf_body());
    for path in [
        "架空 10/星の本",
        "架空 2/海の本",
        "架空 2/シリーズ/森の本",
        "か\u{3099}くう/山の本",
    ] {
        app.add_book(path);
    }

    let names: Vec<_> = app
        .authors()
        .await
        .into_iter()
        .map(|(_, name)| name)
        .collect();
    assert_eq!(
        names,
        [
            "&#60;s&#62;&#38;book",
            "がくう",
            "架空 2",
            "架空 10",
            "No author"
        ]
    );
    let list = app.html("/authors").await;
    assert!(list.contains("<span>2 books</span>") && list.contains("<span>1 book</span>"));

    let author = app.html(&app.author("架空 2").await).await;
    assert!(author.contains("海の本") && author.contains("森の本"));
    assert!(author.contains("架空 2 / シリーズ"));
    assert_eq!(between(&author, "<li class=\"work", ">").len(), 2);

    let loose = app.html(&app.author("No author").await).await;
    assert!(loose.contains("0 loose"));
    assert_eq!(between(&loose, "<li class=\"work", ">").len(), 1);
}

#[tokio::test]
async fn a_folder_of_an_author_that_is_also_a_book_belongs_to_that_author() {
    let app = App::new();
    app.add_book("架空/海の本");
    app.add_book("架空");

    let author = app.html(&app.author("架空").await).await;
    assert_eq!(between(&author, "<li class=\"work", ">").len(), 2);
}

#[tokio::test]
async fn an_author_shows_the_first_cover_there_is() {
    let app = App::new();
    let without = app.html("/authors").await;
    assert!(without.contains("<i>No cover</i>") && !without.contains("<img"));

    fs::create_dir_all(app.root.path().join("架空")).unwrap();
    app.add_pdf("架空/1.pdf", &pdf_body());
    app.add_book("架空/10");
    app.add_book("架空/2");
    let entries = app.library.store().entries(Scope::All).unwrap();
    let second = entries.iter().find(|entry| entry.title == "2").unwrap();
    let list = app.html("/authors").await;
    assert_eq!(
        between(&list, "<img class=\"art\" src=\"", "\""),
        [format!("/api/works/{}/thumb", second.id)]
    );
}

#[tokio::test]
async fn a_library_without_books_has_no_authors() {
    let app = App::new();
    fs::remove_dir_all(app.root.path().join(FOLDER)).unwrap();
    app.rescan();
    assert!(app.authors().await.is_empty());
    assert!(app.html("/authors").await.contains("No books yet."));
}

// Other systems refuse to create such a folder.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_author_whose_name_is_not_utf_8_can_be_opened() {
    use std::os::unix::ffi::OsStrExt;
    let app = App::new();
    for name in [b"x\xff", b"x\xfe"] {
        let author = app.root.path().join(std::ffi::OsStr::from_bytes(name));
        fs::create_dir_all(author.join("book")).unwrap();
        fs::write(author.join("book/1.png"), png(1)).unwrap();
    }
    app.rescan();

    let authors = app.authors().await;
    let mut found = authors.iter().filter(|(_, name)| name == "x\u{fffd}");
    let (first, second) = (found.next().unwrap(), found.next().unwrap());
    assert_ne!(first.0, second.0);
    for (url, _) in [first, second] {
        let author = app.html(url).await;
        assert_eq!(between(&author, "<li class=\"work", ">").len(), 1);
    }
}

#[tokio::test]
async fn the_url_of_an_author_outlives_a_restart_but_not_a_rename() {
    let app = App::new();
    app.add_book("架空 1/海の本");
    let old = app.author("架空 1").await;
    let id = old.strip_prefix("/authors/").unwrap();
    assert_eq!(id.len(), 32);
    assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));

    let root = fs::canonicalize(app.root.path()).unwrap();
    let again = Library::open(root, app.data.path()).unwrap();
    assert!(
        again
            .authors(Scope::Shown)
            .unwrap()
            .iter()
            .any(|author| author.id == id)
    );

    fs::rename(
        app.root.path().join("架空 1"),
        app.root.path().join("架空 2"),
    )
    .unwrap();
    app.rescan();
    assert_eq!(app.leads_to(&old).await, "/authors");
    let new = app.author("架空 2").await;
    assert_ne!(new, old);
    assert!(app.html(&new).await.contains("海の本"));
    assert!(!app.html("/authors").await.contains("架空 1"));
}

#[tokio::test]
async fn the_reader_returns_to_the_author_it_was_opened_from() {
    let app = App::new();
    app.add_book("架空/海の本");
    let author = app.author("架空").await;
    let other = app.author("&#60;s&#62;&#38;book").await;
    let links = between(
        &app.html(&author).await,
        "<a class=\"open\" href=\"/works/",
        "\"",
    );
    let link = format!("/works/{}", links[0]);
    let list = async |path: &str| between(&app.html(path).await, "id=\"list\" href=\"", "\"");

    assert_eq!(list(&link).await, [author]);
    let (plain, _) = link.split_once('?').unwrap();
    assert!(app.html("/").await.contains(&format!("href=\"{plain}\"")));
    let other = other.replace("/authors/", "");
    for from in [
        "",
        "?author=",
        "?author=//evil.example",
        &format!("?author={other}"),
    ] {
        assert_eq!(list(&format!("{plain}{from}")).await, ["/"], "{from}");
    }
}

#[tokio::test]
async fn a_rescan_returns_to_the_list_it_was_asked_from() {
    let app = App::new();
    app.add_book("架空/海の本");
    let author = app.author("架空").await;
    let id = author.replace("/authors/", "");
    let rescan = async |query: &str| {
        let path = format!("/api/rescan{query}");
        let response = app.post(&path, json!({})).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        response.headers()["location"].to_str().unwrap().to_owned()
    };
    for (page, query, back) in [
        ("/", String::new(), "/"),
        ("/authors", "?author=".to_owned(), "/authors"),
        (&author, format!("?author={id}"), &author),
    ] {
        let action = format!("action=\"/api/rescan{query}\"");
        assert!(app.html(page).await.contains(&action), "{page}");
        assert_eq!(rescan(&query).await, back);
    }
    assert_eq!(rescan("?author=//evil.example").await, "/authors");
}

#[tokio::test]
async fn only_the_list_of_books_offers_to_continue_reading() {
    let app = App::new();
    let path = format!("/api/works/{}/progress", app.id());
    app.post(&path, json!({"page": 2})).await;
    let author = app.author("&#60;s&#62;&#38;book").await;
    assert!(app.html("/").await.contains("Continue reading"));
    for path in ["/authors", &author] {
        assert!(!app.html(path).await.contains("Continue reading"));
    }
    assert!(app.html(&author).await.contains("2 / 3"));
}

/// The links to authors on a page, and what follows them in the same place.
fn author_links(page: &str) -> Vec<(String, String)> {
    page.split("<span class=\"folder\">")
        .skip(1)
        .filter(|folder| folder.starts_with("<a "))
        .map(|folder| {
            let (link, rest) = folder.split_once("</a>").unwrap();
            let url = between(link, "<a class=\"by\" href=\"", "\"").remove(0);
            let (_, name) = link.split_once("Author: </span>").unwrap();
            let rest = rest.split("</span>").next().unwrap();
            (url, format!("{name}|{rest}"))
        })
        .collect()
}

#[tokio::test]
async fn a_card_links_to_the_author_apart_from_the_book() {
    let app = App::new();
    app.add_book("架空/シリーズ/海の本");
    app.add_book("架空/山の本");
    app.add_pdf("loose.pdf", &pdf_body());
    let author = app.author("架空").await;
    let own = app.author("&#60;s&#62;&#38;book").await;

    let books = app.html("/").await;
    assert_eq!(
        author_links(&books),
        [
            // The folder of the author is itself the book.
            (own, "&#60;s&#62;&#38;book|".to_owned()),
            (author.clone(), "架空|".to_owned()),
            (author.clone(), "架空| / シリーズ".to_owned()),
        ]
    );
    let page = app.html(&author).await;
    assert!(author_links(&page).is_empty() && page.contains("架空 / シリーズ"));
    for page in [&books, &page, &app.html("/authors").await] {
        for link in between(page, "<a ", "</a>") {
            assert!(!link.contains("<a "));
        }
    }
}

#[tokio::test]
async fn books_to_continue_and_search_results_link_to_the_author() {
    let app = App::new();
    app.add_book("架空/シリーズ/海の本");
    let author = app.author("架空").await;
    let entries = app.library.store().entries(Scope::All).unwrap();
    let book = entries
        .iter()
        .find(|entry| entry.title == "海の本")
        .unwrap();
    fs::write(
        app.root.path().join("架空/シリーズ/海の本/wave.png"),
        png(2),
    )
    .unwrap();
    app.rescan();
    app.post(
        &format!("/api/works/{}/progress", book.id),
        json!({"page": 1}),
    )
    .await;

    let books = app.html("/").await;
    let (resume, _) = books.split_once("All books").unwrap();
    assert_eq!(author_links(resume).len(), 1);

    let marked = "<mark>架空</mark>| / <mark>シリーズ</mark>".to_owned();
    let works = app.search("架空 シリーズ").await;
    assert_eq!(author_links(&works), [(author.clone(), marked)]);
    let files = app.search("wave").await;
    assert_eq!(
        author_links(&files),
        [(author, "架空| / シリーズ".to_owned())]
    );
}

#[tokio::test]
async fn a_cover_drawn_by_a_browser_is_made_anew_and_shown_in_every_list() {
    let app = App::new();
    let id = app.add_pdf("author/a.pdf", &pdf_body());
    let version = app.version(&id).await;
    let author = app.author("author").await;
    let thumb = format!("/api/works/{id}/thumb");
    assert_eq!(app.get(&thumb).await.status(), StatusCode::NOT_FOUND);
    let sent = jpeg(800, 400);

    assert_eq!(
        app.draw(&id, &version, sent.clone()).await,
        StatusCode::NO_CONTENT
    );

    let response = app.get(&thumb).await;
    assert_eq!(response.headers()["content-type"], "image/jpeg");
    let stored = body(response).await;
    assert_ne!(stored, sent);
    let picture = image::load_from_memory_with_format(&stored, ImageFormat::Jpeg).unwrap();
    assert_eq!((picture.width(), picture.height()), (800, 400));
    let image = format!(r#"<img class="art" src="{thumb}" width="800" height="400""#);
    for path in ["/", "/authors", &author] {
        assert!(app.html(path).await.contains(&image), "{path}");
        assert!(app.undrawn(path).await.is_empty(), "{path}");
    }
    assert!(app.search("author").await.contains(&image));
}

#[tokio::test]
async fn a_drawn_cover_outlives_a_restart_and_a_rename_but_not_the_pdf() {
    let app = App::new();
    let id = app.add_pdf("a.pdf", &pdf_body());
    let version = app.version(&id).await;
    app.draw(&id, &version, jpeg(600, 800)).await;
    let stored = app.stored_thumbnails();
    assert_eq!(stored.len(), 1);

    fs::create_dir(app.root.path().join("moved")).unwrap();
    let moved = app.root.path().join("moved/b.pdf");
    fs::rename(app.root.path().join("a.pdf"), &moved).unwrap();
    app.rescan();
    assert_eq!(app.stored_thumbnails(), stored);
    let again = Library::open(app.root.path().to_owned(), app.data.path()).unwrap();
    let entries = again.entries(Scope::All).unwrap();
    let cover = entries.iter().find(|entry| entry.id == id).unwrap().cover;
    assert_eq!(
        cover.map(|size| (size.width, size.height)),
        Some((600, 800))
    );

    fs::remove_file(moved).unwrap();
    app.rescan();
    assert!(app.stored_thumbnails().is_empty());
}

#[tokio::test]
async fn a_cover_of_an_older_version_of_a_pdf_is_refused() {
    let app = App::new();
    let id = app.add_pdf("a.pdf", &pdf_body());
    let old = app.version(&id).await;
    app.draw(&id, &old, jpeg(600, 800)).await;
    let changed = [pdf_body(), b"more".to_vec()].concat();

    // On the disk, but not known before the next scan.
    fs::write(app.root.path().join("a.pdf"), &changed).unwrap();
    assert_eq!(
        app.draw(&id, &old, jpeg(600, 800)).await,
        StatusCode::CONFLICT
    );

    app.rescan();
    assert!(app.stored_thumbnails().is_empty());
    for status in [
        app.draw(&id, &old, jpeg(600, 800)).await,
        app.give_up(&id, &old).await,
    ] {
        assert_eq!(status, StatusCode::CONFLICT);
    }
    assert!(app.stored_thumbnails().is_empty());

    let new = app.version(&id).await;
    assert_ne!(new, old);
    assert_eq!(
        app.draw(&id, &new, jpeg(600, 800)).await,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn a_pdf_that_cannot_be_drawn_is_not_offered_again_until_it_changes() {
    let app = App::new();
    let id = app.add_pdf("a.pdf", &pdf_body());
    let version = app.version(&id).await;

    assert_eq!(app.give_up(&id, &version).await, StatusCode::NO_CONTENT);

    assert!(app.undrawn("/").await.is_empty());
    let thumb = format!("/api/works/{id}/thumb");
    assert_eq!(app.get(&thumb).await.status(), StatusCode::NOT_FOUND);
    app.rescan();
    assert!(app.undrawn("/").await.is_empty());

    app.add_pdf("a.pdf", &[pdf_body(), b"more".to_vec()].concat());
    assert_eq!(app.undrawn("/").await.len(), 1);
}

#[tokio::test]
async fn a_drawn_cover_whose_file_was_removed_is_asked_for_again() {
    let app = App::new();
    let id = app.add_pdf("a.pdf", &pdf_body());
    let version = app.version(&id).await;
    app.draw(&id, &version, jpeg(600, 800)).await;
    let stored = app.stored_thumbnails().remove(0);
    fs::remove_file(app.data.path().join("thumbs").join(stored)).unwrap();

    let response = app.get(&format!("/api/works/{id}/thumb")).await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(app.version(&id).await, version);
}

#[tokio::test]
async fn a_scan_notices_that_the_file_of_a_drawn_cover_was_removed() {
    let app = App::new();
    let id = app.add_pdf("a.pdf", &pdf_body());
    let version = app.version(&id).await;
    app.draw(&id, &version, jpeg(600, 800)).await;
    let stored = app.stored_thumbnails().remove(0);
    fs::remove_file(app.data.path().join("thumbs").join(stored)).unwrap();

    app.rescan();

    assert_eq!(app.version(&id).await, version);
}

#[tokio::test]
async fn a_cover_that_cannot_be_stored_leaves_nothing_behind() {
    let app = App::new();
    let id = app.add_pdf("a.pdf", &pdf_body());
    let version = app.version(&id).await;
    // Something in the way of the last step, when the file is already written.
    let name = format!("{id}-{version}.jpg");
    fs::create_dir(app.data.path().join("thumbs").join(&name)).unwrap();

    let status = app.draw(&id, &version, jpeg(600, 800)).await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(app.stored_thumbnails(), [name]);
}

#[tokio::test]
async fn a_cover_wins_over_a_failure_and_the_first_cover_stays() {
    let app = App::new();
    let id = app.add_pdf("a.pdf", &pdf_body());
    let version = app.version(&id).await;
    let thumb = format!("/api/works/{id}/thumb");

    app.give_up(&id, &version).await;
    app.draw(&id, &version, jpeg(600, 800)).await;
    let first = body(app.get(&thumb).await).await;
    app.give_up(&id, &version).await;
    app.draw(&id, &version, jpeg(300, 200)).await;

    assert_eq!(body(app.get(&thumb).await).await, first);
}

#[tokio::test]
async fn covers_drawn_at_the_same_time_leave_one_whole_file() {
    let app = App::new();
    let id = app.add_pdf("a.pdf", &pdf_body());
    let version = app.version(&id).await;

    let requests: Vec<_> = (0..12)
        .map(|_| {
            let path = format!("/api/works/{id}/thumb?version={version}");
            let request = request(Method::POST, &path)
                .header(header::CONTENT_TYPE, "image/jpeg")
                .body(Body::from(jpeg(600, 800)))
                .unwrap();
            tokio::spawn(app.router.clone().oneshot(request))
        })
        .collect();
    for request in requests {
        let status = request.await.unwrap().unwrap().status();
        assert_eq!(status, StatusCode::NO_CONTENT);
    }

    assert_eq!(app.stored_thumbnails().len(), 1);
    let stored = body(app.get(&format!("/api/works/{id}/thumb")).await).await;
    assert!(image::load_from_memory_with_format(&stored, ImageFormat::Jpeg).is_ok());
}

#[tokio::test]
async fn anything_but_a_small_jpeg_of_a_pdf_is_refused() {
    let app = App::new();
    app.replace_cover(&picture(30, 40));
    let images = app.id();
    let id = app.add_pdf("a.pdf", &pdf_body());
    let version = app.version(&id).await;

    for (body, status) in [
        (picture(30, 40), StatusCode::BAD_REQUEST),
        (jpeg(900, 800), StatusCode::BAD_REQUEST),
        (jpeg(30, 40)[..200].to_vec(), StatusCode::BAD_REQUEST),
        (Vec::new(), StatusCode::BAD_REQUEST),
        (vec![0xff; 1024 * 1024 + 1], StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        assert_eq!(app.draw(&id, &version, body).await, status);
    }
    for other in [images.as_str(), "none", "..%2F..%2Fvolans.db"] {
        let status = app.draw(other, &version, jpeg(30, 40)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    for version in ["", "0", "..%2Fx"] {
        let status = app.draw(&id, version, jpeg(30, 40)).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
    let path = format!("/api/works/{id}/thumb?version={version}");
    let plain = request(Method::POST, &path).body(Body::from(jpeg(30, 40)));
    let status = app.send(plain.unwrap()).await.status();
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let elsewhere = request(Method::POST, &path)
        .header(header::CONTENT_TYPE, "image/jpeg")
        .header("sec-fetch-site", "cross-site")
        .body(Body::from(jpeg(30, 40)));
    let status = app.send(elsewhere.unwrap()).await.status();
    assert_eq!(status, StatusCode::FORBIDDEN);

    assert!(app.stored_thumbnails().is_empty());
}

#[tokio::test]
async fn an_author_with_only_pdfs_offers_all_of_them_until_there_is_a_cover() {
    let app = App::new();
    let first = app.add_pdf("author/1.pdf", &pdf_body());
    let second = app.add_pdf("author/2.pdf", &[pdf_body(), b"2".to_vec()].concat());
    let versions = [app.version(&first).await, app.version(&second).await];
    let both = format!("{first}/{} {second}/{}", versions[0], versions[1]);
    assert_eq!(app.undrawn("/authors").await, [both]);

    app.give_up(&first, &versions[0]).await;
    let rest = format!("{second}/{}", versions[1]);
    assert_eq!(app.undrawn("/authors").await, [rest]);

    app.draw(&second, &versions[1], jpeg(600, 800)).await;
    assert!(app.undrawn("/authors").await.is_empty());
    let page = app.html("/authors").await;
    assert!(page.contains(&format!(r#"src="/api/works/{second}/thumb""#)));
}

#[tokio::test]
async fn a_hidden_book_is_on_no_list_and_in_no_search() {
    let app = App::new();
    app.add_book("架空/海の本");
    app.add_book("架空/山の本");
    fs::write(app.root.path().join("架空/海の本/波.png"), picture(3, 4)).unwrap();
    app.rescan();
    let id = app.id_at("架空/海の本");
    app.post(&format!("/api/works/{id}/progress"), json!({"page": 1}))
        .await;
    assert!(app.html("/").await.contains("Continue reading"));
    for query in ["海", "架空", "波"] {
        assert!(app.search(query).await.contains(&id), "{query}");
    }

    app.hide("架空/海の本").await;

    assert!(!app.html("/").await.contains("Continue reading"));
    for query in ["海", "架空", "波"] {
        let pages = app.shown_pages(query).await;
        assert!(!pages.contains(&id) && !pages.contains("海の本"), "{query}");
    }
    assert!(app.search("波").await.contains("No results for"));
    let authors = app.html("/authors").await;
    assert!(authors.contains("架空") && !authors.contains("2 books"));

    let hidden = app.html("/hidden").await;
    assert!(hidden.contains("海の本") && hidden.contains("Continue reading"));
    assert!(!hidden.contains("山の本"));
    for query in ["海", "架空", "波"] {
        let found = app.search_at("/hidden/search", query).await;
        assert!(found.contains(&id) && !found.contains("山"), "{query}");
    }
    let author = app.author_id("架空/海の本");
    let page = app.html(&format!("/hidden/authors/{author}")).await;
    assert!(page.contains("海の本") && !page.contains("山の本"));

    app.set_hidden(&format!("/works/{id}"), false).await;
    assert!(app.html("/").await.contains("海の本"));
    assert!(app.search("波").await.contains(&id));
    assert!(!app.html("/hidden").await.contains("海の本"));
}

#[tokio::test]
async fn an_author_whose_books_are_all_hidden_is_not_there() {
    let app = App::new();
    app.add_book("架空/海の本");
    let author = app.author("架空").await;
    app.hide("架空/海の本").await;

    // As for an author that was never there, so that nothing tells them apart.
    for path in [author.as_str(), "/authors/none"] {
        let gone = app.get(path).await;
        assert_eq!(gone.status(), StatusCode::SEE_OTHER);
        assert_eq!(gone.headers()["location"], "/authors");
        assert!(text(gone).await.is_empty());
    }
    assert!(!app.html("/authors").await.contains("架空"));
    let hidden = app.html("/hidden/authors").await;
    assert!(hidden.contains("架空") && hidden.contains(&format!("href=\"/hidden{author}\"")));
    let other = app.author("&#60;s&#62;&#38;book").await;
    assert_eq!(
        app.leads_to(&format!("/hidden{other}")).await,
        "/hidden/authors"
    );
}

#[tokio::test]
async fn neither_covers_nor_drawings_of_hidden_books_are_asked_for() {
    let app = App::new();
    app.add_book("作者/絵の本");
    let pdf = app.add_pdf("作者/文書.pdf", &pdf_body());
    let image = app.id_at("作者/絵の本");
    assert!(app.html("/authors").await.contains(&image));
    app.hide("作者/絵の本").await;
    assert!(!app.html("/authors").await.contains(&image));
    assert!(app.html("/authors").await.contains(&pdf));
    app.hide("作者/文書.pdf").await;
    for path in ["/", "/authors"] {
        assert!(app.undrawn(path).await.is_empty(), "{path}");
    }
    assert!(app.undrawn("/hidden").await[0].starts_with(&pdf));
}

#[tokio::test]
async fn files_left_out_of_a_search_do_not_count_hidden_books() {
    let app = App::new();
    let folder = app.root.path().join("架空/多い本");
    fs::create_dir_all(&folder).unwrap();
    for number in 0..120 {
        fs::write(folder.join(format!("葉{number}.png")), png(number)).unwrap();
    }
    app.rescan();
    assert!(app.search("葉").await.contains("20 more not shown"));
    app.hide("架空/多い本").await;
    let found = app.search("葉").await;
    assert!(found.contains("No results for") && !found.contains("more not shown"));
    let hidden = app.search_at("/hidden/search", "葉").await;
    assert!(hidden.contains("20 more not shown"));
}

#[tokio::test]
async fn files_that_could_not_be_added_to_a_hidden_book_are_not_named() {
    let app = App::new();
    app.add_book("架空/海の本");
    app.add_book("架空/山の本");
    for folder in ["架空/海の本", "架空/山の本"] {
        fs::write(app.root.path().join(folder).join("空.png"), b"").unwrap();
    }
    app.rescan();
    let issues = async |path: &str| app.html(path).await;
    assert!(issues("/").await.contains("2 items could not be added"));

    app.hide("架空/海の本").await;
    assert!(issues("/").await.contains("1 item could not be added"));
    let shown = issues("/issues").await;
    assert!(shown.contains("山の本") && !shown.contains("海の本"));
    let hidden = issues("/hidden/issues").await;
    assert!(hidden.contains("海の本") && !hidden.contains("山の本"));
    let list = issues("/hidden").await;
    assert!(list.contains("1 item could not be added") && list.contains("\"/hidden/issues\""));

    let author = app.author_id("架空/海の本");
    app.set_hidden(&format!("/authors/{author}"), true).await;
    assert!(!issues("/").await.contains("could not be added"));
    assert!(!issues("/issues").await.contains("架空"));
}

#[tokio::test]
async fn a_hidden_author_hides_what_is_added_or_moved_there_even_under_a_new_name() {
    let app = App::new();
    app.add_book("架空/海の本");
    app.add_book("別人/山の本");
    let author = app.author("架空").await;
    app.set_hidden(&author, true).await;
    assert!(!app.shown_pages("海").await.contains("海の本"));

    fs::create_dir(app.root.path().join("架空/川の本")).unwrap();
    fs::write(app.root.path().join("架空/川の本/1.png"), picture(5, 6)).unwrap();
    app.rename("別人/山の本", "架空/山の本");
    for name in ["海の本", "川の本", "山の本"] {
        assert!(!app.shown_pages("本").await.contains(name), "{name}");
    }

    app.rename("架空", "改名");
    assert!(!app.shown_pages("改名").await.contains("改名"));
    fs::create_dir(app.root.path().join("改名/空の本")).unwrap();
    fs::write(app.root.path().join("改名/空の本/1.png"), picture(7, 8)).unwrap();
    app.rescan();
    assert!(!app.shown_pages("空").await.contains("空の本"));
    assert!(app.html("/hidden").await.contains("空の本"));

    app.rename("改名/海の本", "別人/海の本");
    assert!(!app.shown_pages("海").await.contains("海の本"));

    let author = format!("/authors/{}", app.author_id("改名/空の本"));
    app.set_hidden(&author, false).await;
    assert!(app.html(&author).await.contains("空の本"));
    assert!(app.html("/hidden").await.contains("海の本"));
    assert!(!app.html("/hidden/authors").await.contains("改名"));
}

#[tokio::test]
async fn a_hidden_author_without_books_can_still_be_shown_again() {
    let app = App::new();
    app.add_book("架空/海の本");
    let author = app.author("架空").await;
    app.set_hidden(&author, true).await;
    fs::remove_dir_all(app.root.path().join("架空")).unwrap();
    app.rescan();

    assert!(app.html("/hidden/authors").await.contains("0 books"));
    let page = app.html(&format!("/hidden{author}")).await;
    assert!(page.contains("No hidden books in this folder now."));
    app.set_hidden(&author, false).await;
    assert!(!app.html("/hidden/authors").await.contains("架空"));
    let path = format!("/api{author}/hidden");
    let gone = app.post(&path, json!({"hidden": true})).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_hidden_book_still_opens_by_its_address_and_leads_to_the_hidden_list() {
    let app = App::new();
    app.add_book("架空/海の本");
    let pdf = app.add_pdf("架空/文書.pdf", &pdf_body());
    let id = app.hide("架空/海の本").await;
    app.hide("架空/文書.pdf").await;
    for path in [
        format!("/works/{id}"),
        format!("/api/works/{id}"),
        format!("/api/works/{id}/pages/1"),
        format!("/api/works/{id}/thumb"),
        format!("/api/works/{pdf}/file"),
    ] {
        assert_eq!(app.get(&path).await.status(), StatusCode::OK, "{path}");
    }
    let path = format!("/api/works/{id}/progress");
    let saved = app.post(&path, json!({"page": 1})).await;
    assert_eq!(saved.status(), StatusCode::NO_CONTENT);

    let list = async |path: &str| between(&app.html(path).await, "id=\"list\" href=\"", "\"");
    let author = app.author_id("架空/海の本");
    assert_eq!(list(&format!("/works/{id}")).await, ["/hidden"]);
    assert_eq!(
        list(&format!("/works/{id}?author={author}")).await,
        [format!("/hidden/authors/{author}")]
    );
}

#[tokio::test]
async fn the_hidden_lists_stay_among_themselves() {
    let app = App::new();
    app.add_book("架空/海の本");
    app.hide("架空/海の本").await;
    let author = app.author_id("架空/海の本");
    let page = format!("/hidden/authors/{author}");
    for (path, query) in [
        ("/hidden", "?hidden".to_owned()),
        ("/hidden/authors", "?hidden&author=".to_owned()),
        (&page, format!("?hidden&author={author}")),
    ] {
        let html = app.html(path).await;
        assert!(html.contains("action=\"/hidden/search\""), "{path}");
        assert!(html.contains("<title>Volans</title>"), "{path}");
        let action = format!("action=\"/api/rescan{}\"", query.replace('&', "&#38;"));
        assert!(html.contains(&action), "{path}");
        let back = app.post(&format!("/api/rescan{query}"), json!({})).await;
        assert_eq!(back.headers()["location"], path);
    }
    let links = author_links(&app.html("/hidden").await);
    assert_eq!(links, [(page, "架空|".to_owned())]);
    let back = app.post("/api/rescan?hidden&author=none", json!({})).await;
    assert_eq!(back.headers()["location"], "/hidden/authors");
    assert!(
        app.html("/hidden/issues")
            .await
            .contains("href=\"/hidden\"")
    );
}

#[tokio::test]
async fn invalid_requests_to_hide_are_refused() {
    let app = App::new();
    app.add_pdf("a.pdf", &pdf_body());
    let work = format!("/api/works/{}/hidden", app.id());
    for body in [
        json!({}),
        json!({"hidden": 1}),
        json!({"hidden": "true"}),
        json!({"hidden": true, "path": "x"}),
    ] {
        assert!(app.post(&work, body).await.status().is_client_error());
    }
    let none = app.library.author_id(b"a.pdf", true);
    for (path, status) in [
        ("/api/works/none/hidden", StatusCode::NOT_FOUND),
        ("/api/authors/none/hidden", StatusCode::NOT_FOUND),
        ("/api/authors/..%2Fa/hidden", StatusCode::NOT_FOUND),
        (
            &format!("/api/authors/{none}/hidden"),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response = app.post(path, json!({"hidden": true})).await;
        assert_eq!(response.status(), status, "{path}");
    }
    let request = request(Method::POST, &work)
        .header("sec-fetch-site", "cross-site")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"hidden": true}"#))
        .unwrap();
    assert_eq!(app.send(request).await.status(), StatusCode::FORBIDDEN);
    assert!(app.html("/hidden").await.contains("No hidden books."));
}

#[tokio::test]
async fn hiding_while_searching_and_scanning_does_not_get_stuck() {
    let app = App::new();
    app.add_book("架空/海の本");
    let id = app.id_at("架空/海の本");
    let author = app.author_id("架空/海の本");
    let (library, id, author) = (&app.library, &id, &author);
    let search = || {
        let entries = library.entries(Scope::Shown).unwrap();
        library.search(&["本".to_owned()], &entries).unwrap();
    };
    std::thread::scope(|scope| {
        scope.spawn(|| (0..50).for_each(|_| search()));
        scope.spawn(|| {
            (0..50).for_each(|_| {
                library.rescan().unwrap();
            })
        });
        for round in 0..50 {
            let hidden = round % 2 == 0;
            library.store().set_hidden(id, hidden).unwrap();
            library.set_author_hidden(author, hidden, None).unwrap();
        }
    });
}

/// The URLs of the buttons that hide or show, and what they do.
fn hide_buttons(page: &str) -> Vec<(String, bool)> {
    page.split("data-put=\"")
        .skip(1)
        .map(|rest| {
            let (url, rest) = rest.split_once('"').unwrap();
            let (rest, _) = rest.split_once('>').unwrap();
            (url.to_owned(), rest.contains(" data-hidden"))
        })
        .collect()
}

#[tokio::test]
async fn every_card_has_a_button_that_hides_or_shows_it() {
    let app = App::new();
    app.add_book("架空/海の本");
    app.add_book("架空/山の本");
    let sea = app.hide("架空/海の本").await;
    let mountain = app.id_at("架空/山の本");
    let author = app.author_id("架空/海の本");
    let work = |id: &str| format!("/api/works/{id}/hidden");
    let whole = format!("/api/authors/{author}/hidden");

    let page = format!("/authors/{author}");
    let shown = [(whole.clone(), false), (work(&mountain), false)];
    assert_eq!(hide_buttons(&app.html(&page).await), shown);
    let hidden = [(whole.clone(), true), (work(&sea), true)];
    let html = app.html(&format!("/hidden{page}")).await;
    assert_eq!(hide_buttons(&html), hidden);
    assert_eq!(hide_buttons(&app.html("/hidden").await), hidden[1..]);
    assert_eq!(
        hide_buttons(&app.html("/hidden/authors").await),
        hidden[..1]
    );
    assert!(hide_buttons(&app.html("/").await).contains(&shown[1]));
    assert_eq!(hide_buttons(&app.search("山").await), shown[1..]);
    // A file that was found is a row of its book, which the row hides too.
    let found = hide_buttons(&app.search("1.png").await);
    assert!(found.contains(&shown[1]) && !found.iter().any(|(url, _)| *url == work(&sea)));
    let found = app.search_at("/hidden/search", "1.png").await;
    assert_eq!(hide_buttons(&found), hidden[1..]);
    for (url, hides) in [(&shown[1].0, true), (&whole, false)] {
        let response = app.post(url, json!({"hidden": hides})).await;
        assert_eq!(response.status(), StatusCode::OK);
    }
}

#[tokio::test]
async fn books_without_an_author_are_hidden_only_one_by_one() {
    let app = App::new();
    let pdf = app.add_pdf("a.pdf", &pdf_body());
    let none = app.library.author_id(b"a.pdf", true);
    assert!(!app.html("/authors").await.contains(&format!("/{none}/hid")));
    let page = app.html(&format!("/authors/{none}")).await;
    let button = (format!("/api/works/{pdf}/hidden"), false);
    assert_eq!(hide_buttons(&page), [button]);
    assert!(!page.contains("whole author"));
}

#[tokio::test]
async fn the_way_to_hidden_books_looks_the_same_whether_there_are_any() {
    let app = App::new();
    app.add_book("架空/海の本");
    let tabs = async |path: &str| {
        let html = app.html(path).await;
        between(&html, "<div class=\"tabs\">", "<main>").remove(0)
    };
    let before = tabs("/").await;
    assert!(before.contains("id=\"to-hidden\">Hidden</a>") && before.contains("<dialog"));
    app.hide("架空/海の本").await;
    assert_eq!(tabs("/").await, before);

    let author = app.author_id("架空/海の本");
    for path in [
        "/hidden",
        "/hidden/authors",
        &format!("/hidden/authors/{author}"),
    ] {
        let tabs = tabs(path).await;
        assert!(
            !tabs.contains("<dialog") && !tabs.contains("to-hidden"),
            "{path}"
        );
        assert!(tabs.contains("<a href=\"/\">Books</a>"), "{path}");
        assert!(tabs.contains("<a href=\"/authors\">Authors</a>"), "{path}");
    }
}

#[tokio::test]
async fn a_hidden_book_copied_before_it_is_removed_never_shows() {
    let app = App::new();
    app.add_book("架空/秘密");
    app.hide("架空/秘密").await;

    app.add_book("別の棚/秘密");
    assert!(!app.shown_pages("秘密").await.contains("秘密"));
    fs::remove_dir_all(app.root.path().join("架空")).unwrap();
    app.rescan();
    assert!(!app.shown_pages("秘密").await.contains("秘密"));
    assert!(app.html("/hidden").await.contains("秘密"));
}

#[tokio::test]
async fn skipped_items_are_counted_on_their_own_side() {
    let app = App::new();
    app.add_book("架空/一巻");
    let author = app.author_id("架空");
    app.set_hidden(&format!("/authors/{author}"), true).await;
    for path in ["架空/二巻", "新刊", "新刊二"] {
        let folder = app.root.path().join(path);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("1.png"), picture(30, 40)).unwrap();
    }
    // All files are recent, so the known books are skipped too.
    let summary = app.library.rescan_at(SystemTime::now()).unwrap();

    assert_eq!(summary.deferred, 5);
    assert!(app.html("/").await.contains("Skipped 3 items"));
    assert!(app.html("/hidden").await.contains("Skipped 2 items"));
}

#[tokio::test]
async fn a_search_includes_hidden_books_only_on_request() {
    let app = App::new();
    app.add_pdf("架空/海の本.pdf", &pdf_body());
    app.add_book("架空/海の絵/一");
    let before = app.search("海").await;
    assert!(!before.contains("Hidden") && !before.contains("class=\"tag"));
    let id = app.hide("架空/海の本.pdf").await;

    let shown = app.search("海").await;
    assert!(!shown.contains("海の本") && !shown.contains(&id) && !shown.contains("Hidden"));
    assert!(shown.contains("(1)"));
    for (body, includes) in [("1", true), ("0", false), ("", false), ("true", false)] {
        let html = app.search_with("/search", "海", body).await;
        assert_eq!(html.contains(&id), includes, "{body}");
        assert_eq!(html == shown, !includes, "{body}");
    }
    let hidden = app.search("海").await;
    let only = app.search_with("/hidden/search", "海", "1").await;
    assert_eq!(hidden, shown);
    assert!(only.contains(&id) && !only.contains("海の絵") && !only.contains("class=\"tag"));
}

#[tokio::test]
async fn hidden_books_and_their_files_are_marked_among_shown_ones() {
    let app = App::new();
    app.add_book("架空/海");
    fs::write(app.root.path().join("架空/海/wave.png"), picture(31, 40)).unwrap();
    app.rescan();
    app.add_book("別の棚/山");
    fs::write(app.root.path().join("別の棚/山/wave.png"), picture(32, 40)).unwrap();
    app.rescan();
    app.hide("架空/海").await;

    let marks = async |query: &str| {
        let html = app.search_with("/search", query, "1").await;
        let items: Vec<_> = html.split("<li").skip(1).map(str::to_owned).collect();
        let mark = |item: &String| {
            let spoken = item.contains("<span class=\"tag vh\">Hidden: </span>");
            let seen = item.contains("<span class=\"tag\" aria-hidden=\"true\"><svg");
            assert_eq!(spoken, seen);
            let author = item.contains("/hidden/authors/");
            assert_eq!(author, seen);
            (item.contains("架空"), seen)
        };
        items.iter().map(mark).collect::<Vec<_>>()
    };
    for query in ["棚", "架空", "wave"] {
        let marks = marks(query).await;
        assert!(!marks.is_empty(), "{query}");
        assert!(marks.iter().all(|(hidden, marked)| hidden == marked));
    }
    assert_eq!(marks("wave").await.len(), 2);
}

#[tokio::test]
async fn results_with_hidden_books_say_what_their_buttons_do_even_for_files_alone() {
    let app = App::new();
    app.add_book("架空/海");
    fs::write(app.root.path().join("架空/海/wave.png"), picture(31, 40)).unwrap();
    app.rescan();
    const HELP: &str = "Books marked Hidden stay in these results.";

    for (query, found) in [("海", true), ("wave", true), ("none", false)] {
        let with_hidden = app.search_with("/search", query, "1").await;
        assert_eq!(with_hidden.contains(HELP), found, "{query}");
        assert!(!app.search(query).await.contains(HELP), "{query}");
        let hidden_side = app.search_with("/hidden/search", query, "1").await;
        assert!(!hidden_side.contains(HELP), "{query}");
    }
    let files = app.search_with("/search", "wave", "1").await;
    assert!(!files.contains("Books and folders matching"));
}

#[tokio::test]
async fn hidden_books_can_be_included_only_from_the_shown_side() {
    let app = App::new();
    let html = app.html("/").await;
    assert!(html.contains("Include hidden books") && !html.contains("checked"));
    assert!(app.html("/authors").await.contains("Include hidden books"));
    for path in ["/hidden", "/hidden/authors"] {
        assert!(!app.html(path).await.contains("Include hidden books"));
    }
}

#[tokio::test]
async fn taking_back_a_hidden_author_shows_a_book_found_since_and_keeps_one_hidden_before() {
    let app = App::new();
    app.add_other_book("架空/海の本", 31);
    app.add_other_book("架空/山の本", 32);
    let author = app.author("架空").await;
    let sea = app.hide("架空/海の本").await;

    let before = app.set_hidden(&author, true).await;
    assert_eq!(
        before,
        json!({"changed": true, "kept": [sea], "rule": false})
    );
    let again = app.set_hidden(&author, true).await;
    assert_eq!(
        (&again["changed"], &again["rule"]),
        (&json!(false), &json!(true))
    );
    assert_eq!(again["kept"].as_array().unwrap().len(), 2);
    app.add_other_book("架空/川の本", 33);
    assert!(!app.html("/").await.contains("の本"));
    let status = app.take_back(&author, false, &before).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let shown = app.html("/").await;
    assert!(shown.contains("山の本") && shown.contains("川の本") && !shown.contains("海の本"));
    let hidden = app.html("/hidden").await;
    assert!(hidden.contains(&sea) && !hidden.contains("川の本"));
    assert!(app.library.store().hidden_folders().unwrap().is_empty());
}

#[tokio::test]
async fn taking_back_a_shown_author_hides_a_book_found_since_and_keeps_one_shown_before() {
    let app = App::new();
    app.add_other_book("架空/海の本", 31);
    app.add_other_book("架空/山の本", 32);
    let author = app.author("架空").await;
    app.set_hidden(&author, true).await;
    let sea = app.id_at("架空/海の本");
    let one = app.set_hidden(&format!("/works/{sea}"), false).await;
    assert_eq!(one, json!({"changed": true, "kept": [], "rule": false}));

    let before = app.set_hidden(&author, false).await;
    assert_eq!(
        before,
        json!({"changed": true, "kept": [sea], "rule": true})
    );
    app.add_other_book("架空/川の本", 33);
    assert!(app.html("/").await.contains("川の本"));
    let status = app.take_back(&author, true, &before).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let shown = app.html("/").await;
    assert!(shown.contains("海の本") && !shown.contains("山の本") && !shown.contains("川の本"));
    let folders = app.library.store().hidden_folders().unwrap();
    assert_eq!(folders, ["架空".as_bytes()]);
}

#[tokio::test]
async fn taking_back_a_shown_book_hides_a_copy_found_since() {
    let app = App::new();
    app.add_book("架空/海の本");
    let sea = format!("/works/{}", app.hide("架空/海の本").await);

    let before = app.set_hidden(&sea, false).await;
    app.add_book("別の人/海の本の写し");
    assert!(app.html("/").await.contains("海の本の写し"));
    let status = app.take_back(&sea, true, &before).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    assert!(!app.html("/").await.contains("海の本"));
    assert!(app.html("/hidden").await.contains("海の本の写し"));
}

#[tokio::test]
async fn taking_back_a_hidden_book_shows_a_copy_found_since() {
    let app = App::new();
    app.add_book("架空/海の本");
    let id = app.id_at("架空/海の本");
    let sea = format!("/works/{id}");

    let before = app.set_hidden(&sea, true).await;
    assert_eq!(before, json!({"changed": true, "kept": [], "rule": false}));
    app.add_book("別の人/海の本の写し");
    assert!(!app.html("/").await.contains("海の本"));
    let status = app.take_back(&sea, false, &before).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let shown = app.html("/").await;
    assert!(shown.contains("海の本の写し") && shown.contains(&id));
    assert!(!app.html("/hidden").await.contains("海の本"));
}

#[tokio::test]
async fn a_press_that_changes_nothing_says_so() {
    let app = App::new();
    app.add_book("架空/海の本");
    let author = app.author("架空").await;
    let id = app.hide("架空/海の本").await;
    app.set_hidden(&author, true).await;

    let book = app.set_hidden(&format!("/works/{id}"), true).await;
    assert_eq!(book, json!({"changed": false, "kept": [id], "rule": false}));
    let whole = app.set_hidden(&author, true).await;
    assert_eq!(whole, json!({"changed": false, "kept": [id], "rule": true}));
}

#[tokio::test]
async fn a_book_that_is_missing_can_be_taken_back_and_a_renamed_author_cannot() {
    let app = App::new();
    app.add_book("架空/海の本");
    let author = app.author("架空").await;
    let sea = format!("/works/{}", app.hide("架空/海の本").await);
    let book = app.set_hidden(&sea, false).await;
    let whole = app.set_hidden(&author, true).await;
    app.take_back(&author, false, &whole).await;

    fs::remove_dir_all(app.root.path().join("架空")).unwrap();
    app.rescan();
    let status = app.take_back(&sea, true, &book).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    app.add_book("改名/海の本");
    assert!(app.html("/hidden").await.contains("海の本"));
    assert!(!app.html("/").await.contains("海の本"));

    let status = app.take_back(&author, true, &whole).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn taking_back_is_refused_for_unknown_books_and_rules_through_a_book() {
    let app = App::new();
    app.add_book("架空/海の本");
    let id = app.id_at("架空/海の本");
    for (path, body, status) in [
        (
            "/api/works/none/hidden".to_owned(),
            json!({"hidden": true, "back": {"kept": [id], "rule": false}}),
            StatusCode::NOT_FOUND,
        ),
        (
            format!("/api/works/{id}/hidden"),
            json!({"hidden": true, "back": {"kept": [], "rule": true}}),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("/api/works/{id}/hidden"),
            json!({"hidden": true, "back": {"kept": []}}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            format!("/api/works/{id}/hidden"),
            json!({"hidden": true, "back": {"changed": true, "kept": [], "rule": false}}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        assert_eq!(app.post(&path, body).await.status(), status);
    }
    assert!(app.html("/").await.contains("海の本"));
}
