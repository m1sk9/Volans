use crate::access::{self, Access, Source};
use crate::assets::{self, Asset};
use crate::cli::Options;
use crate::library::{self, Library, THUMBNAIL_SHARES, Thumbnail, unix_seconds};
use crate::natural::{NaturalKey, display_name};
use crate::scan::IssueReason;
use crate::search;
use crate::store::{Change, Entry, Update};
use crate::thumb::Size;
use askama::Template;
use axum::extract::{MatchedPath, Path, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::Semaphore;
use tower_http::services::ServeFile;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
    img-src 'self' blob:; connect-src 'self'; worker-src 'self'; font-src 'self'; \
    frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

/// Only for the script of the pdf.js worker, which decodes JPEG 2000 and JBIG2
/// with WebAssembly. A worker follows the policy of its own script, so the pages
/// themselves stay without it. This does not allow `eval`.
const WORKER_CSP: &str =
    "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'";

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

const HEALTH: &str = "/healthz";

/// Who may use the app.
#[derive(Clone)]
pub enum Guard {
    ThisMachine { port: u16 },
    Access(Arc<Access>),
}

impl Guard {
    pub fn new(options: &Options) -> Self {
        match &options.access {
            Some(settings) => Self::Access(Arc::new(Access::new(settings, Source::of(settings)))),
            None => Self::ThisMachine {
                port: options.listen.port(),
            },
        }
    }
}

/// The guard wraps the finished routes, including the answer for unknown paths,
/// so a route added to `routes` cannot be left open.
pub fn router(library: Arc<Library>, guard: Guard) -> Router {
    routes(library)
        .layer(middleware::from_fn_with_state(guard, only_the_allowed))
        .layer(middleware::from_fn(log_and_harden))
}

fn routes(library: Arc<Library>) -> Router {
    let shares = Arc::new(Semaphore::new(THUMBNAIL_SHARES as usize));
    Router::new()
        .route("/", get(index))
        .route("/issues", get(issues))
        .route("/search", post(search))
        .route("/works/{id}", get(reader))
        .route("/api/works/{id}", get(work))
        .route("/api/works/{id}/pages/{number}", get(page))
        .route("/api/works/{id}/file", get(pdf))
        .route(
            "/api/works/{id}/thumb",
            get(move |library, id| thumb(library, id, shares)),
        )
        .route("/api/works/{id}/progress", post(save))
        .route("/api/rescan", post(rescan))
        .route("/static/{name}", get(own_asset))
        .route("/static/pdfjs/{*name}", get(pdfjs_asset))
        .route("/favicon.ico", get(StatusCode::NO_CONTENT))
        .route(HEALTH, get(StatusCode::OK))
        .with_state(library)
}

async fn log_and_harden(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    // The raw path is not logged: whatever a client sends would end up there.
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| "(none)".to_owned(), |path| path.as_str().to_owned());
    let mut response = next.run(request).await;
    let worker_csp = response.extensions_mut().remove::<PdfWorker>().is_some();
    response.headers_mut().extend(SECURITY_HEADERS);
    if worker_csp {
        response.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(WORKER_CSP),
        );
    }
    tracing::info!(%method, route, status = response.status().as_u16(), "request");
    response
}

async fn only_the_allowed(State(guard): State<Guard>, request: Request, next: Next) -> Response {
    let allowed = match &guard {
        Guard::ThisMachine { port } => {
            is_known_host(request.headers(), *port) && !came_through_cloudflare(request.headers())
        }
        // Not checking the host here: a page that points its own name at this
        // server gets no token, and a health check comes with a bare address.
        Guard::Access(access) => {
            is_health_check(&request) || has_token(access, request.headers()).await
        }
    };
    if !allowed || is_cross_site_post(&request) {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

/// Without authentication, a web page elsewhere could read the library by
/// pointing its own host name at 127.0.0.1.
fn is_known_host(headers: &HeaderMap, port: u16) -> bool {
    let host = text(headers, &header::HOST);
    ["127.0.0.1", "localhost"]
        .iter()
        .any(|name| host == Some(&format!("{name}:{port}")))
}

/// A tunnel on this machine can rewrite the host to the one expected here, so
/// the host alone does not show that the request started on this machine.
fn came_through_cloudflare(headers: &HeaderMap) -> bool {
    ["cf-ray", "cf-connecting-ip", access::HEADER]
        .iter()
        .any(|name| headers.contains_key(*name))
}

fn is_health_check(request: &Request) -> bool {
    let route = request.extensions().get::<MatchedPath>();
    route.is_some_and(|path| path.as_str() == HEALTH)
}

async fn has_token(access: &Arc<Access>, headers: &HeaderMap) -> bool {
    let checked = match headers.get(access::HEADER) {
        Some(token) => access.check(token.as_bytes()).await,
        None => Err("no token"),
    };
    if let Err(reason) = checked {
        tracing::warn!(reason, "refused by the Access check");
    }
    checked.is_ok()
}

/// A page elsewhere could post with the cookies of the browser. Access does not
/// prevent this: it turns its own cookie into a token.
fn is_cross_site_post(request: &Request) -> bool {
    // Not `Origin`: `no-referrer` turns it into `null` for our own forms.
    let site = HeaderName::from_static("sec-fetch-site");
    request.method() == Method::POST
        && text(request.headers(), &site)
            .is_some_and(|site| site != "same-origin" && site != "none")
}

fn text<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

struct Failure(StatusCode);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let message = match self.0 {
            StatusCode::NOT_FOUND => "Not found.",
            StatusCode::BAD_REQUEST => "Bad request.",
            _ => "Internal server error.",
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

/// A name in parts, each with whether it matches the search.
type Marked = Vec<(String, bool)>;

struct Card {
    id: String,
    title: String,
    name: Marked,
    folder: Marked,
    is_pdf: bool,
    page_count: Option<u32>,
    page: Option<u32>,
    cover: Option<Size>,
}

impl Card {
    fn new(entry: &Entry, terms: &[String]) -> Self {
        let folder = match entry.path.iter().rposition(|&byte| byte == b'/') {
            Some(end) => display_name(&entry.path[..end]).replace('/', " / "),
            None => String::new(),
        };
        Self {
            id: entry.id.clone(),
            title: entry.title.clone(),
            name: search::mark(&entry.title, terms),
            folder: search::mark(&folder, terms),
            is_pdf: entry.is_pdf,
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
        self.page.is_some() && self.page == self.page_count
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
    let works = entries.iter().map(|entry| Card::new(entry, &[])).collect();
    entries.retain(|entry| {
        entry
            .progress
            .is_some_and(|progress| Some(progress.page) != entry.page_count)
    });
    entries
        .sort_by_key(|entry| std::cmp::Reverse(entry.progress.map(|progress| progress.updated_at)));
    render(&IndexTemplate {
        resume: entries.iter().map(|entry| Card::new(entry, &[])).collect(),
        works,
        summary,
    })
}

#[derive(Deserialize)]
struct SearchBody {
    q: String,
}

struct FileRow {
    work: Card,
    page: usize,
    name: Marked,
}

/// Only the results: the list page puts them in place of its works, because a
/// page of its own would need the query in the URL to survive going back.
#[derive(Template)]
#[template(path = "search.html")]
struct SearchTemplate {
    query: String,
    works: Vec<Card>,
    files: Vec<FileRow>,
    files_left_out: usize,
}

async fn search(
    State(library): State<Arc<Library>>,
    Form(SearchBody { q }): Form<SearchBody>,
) -> Result<Html<String>, Failure> {
    let terms = search::terms(&q);
    let (terms, hits, entries) = blocking(library, |library| {
        let hits = library.search(&terms)?;
        Ok((terms, hits, library.store().entries()?))
    })
    .await?;
    let entries: HashMap<_, _> = entries
        .iter()
        .map(|entry| (entry.id.as_str(), entry))
        .collect();
    let card = |id: &String| Some(Card::new(entries.get(id.as_str())?, &terms));
    render(&SearchTemplate {
        query: q.trim().chars().take(search::MAX_QUERY).collect(),
        works: hits.works.iter().filter_map(card).collect(),
        files: hits
            .files
            .iter()
            .filter_map(|file| {
                Some(FileRow {
                    work: card(&file.id)?,
                    page: file.page,
                    name: search::mark(&file.name, &terms),
                })
            })
            .collect(),
        files_left_out: hits.files_left_out,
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
                IssueReason::Empty => "The file is empty",
                IssueReason::UnsupportedFormat => "The format is not supported",
                IssueReason::TooLarge => "The file is too large (limit: 128 MiB)",
                IssueReason::Unreadable => "Failed to read",
                IssueReason::TooDeep => "The folder is nested too deeply (limit: 8 levels)",
                IssueReason::OutsideFolder => {
                    "The image is directly in the library; put it in a folder for its book"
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
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkBody {
    kind: &'static str,
    page_count: Option<u32>,
    page: u32,
    spread: bool,
    cover_alone: bool,
    /// Pages wider than tall. Empty for a PDF, which only the browser can read.
    wide: Vec<u32>,
}

async fn work(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
) -> Result<Json<WorkBody>, Failure> {
    let (details, wide) = blocking(library, move |library| {
        let store = library.store();
        Ok((store.details(&id)?, store.wide_pages(&id)?))
    })
    .await?;
    let details = details.ok_or(NOT_FOUND)?;
    Ok(Json(WorkBody {
        kind: if details.is_pdf { "pdf" } else { "images" },
        page_count: details.page_count,
        page: details.page,
        spread: details.settings.spread,
        cover_alone: details.settings.cover_alone,
        wide,
    }))
}

async fn pdf(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let path = blocking(library, move |library| library.pdf_path(&id))
        .await?
        .ok_or(NOT_FOUND)?;
    let mut response = ServeFile::new(path)
        .try_call(request)
        .await
        .map_err(|_| INTERNAL)?
        .map(axum::body::Body::new);
    // `ServeFile` goes by the suffix, which says nothing here.
    if response.status().is_success() {
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/pdf"),
        );
    }
    Ok(response)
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
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SaveBody {
    page: Option<u32>,
    page_count: Option<u32>,
    spread: Option<bool>,
    cover_alone: Option<bool>,
}

async fn save(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
    Json(body): Json<SaveBody>,
) -> Result<StatusCode, Failure> {
    let change = Change {
        page: body.page,
        page_count: body.page_count,
        spread: body.spread,
        cover_alone: body.cover_alone,
    };
    if change == Change::default() {
        return Err(Failure(StatusCode::BAD_REQUEST));
    }
    let update = blocking(library, move |library| {
        let now = unix_seconds(SystemTime::now());
        Ok(library.store().update(&id, &change, now)?)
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

async fn own_asset(Path(name): Path<String>) -> Result<Response, Failure> {
    assets::own(&name).map(serve).ok_or(NOT_FOUND)
}

async fn pdfjs_asset(Path(name): Path<String>) -> Result<Response, Failure> {
    assets::pdfjs(&name).map(serve).ok_or(NOT_FOUND)
}

#[derive(Clone)]
struct PdfWorker;

fn serve(asset: Asset) -> Response {
    let mut response = ([(header::CONTENT_TYPE, asset.mime)], asset.body).into_response();
    if asset.is_pdf_worker {
        response.extensions_mut().insert(PdfWorker);
    }
    response
}
