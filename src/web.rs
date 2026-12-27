use crate::library::{self, Library, THUMBNAIL_SHARES, Thumbnail, unix_seconds};
use crate::natural::{NaturalKey, display_name};
use crate::scan::IssueReason;
use crate::store::{Entry, Update};
use crate::thumb::Size;
use askama::Template;
use axum::extract::{MatchedPath, Path, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::Semaphore;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
    img-src 'self' blob:; connect-src 'self'; worker-src 'self'; font-src 'self'; \
    frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

const SECURITY_HEADERS: [(HeaderName, HeaderValue); 5] = [
    (
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-transform"),
    ),
    (
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    ),
    (
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    ),
    (
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    ),
    (
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    ),
];

const JS: &str = "text/javascript; charset=utf-8";
const ASSETS: [(&str, &str, &str); 6] = [
    (
        "style.css",
        "text/css; charset=utf-8",
        include_str!("../web/static/style.css"),
    ),
    ("list.js", JS, include_str!("../web/dist/list.js")),
    ("nav.js", JS, include_str!("../web/dist/nav.js")),
    ("pages.js", JS, include_str!("../web/dist/pages.js")),
    ("progress.js", JS, include_str!("../web/dist/progress.js")),
    ("reader.js", JS, include_str!("../web/dist/reader.js")),
];

pub fn router(library: Arc<Library>, port: u16) -> Router {
    let shares = Arc::new(Semaphore::new(THUMBNAIL_SHARES as usize));
    Router::new()
        .route("/", get(index))
        .route("/issues", get(issues))
        .route("/works/{id}", get(reader))
        .route("/api/works/{id}", get(work))
        .route("/api/works/{id}/pages/{number}", get(page))
        .route(
            "/api/works/{id}/thumb",
            get(move |library, id| thumb(library, id, shares)),
        )
        .route("/api/works/{id}/progress", post(save))
        .route("/api/rescan", post(rescan))
        .route("/static/{name}", get(asset))
        .route("/favicon.ico", get(StatusCode::NO_CONTENT))
        .route("/healthz", get(StatusCode::NO_CONTENT))
        .with_state(library)
        .layer(middleware::from_fn_with_state(port, only_this_machine))
        .layer(middleware::from_fn(log_and_harden))
}

async fn log_and_harden(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    // The raw path is not logged: whatever a client sends would end up there.
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| "(none)".to_owned(), |path| path.as_str().to_owned());
    let mut response = next.run(request).await;
    response.headers_mut().extend(SECURITY_HEADERS);
    tracing::info!(%method, route, status = response.status().as_u16(), "request");
    response
}

/// Without authentication, a web page elsewhere could read the library by
/// pointing its own host name at 127.0.0.1, or post to it across sites.
async fn only_this_machine(State(port): State<u16>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let host = text(headers, &header::HOST);
    let known_host = ["127.0.0.1", "localhost"]
        .iter()
        .any(|name| host == Some(&format!("{name}:{port}")));
    // Not `Origin`: `no-referrer` turns it into `null` for our own forms.
    let cross_site = request.method() == Method::POST
        && text(headers, &HeaderName::from_static("sec-fetch-site"))
            .is_some_and(|site| site != "same-origin" && site != "none");
    if !known_host || cross_site {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

fn text<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

struct Failure(StatusCode);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let message = match self.0 {
            StatusCode::NOT_FOUND => "見つかりません．",
            StatusCode::BAD_REQUEST => "リクエストが正しくありません．",
            _ => "サーバーでエラーが起きました．",
        };
        (self.0, message).into_response()
    }
}

impl From<library::Error> for Failure {
    fn from(error: library::Error) -> Self {
        tracing::error!(%error, "request failed");
        Self(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

const NOT_FOUND: Failure = Failure(StatusCode::NOT_FOUND);
const INTERNAL: Failure = Failure(StatusCode::INTERNAL_SERVER_ERROR);

async fn blocking<T: Send + 'static>(
    library: Arc<Library>,
    work: impl FnOnce(&Library) -> Result<T, library::Error> + Send + 'static,
) -> Result<T, Failure> {
    tokio::task::spawn_blocking(move || work(&library))
        .await
        .map_err(|_| INTERNAL)?
        .map_err(Failure::from)
}

fn render(template: &impl Template) -> Result<Html<String>, Failure> {
    template.render().map(Html).map_err(|_| INTERNAL)
}

struct Card {
    id: String,
    title: String,
    folder: String,
    page_count: u32,
    page: Option<u32>,
    cover: Option<Size>,
}

impl Card {
    fn new(entry: &Entry) -> Self {
        let folder = match entry.path.iter().rposition(|&byte| byte == b'/') {
            Some(end) => display_name(&entry.path[..end]).replace('/', " / "),
            None => String::new(),
        };
        Self {
            id: entry.id.clone(),
            title: entry.title.clone(),
            folder,
            page_count: entry.page_count,
            page: entry.progress.map(|progress| progress.page),
            cover: entry.cover,
        }
    }

    fn shape(&self) -> &'static str {
        match self.cover {
            Some(Size { width, height }) if width / 3 >= height => "is-wide is-banner",
            Some(Size { width, height }) if width > height => "is-wide",
            Some(Size { width, height }) if height / 3 >= width => "is-strip",
            _ => "",
        }
    }

    fn finished(&self) -> bool {
        self.page == Some(self.page_count)
    }
}

#[derive(Template)]
#[template(path = "index.html")]
struct IndexTemplate {
    resume: Vec<Card>,
    works: Vec<Card>,
    summary: library::Summary,
}

async fn index(State(library): State<Arc<Library>>) -> Result<Html<String>, Failure> {
    let (mut entries, summary) = blocking(library, |library| {
        Ok((library.store().entries()?, library.summary()))
    })
    .await?;
    entries
        .sort_by_cached_key(|entry| (NaturalKey::new(entry.title.as_bytes()), entry.path.clone()));
    let works = entries.iter().map(Card::new).collect();
    entries.retain(|entry| {
        entry
            .progress
            .is_some_and(|progress| progress.page < entry.page_count)
    });
    entries
        .sort_by_key(|entry| std::cmp::Reverse(entry.progress.map(|progress| progress.updated_at)));
    render(&IndexTemplate {
        resume: entries.iter().map(Card::new).collect(),
        works,
        summary,
    })
}

struct IssueRow {
    path: String,
    reason: &'static str,
}

#[derive(Template)]
#[template(path = "issues.html")]
struct IssuesTemplate {
    issues: Vec<IssueRow>,
}

async fn issues(State(library): State<Arc<Library>>) -> Result<Html<String>, Failure> {
    let issues = blocking(library, |library| Ok(library.store().issues()?)).await?;
    let issues = issues
        .into_iter()
        .map(|issue| IssueRow {
            path: display_name(&issue.path),
            reason: match issue.reason {
                IssueReason::Empty => "中身が空です",
                IssueReason::UnsupportedFormat => "対応していない形式です",
                IssueReason::TooLarge => "ファイルが大きすぎます（上限 128 MiB）",
                IssueReason::Unreadable => "読み取れません",
                IssueReason::TooDeep => "フォルダの階層が深すぎます（上限 8 階層）",
                IssueReason::OutsideFolder => {
                    "蔵書フォルダの直下にあります．作品ごとのフォルダに入れてください"
                }
            },
        })
        .collect();
    render(&IssuesTemplate { issues })
}

#[derive(Template)]
#[template(path = "reader.html")]
struct ReaderTemplate {
    id: String,
    title: String,
    page_count: u32,
}

async fn reader(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
) -> Result<Html<String>, Failure> {
    let (id, details) = blocking(library, |library| {
        let details = library.store().details(&id)?;
        Ok((id, details))
    })
    .await?;
    let details = details.ok_or(NOT_FOUND)?;
    render(&ReaderTemplate {
        id,
        title: details.title,
        page_count: details.page_count,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkBody {
    page_count: u32,
    page: u32,
}

async fn work(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
) -> Result<Json<WorkBody>, Failure> {
    let details = blocking(library, move |library| Ok(library.store().details(&id)?))
        .await?
        .ok_or(NOT_FOUND)?;
    Ok(Json(WorkBody {
        page_count: details.page_count,
        page: details.page,
    }))
}

async fn page(
    State(library): State<Arc<Library>>,
    Path((id, number)): Path<(String, String)>,
) -> Result<Response, Failure> {
    let number = number.parse().map_err(|_| NOT_FOUND)?;
    let (kind, body) = blocking(library, move |library| library.read_page(&id, number))
        .await?
        .ok_or(NOT_FOUND)?;
    Ok(([(header::CONTENT_TYPE, kind.mime())], body).into_response())
}

async fn thumb(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
    shares: Arc<Semaphore>,
) -> Result<Response, Failure> {
    let (id, found) = blocking(library.clone(), |library| {
        let found = library.thumbnail(&id)?;
        Ok((id, found))
    })
    .await?;
    let found = match found {
        Thumbnail::Absent(needed) => {
            let share = shares
                .acquire_many_owned(needed)
                .await
                .map_err(|_| INTERNAL)?;
            // The share moves into the work itself: when the browser gives up,
            // this handler is dropped but the decoding goes on.
            blocking(library, move |library| {
                let _share = share;
                library.make_thumbnail(&id)
            })
            .await?
        }
        found => found,
    };
    match found {
        Thumbnail::Ready(body) => {
            Ok(([(header::CONTENT_TYPE, "image/jpeg")], body).into_response())
        }
        Thumbnail::Absent(_) | Thumbnail::Unavailable => Err(NOT_FOUND),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveBody {
    page: u32,
}

async fn save(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
    Json(body): Json<SaveBody>,
) -> Result<StatusCode, Failure> {
    let update = blocking(library, move |library| {
        let now = unix_seconds(SystemTime::now());
        Ok(library.store().update(&id, body.page, now)?)
    })
    .await?;
    match update {
        Update::Saved => Ok(StatusCode::NO_CONTENT),
        Update::UnknownWork => Err(NOT_FOUND),
        Update::PageOutOfRange => Err(Failure(StatusCode::BAD_REQUEST)),
    }
}

async fn rescan(State(library): State<Arc<Library>>) -> Result<Redirect, Failure> {
    blocking(library, Library::rescan).await?;
    Ok(Redirect::to("/"))
}

async fn asset(Path(name): Path<String>) -> Result<Response, Failure> {
    let (_, mime, body) = ASSETS
        .into_iter()
        .find(|(asset, _, _)| *asset == name)
        .ok_or(NOT_FOUND)?;
    Ok(([(header::CONTENT_TYPE, mime)], body).into_response())
}
