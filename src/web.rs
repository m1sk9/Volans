use crate::access::{self, Access, Source};
use crate::assets::{self, Asset};
use crate::author::{self, Author};
use crate::cli::Options;
use crate::library::{self, Drawn, Library, THUMBNAIL_SHARES, Thumbnail, unix_seconds};
use crate::natural::display_name;
use crate::scan::IssueReason;
use crate::search;
use crate::store::{Before, Change, Entry, Scope, Update};
use crate::thumb::Size;
use askama::Template;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, FromRequest, MatchedPath, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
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

/// A picture as large as a thumbnail takes a few hundred KB.
const MAX_DRAWN_BYTES: usize = 1024 * 1024;
/// How many covers sent by browsers are read and made at once.
const DRAWN_AT_ONCE: usize = 2;
/// For a slow connection, which must not keep the others waiting forever.
const DRAWN_PATIENCE: Duration = Duration::from_secs(30);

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
    // Not the shares: a slow connection would keep the covers of images waiting.
    let places = Arc::new(Semaphore::new(DRAWN_AT_ONCE));
    Router::new()
        .route("/", get(index))
        .route("/authors", get(authors))
        .route("/authors/{id}", get(author))
        .route("/issues", get(issues))
        .route("/search", post(search))
        .route("/hidden", get(hidden_index))
        .route("/hidden/authors", get(hidden_authors))
        .route("/hidden/authors/{id}", get(hidden_author))
        .route("/hidden/issues", get(hidden_issues))
        .route("/hidden/search", post(hidden_search))
        .route("/works/{id}", get(reader))
        .route("/api/works/{id}", get(work))
        .route("/api/works/{id}/pages/{number}", get(page))
        .route("/api/works/{id}/file", get(pdf))
        .route(
            "/api/works/{id}/thumb",
            get(move |library, id| thumb(library, id, shares))
                .post(move |library, id, drawing, request| {
                    save_drawn(library, id, drawing, places, request)
                })
                .layer(DefaultBodyLimit::max(MAX_DRAWN_BYTES)),
        )
        .route("/api/works/{id}/progress", post(save))
        .route("/api/works/{id}/hidden", post(hide_work))
        .route("/api/authors/{id}/hidden", post(hide_author))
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
            status if status.is_client_error() => "The request was refused.",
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

fn shape(cover: Option<Size>) -> &'static str {
    match cover {
        Some(Size { width, height }) if width / 3 >= height => "is-wide is-banner",
        Some(Size { width, height }) if width > height => "is-wide",
        Some(Size { width, height }) if height / 3 >= width => "is-strip",
        _ => "",
    }
}

/// A name in parts, each with whether it matches the search.
type Marked = Vec<(String, bool)>;

/// The PDFs a browser can draw a cover from, the first one first.
struct Undrawn(String);

impl Undrawn {
    fn new<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Self {
        let pdfs: Vec<_> = entries
            .into_iter()
            .filter_map(|entry| Some(format!("{}/{}", entry.id, entry.undrawn.as_ref()?)))
            .collect();
        Self(pdfs.join(" "))
    }
}

/// Which of the two lists a page belongs to. Hidden works are only on the pages
/// below `/hidden`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Shown,
    Hidden,
}

impl Side {
    fn of(hidden: bool) -> Self {
        if hidden { Self::Hidden } else { Self::Shown }
    }

    fn scope(self) -> Scope {
        match self {
            Self::Shown => Scope::Shown,
            Self::Hidden => Scope::Hidden,
        }
    }

    fn is_hidden(self) -> bool {
        self == Self::Hidden
    }

    fn books(self) -> &'static str {
        match self {
            Self::Shown => "/",
            Self::Hidden => "/hidden",
        }
    }

    fn authors(self) -> &'static str {
        match self {
            Self::Shown => "/authors",
            Self::Hidden => "/hidden/authors",
        }
    }

    fn author(self, id: &str) -> String {
        format!("{}/{id}", self.authors())
    }

    fn issues(self) -> &'static str {
        match self {
            Self::Shown => "/issues",
            Self::Hidden => "/hidden/issues",
        }
    }

    fn search(self) -> &'static str {
        match self {
            Self::Shown => "/search",
            Self::Hidden => "/hidden/search",
        }
    }
}

/// The list a card is on, for the way back from the reader.
enum Origin {
    Books,
    Author(String),
}

struct Card {
    id: String,
    title: String,
    name: Marked,
    /// The URL and the name, unless the card is on the page of the author.
    author: Option<(String, Marked)>,
    /// The folders around the work, without the author if it has one here.
    folder: Marked,
    is_pdf: bool,
    page_count: Option<u32>,
    page: Option<u32>,
    cover: Option<Size>,
    undrawn: Undrawn,
    hidden: bool,
    /// Whether hidden and shown works are in one list, and have to be told apart.
    mixed: bool,
    from: Origin,
}

impl Card {
    fn new(library: &Library, entry: &Entry, from: Origin, terms: &[String]) -> Self {
        let mut folder = match entry.path.iter().rposition(|&byte| byte == b'/') {
            Some(end) => &entry.path[..end],
            None => &[],
        };
        let mut author = None;
        if !matches!(from, Origin::Author(_))
            && let Some(name) = author::name(&entry.path, entry.is_pdf)
        {
            let id = library.author_id(&entry.path, entry.is_pdf);
            author = Some((
                Side::of(entry.hidden).author(&id),
                search::mark(&display_name(name), terms),
            ));
            // Empty too when the folder of the author is itself the work.
            folder = folder.get(name.len() + 1..).unwrap_or_default();
        }
        let folder = display_name(folder).replace('/', " / ");
        Self {
            id: entry.id.clone(),
            title: entry.title.clone(),
            name: search::mark(&entry.title, terms),
            author,
            folder: search::mark(&folder, terms),
            is_pdf: entry.is_pdf,
            page_count: entry.page_count,
            page: entry.progress.map(|progress| progress.page),
            cover: entry.cover,
            undrawn: Undrawn::new([entry]),
            hidden: entry.hidden,
            mixed: false,
            from,
        }
    }

    fn shape(&self) -> &'static str {
        shape(self.cover)
    }

    fn from(&self) -> String {
        match &self.from {
            Origin::Books => String::new(),
            Origin::Author(id) => format!("?author={id}"),
        }
    }

    /// Where to hide the book or to show it again.
    fn put(&self) -> String {
        format!("/api/works/{}/hidden", self.id)
    }

    fn finished(&self) -> bool {
        self.page.is_some() && self.page == self.page_count
    }
}

/// What the switch above a list has selected.
#[derive(PartialEq, Eq)]
enum View {
    Books,
    Authors,
    Author(String),
}

struct Tab {
    side: Side,
    view: View,
}

impl Tab {
    fn is_books(&self) -> bool {
        self.view == View::Books
    }

    fn is_authors(&self) -> bool {
        self.view == View::Authors
    }

    /// Rescans and comes back; see `RescanFrom`.
    fn rescan(&self) -> String {
        let author = match &self.view {
            View::Books => None,
            View::Authors => Some("author=".to_owned()),
            View::Author(id) => Some(format!("author={id}")),
        };
        let hidden = self.side.is_hidden().then(|| "hidden".to_owned());
        let query: Vec<_> = hidden.into_iter().chain(author).collect();
        if query.is_empty() {
            return "/api/rescan".to_owned();
        }
        format!("/api/rescan?{}", query.join("&"))
    }
}

#[derive(Template)]
#[template(path = "index.html")]
struct IndexTemplate {
    tab: Tab,
    resume: Vec<Card>,
    works: Vec<Card>,
    deferred: usize,
    issues: usize,
}

async fn index(State(library): State<Arc<Library>>) -> Result<Html<String>, Failure> {
    list_works(library, Side::Shown).await
}

async fn hidden_index(State(library): State<Arc<Library>>) -> Result<Html<String>, Failure> {
    list_works(library, Side::Hidden).await
}

async fn list_works(library: Arc<Library>, side: Side) -> Result<Html<String>, Failure> {
    let (mut entries, issues, deferred) = blocking(library.clone(), move |library| {
        // Not the numbers in the summary, which count those of hidden books.
        let deferred = library.deferred(side.scope())?;
        let issues = library.store().issues(side.scope())?.len();
        Ok((library.works(side.scope())?, issues, deferred))
    })
    .await?;
    let card = |entry: &Entry| Card::new(&library, entry, Origin::Books, &[]);
    let works = entries.iter().map(card).collect();
    entries.retain(|entry| {
        entry
            .progress
            .is_some_and(|progress| Some(progress.page) != entry.page_count)
    });
    entries
        .sort_by_key(|entry| std::cmp::Reverse(entry.progress.map(|progress| progress.updated_at)));
    render(&IndexTemplate {
        tab: Tab {
            side,
            view: View::Books,
        },
        resume: entries.iter().map(card).collect(),
        works,
        deferred,
        issues,
    })
}

struct AuthorCard {
    id: String,
    name: String,
    works: usize,
    put: Option<String>,
    /// The ID of a work, and the size of its cover.
    cover: Option<(String, Size)>,
    undrawn: Undrawn,
}

impl AuthorCard {
    fn new(author: &Author) -> Self {
        Self {
            id: author.id.clone(),
            name: author_name(author),
            works: author.works.len(),
            put: author_put(author),
            cover: author
                .works
                .iter()
                .find_map(|work| Some((work.id.clone(), work.cover?))),
            undrawn: Undrawn::new(&author.works),
        }
    }

    fn shape(&self) -> &'static str {
        shape(self.cover.as_ref().map(|(_, size)| *size))
    }
}

/// Where to hide the author or to show it again. Books in no folder are not an
/// author that could be hidden.
fn author_put(author: &Author) -> Option<String> {
    author.name.as_ref()?;
    Some(format!("/api/authors/{}/hidden", author.id))
}

fn author_name(author: &Author) -> String {
    match &author.name {
        Some(name) => display_name(name),
        None => "No author".to_owned(),
    }
}

#[derive(Template)]
#[template(path = "authors.html")]
struct AuthorsTemplate {
    tab: Tab,
    authors: Vec<AuthorCard>,
}

async fn authors(State(library): State<Arc<Library>>) -> Result<Html<String>, Failure> {
    list_authors(library, Side::Shown).await
}

async fn hidden_authors(State(library): State<Arc<Library>>) -> Result<Html<String>, Failure> {
    list_authors(library, Side::Hidden).await
}

async fn list_authors(library: Arc<Library>, side: Side) -> Result<Html<String>, Failure> {
    let authors = blocking(library, move |library| library.authors(side.scope())).await?;
    render(&AuthorsTemplate {
        tab: Tab {
            side,
            view: View::Authors,
        },
        authors: authors.iter().map(AuthorCard::new).collect(),
    })
}

#[derive(Template)]
#[template(path = "author.html")]
struct AuthorTemplate {
    tab: Tab,
    name: String,
    put: Option<String>,
    works: Vec<Card>,
}

async fn author(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    list_author(library, id, Side::Shown).await
}

async fn hidden_author(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    list_author(library, id, Side::Hidden).await
}

async fn list_author(library: Arc<Library>, id: String, side: Side) -> Result<Response, Failure> {
    let authors = blocking(library.clone(), move |library| {
        library.authors(side.scope())
    })
    .await?;
    let Some(author) = authors.into_iter().find(|author| author.id == id) else {
        // Not "not found": going back to an author whose last book was hidden
        // would end on a page without a way on. And not only for an author that
        // is on the other side, which would tell that there is one.
        return Ok(Redirect::to(side.authors()).into_response());
    };
    let card = |entry| Card::new(&library, entry, Origin::Author(author.id.clone()), &[]);
    let page = render(&AuthorTemplate {
        name: author_name(&author),
        put: author_put(&author),
        works: author.works.iter().map(card).collect(),
        tab: Tab {
            side,
            view: View::Author(author.id.clone()),
        },
    })?;
    Ok(page.into_response())
}

#[derive(Deserialize)]
struct SearchBody {
    q: String,
    hidden: Option<String>,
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
    mixed: bool,
    works: Vec<Card>,
    files: Vec<FileRow>,
    files_left_out: usize,
}

async fn search(
    State(library): State<Arc<Library>>,
    Form(SearchBody { q, hidden }): Form<SearchBody>,
) -> Result<Html<String>, Failure> {
    let scope = match hidden.as_deref() {
        Some("1") => Scope::All,
        _ => Scope::Shown,
    };
    find(library, q, scope).await
}

async fn hidden_search(
    State(library): State<Arc<Library>>,
    Form(SearchBody { q, .. }): Form<SearchBody>,
) -> Result<Html<String>, Failure> {
    find(library, q, Scope::Hidden).await
}

async fn find(library: Arc<Library>, q: String, scope: Scope) -> Result<Html<String>, Failure> {
    let terms = search::terms(&q);
    let (terms, hits, entries) = blocking(library.clone(), move |library| {
        let entries = library.entries(scope)?;
        let hits = library.search(&terms, &entries)?;
        Ok((terms, hits, entries))
    })
    .await?;
    let entries: HashMap<_, _> = entries
        .iter()
        .map(|entry| (entry.id.as_str(), entry))
        .collect();
    let mixed = scope == Scope::All;
    let card = |id: &String| {
        let entry = entries.get(id.as_str())?;
        Some(Card {
            mixed,
            ..Card::new(&library, entry, Origin::Books, &terms)
        })
    };
    render(&SearchTemplate {
        mixed,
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
    side: Side,
    issues: Vec<IssueRow>,
}

async fn issues(State(library): State<Arc<Library>>) -> Result<Html<String>, Failure> {
    list_issues(library, Side::Shown).await
}

async fn hidden_issues(State(library): State<Arc<Library>>) -> Result<Html<String>, Failure> {
    list_issues(library, Side::Hidden).await
}

async fn list_issues(library: Arc<Library>, side: Side) -> Result<Html<String>, Failure> {
    let issues = blocking(library, move |library| {
        Ok(library.store().issues(side.scope())?)
    })
    .await?;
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
    render(&IssuesTemplate { side, issues })
}

#[derive(Template)]
#[template(path = "reader.html")]
struct ReaderTemplate {
    id: String,
    title: String,
    /// Where the reader returns to.
    list: String,
}

#[derive(Deserialize)]
struct ReaderFrom {
    author: Option<String>,
}

async fn reader(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
    Query(from): Query<ReaderFrom>,
) -> Result<Html<String>, Failure> {
    let (id, details, author) = blocking(library, |library| {
        let details = library.store().details(&id)?;
        let author = details
            .as_ref()
            .map(|details| library.author_id(&details.path, details.is_pdf));
        Ok((id, details, author))
    })
    .await?;
    let details = details.ok_or(NOT_FOUND)?;
    // The work may have moved to another author since the link was made.
    let side = Side::of(details.hidden);
    let list = match author {
        Some(author) if from.author.as_ref() == Some(&author) => side.author(&author),
        _ => side.books().to_owned(),
    };
    render(&ReaderTemplate {
        id,
        title: details.title,
        list,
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
    let id: Arc<str> = id.into();
    let asked = id.clone();
    let mut found = blocking(library.clone(), move |library| library.thumbnail(&asked)).await?;
    // More than once only when the cover needs more shares than expected. They are
    // all given back before asking again: adding to those held could wait forever.
    while let Thumbnail::Absent(needed) = found {
        let share = shares
            .clone()
            .acquire_many_owned(needed)
            .await
            .map_err(|_| INTERNAL)?;
        let id = id.clone();
        // The share moves into the work itself: when the browser gives up,
        // this handler is dropped but the decoding goes on.
        found = blocking(library.clone(), move |library| {
            let _share = share;
            library.make_thumbnail(&id, needed)
        })
        .await?;
    }
    match found {
        Thumbnail::Ready(body) => {
            Ok(([(header::CONTENT_TYPE, "image/jpeg")], body).into_response())
        }
        Thumbnail::Absent(_) | Thumbnail::Unavailable => Err(NOT_FOUND),
    }
}

#[derive(Deserialize)]
struct Drawing {
    /// The version of the PDF that was drawn, as the list gave it.
    version: String,
    /// It cannot be drawn, and there is no picture.
    #[serde(default)]
    failed: bool,
}

async fn save_drawn(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
    Query(Drawing { version, failed }): Query<Drawing>,
    places: Arc<Semaphore>,
    request: Request,
) -> Result<StatusCode, Failure> {
    let is_jpeg = text(request.headers(), &header::CONTENT_TYPE) == Some("image/jpeg");
    if !failed && !is_jpeg {
        return Err(Failure(StatusCode::UNSUPPORTED_MEDIA_TYPE));
    }
    // Before the body is read, or any number of them could be in memory.
    let place = places.acquire_owned().await.map_err(|_| INTERNAL)?;
    let body = if failed {
        None
    } else {
        let body = tokio::time::timeout(DRAWN_PATIENCE, Bytes::from_request(request, &()))
            .await
            .map_err(|_| Failure(StatusCode::REQUEST_TIMEOUT))?
            .map_err(|rejection| Failure(rejection.status()))?;
        Some(body)
    };
    let drawn = blocking(library, move |library| {
        let _place = place;
        library.save_drawn(&id, &version, body.as_deref())
    })
    .await?;
    match drawn {
        Drawn::Kept => Ok(StatusCode::NO_CONTENT),
        Drawn::UnknownWork => Err(NOT_FOUND),
        Drawn::Outdated => Err(Failure(StatusCode::CONFLICT)),
        Drawn::Refused => Err(Failure(StatusCode::BAD_REQUEST)),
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HideBody {
    hidden: bool,
    /// From an earlier answer, to return to `hidden` all but what it kept.
    back: Option<BackBody>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BackBody {
    kept: Vec<String>,
    rule: bool,
}

/// How it was before. Only IDs, and `kept` and `rule` take it back.
#[derive(Serialize)]
struct BeforeBody {
    changed: bool,
    kept: Vec<String>,
    rule: bool,
}

/// The answer to hiding or showing, and none to taking that back.
fn hidden_answer(before: Option<Before>, is_back: bool) -> Result<Response, Failure> {
    let Before {
        changed,
        kept,
        rule,
    } = before.ok_or(NOT_FOUND)?;
    Ok(if is_back {
        StatusCode::NO_CONTENT.into_response()
    } else {
        Json(BeforeBody {
            changed,
            kept,
            rule,
        })
        .into_response()
    })
}

async fn hide_work(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
    Json(HideBody { hidden, back }): Json<HideBody>,
) -> Result<Response, Failure> {
    // A book has no rule, and one of an author must not be reached from here.
    if back.as_ref().is_some_and(|back| back.rule) {
        return Err(Failure(StatusCode::BAD_REQUEST));
    }
    let is_back = back.is_some();
    let before = blocking(library, move |library| {
        let mut store = library.store();
        Ok(match back {
            Some(back) => store
                .take_back(&id, hidden, &back.kept)?
                .then(Before::default),
            None => store.set_hidden(&id, hidden)?,
        })
    })
    .await?;
    hidden_answer(before, is_back)
}

async fn hide_author(
    State(library): State<Arc<Library>>,
    Path(id): Path<String>,
    Json(HideBody { hidden, back }): Json<HideBody>,
) -> Result<Response, Failure> {
    if library.is_no_author(&id) {
        return Err(Failure(StatusCode::BAD_REQUEST));
    }
    let is_back = back.is_some();
    let back = back.map(|BackBody { kept, rule }| Before {
        changed: false,
        kept,
        rule,
    });
    let before = blocking(library, move |library| {
        library.set_author_hidden(&id, hidden, back.as_ref())
    })
    .await?;
    hidden_answer(before, is_back)
}

#[derive(Deserialize)]
struct RescanFrom {
    /// There without a value on the pages of hidden works.
    hidden: Option<String>,
    /// Empty on the page of all authors.
    author: Option<String>,
}

async fn rescan(
    State(library): State<Arc<Library>>,
    Query(from): Query<RescanFrom>,
) -> Result<Redirect, Failure> {
    let list = blocking(library, move |library| {
        library.rescan()?;
        let side = Side::of(from.hidden.is_some());
        let Some(id) = from.author else {
            return Ok(side.books().to_owned());
        };
        // Renaming the folder of an author changes the ID.
        let authors = library.authors(side.scope())?;
        let is_there = authors.iter().any(|author| author.id == id);
        Ok(if is_there {
            side.author(&id)
        } else {
            side.authors().to_owned()
        })
    })
    .await?;
    Ok(Redirect::to(&list))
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
