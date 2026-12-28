use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use volans::access::REFRESH_INTERVAL;
use volans::cli::{self, Options};
use volans::library::{Library, Summary};
use volans::memory;
use volans::web::{self, Guard};

const CHECK_INTERVAL: Duration = Duration::from_secs(30);
const SCAN_INTERVAL: Duration = Duration::from_secs(600);

// Not `#[tokio::main]` here: it would start threads before the first line.
fn main() -> ExitCode {
    tracing_subscriber::fmt().with_target(false).init();
    if !memory::return_freed_blocks() {
        tracing::warn!("the allocator may keep freed memory");
    }
    start()
}

#[tokio::main]
async fn start() -> ExitCode {
    let options = match cli::parse(std::env::args_os().skip(1), std::env::var_os) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("{error}\n{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };
    match run(options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

async fn run(options: Options) -> Result<(), String> {
    let library = open_library(&options)?;
    let summary = library
        .rescan()
        .map_err(|error| format!("Failed to scan the library: {error}"))?;
    log_scan(&summary);
    let listener = TcpListener::bind(options.listen)
        .await
        .map_err(|error| format!("Failed to listen on {}: {error}", options.listen))?;
    tokio::spawn(rescan_periodically(library.clone()));
    let guard = Guard::new(&options);
    match &guard {
        Guard::Access(access) => {
            tokio::spawn(access.clone().refresh_every(REFRESH_INTERVAL));
            println!(
                "Listening on {}. Open Volans through Cloudflare Access. Press Ctrl+C to stop.",
                options.listen
            );
        }
        Guard::ThisMachine { .. } => {
            println!(
                "Open http://{} in your browser. Press Ctrl+C to stop.",
                options.listen
            );
        }
    }
    axum::serve(listener, web::router(library, guard))
        .await
        .map_err(|error| error.to_string())
}

fn open_library(options: &Options) -> Result<Arc<Library>, String> {
    let root = fs::canonicalize(&options.library)
        .map_err(|error| format!("Failed to open the --library folder: {error}"))?;
    if cli::is_inside(&options.data, &root)
        .map_err(|error| format!("Failed to check the --data folder: {error}"))?
    {
        return Err("--data must be a folder outside the library.".into());
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&options.data)
        .map_err(|error| format!("Failed to create the --data folder: {error}"))?;
    let library = Library::open(root, &options.data)
        .map_err(|error| format!("Failed to open the contents of the --data folder: {error}"))?;
    Ok(Arc::new(library))
}

async fn rescan_periodically(library: Arc<Library>) {
    let mut last = Instant::now();
    loop {
        // Not one sleep until the next scan: a rescan from the page may defer a
        // folder in the meantime.
        tokio::time::sleep(CHECK_INTERVAL).await;
        if library.summary().deferred == 0 && last.elapsed() < SCAN_INTERVAL {
            continue;
        }
        last = Instant::now();
        let library = library.clone();
        match tokio::task::spawn_blocking(move || library.rescan()).await {
            Ok(Ok(summary)) if summary.changed => log_scan(&summary),
            Ok(Ok(_)) => {}
            Ok(Err(error)) => tracing::error!(%error, "scan failed"),
            Err(_) => tracing::error!("scan panicked"),
        }
    }
}

fn log_scan(summary: &Summary) {
    tracing::info!(
        works = summary.works,
        issues = summary.issues,
        deferred = summary.deferred,
        "scanned"
    );
}
