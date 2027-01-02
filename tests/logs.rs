//! In a file of its own, because the log of a program can be captured only once.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use std::fs;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tempfile::TempDir;
use tower::ServiceExt;
use tracing_subscriber::fmt::MakeWriter;
use volans::library::Library;
use volans::scan::SETTLE_TIME;
use volans::store::Scope;
use volans::web::{self, Guard};

const HIDE: &str = r#"{"hidden": true}"#;
const SHOW: &str = r#"{"hidden": false}"#;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl MakeWriter<'_> for Log {
    type Writer = Self;

    fn make_writer(&self) -> Self {
        self.clone()
    }
}

#[tokio::test]
async fn the_log_has_neither_names_nor_ids_of_authors_nor_the_key() {
    let log = Log::default();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(log.clone())
        .init();
    let (root, data) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let book = root.path().join("Madeup/Sea");
    fs::create_dir_all(&book).unwrap();
    fs::write(book.join("1.png"), b"\x89PNG\r\n\x1a\n1").unwrap();
    let key = data.path().join("authors.key");
    fs::write(&key, b"damaged").unwrap();
    let library = Library::open(fs::canonicalize(root.path()).unwrap(), data.path()).unwrap();
    library
        .rescan_at(SystemTime::now() + SETTLE_TIME * 2)
        .unwrap();
    let author = library.authors(Scope::All).unwrap().remove(0);
    let work = &author.works[0].id;
    let id = &author.id;
    let router = web::router(Arc::new(library), Guard::ThisMachine { port: 4870 });

    for (path, status) in [
        ("/authors".to_owned(), StatusCode::OK),
        (format!("/authors/{id}"), StatusCode::OK),
        (format!("/works/{work}?author={id}"), StatusCode::OK),
        ("/authors/Madeup".to_owned(), StatusCode::NOT_FOUND),
    ] {
        let request = Request::get(path)
            .header(header::HOST, "127.0.0.1:4870")
            .body(Body::empty())
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
    }

    for (path, body, status) in [
        (
            format!("/api/works/{work}/hidden"),
            HIDE,
            StatusCode::NO_CONTENT,
        ),
        (
            format!("/api/authors/{id}/hidden"),
            HIDE,
            StatusCode::NO_CONTENT,
        ),
        ("/hidden".to_owned(), "", StatusCode::OK),
        ("/hidden/authors".to_owned(), "", StatusCode::OK),
        (format!("/hidden/authors/{id}"), "", StatusCode::OK),
        ("/hidden/issues".to_owned(), "", StatusCode::OK),
        ("/api/rescan?hidden".to_owned(), "{}", StatusCode::SEE_OTHER),
        (
            "/api/works/Madeup/hidden".to_owned(),
            HIDE,
            StatusCode::NOT_FOUND,
        ),
        (
            format!("/api/authors/{id}/hidden"),
            SHOW,
            StatusCode::NO_CONTENT,
        ),
    ] {
        let method = if body.is_empty() { "GET" } else { "POST" };
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "127.0.0.1:4870")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
    }

    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("/hidden/authors/{id}") && log.contains("/api/works/{id}/hidden"));
    assert!(log.contains("/authors/{id}") && log.contains("was damaged"));
    let key = fs::read(key).unwrap();
    let hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
    for secret in ["Madeup", "Sea", id, &hex, &format!("{key:?}")] {
        assert!(!log.contains(secret));
    }
}
