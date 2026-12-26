use shelf::cli::{self, Options};
use shelf::library::{Library, Summary};
use shelf::store::Store;
use shelf::web;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

const CHECK_INTERVAL: Duration = Duration::from_secs(30);
const SCAN_INTERVAL: Duration = Duration::from_secs(600);

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt().with_target(false).init();
    let options = match cli::parse(std::env::args_os().skip(1)) {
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
        .map_err(|error| format!("蔵書を読み取れませんでした（{error}）．"))?;
    log_scan(&summary);
    let listener = TcpListener::bind(options.listen)
        .await
        .map_err(|error| format!("{} で待ち受けできません（{error}）．", options.listen))?;
    tokio::spawn(rescan_periodically(library.clone()));
    println!(
        "http://{} を開いてください．終了は Ctrl+C です．",
        options.listen
    );
    axum::serve(listener, web::router(library, options.listen.port()))
        .await
        .map_err(|error| error.to_string())
}

fn open_library(options: &Options) -> Result<Arc<Library>, String> {
    let root = fs::canonicalize(&options.library)
        .map_err(|error| format!("--library のフォルダを開けません（{error}）．"))?;
    if cli::is_inside(&options.data, &root)
        .map_err(|error| format!("--data のフォルダを確かめられません（{error}）．"))?
    {
        return Err("--data には蔵書の外のフォルダを指定してください．".into());
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&options.data)
        .map_err(|error| format!("--data のフォルダを作れません（{error}）．"))?;
    let store = Store::open(&options.data.join("shelf.db"))
        .map_err(|error| format!("保存用のデータベースを開けません（{error}）．"))?;
    Ok(Arc::new(Library::new(root, store)))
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
