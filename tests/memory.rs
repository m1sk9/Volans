//! Runs the real program, because it sets up the allocator before anything else.
#![cfg(all(target_os = "linux", target_env = "gnu"))]

use image::{Rgb, RgbImage};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use tempfile::TempDir;

const WORKS: usize = 60;
const LIMIT_MIB: u64 = 80;
/// Four covers at a time need about 190, and all of them at once over 1000.
const PEAK_LIMIT_MIB: u64 = 400;
const PATIENCE: Duration = Duration::from_secs(30);
/// Longer, because the last cover waits for all the others.
const ANSWER_PATIENCE: Duration = Duration::from_secs(120);

struct Server {
    process: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Server {
    fn start(library: &Path, data: &Path) -> Self {
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let process = Command::new(env!("CARGO_BIN_EXE_volans"))
            .args(["--no-auth", "--listen", &format!("127.0.0.1:{port}")])
            .arg("--library")
            .arg(library)
            .arg("--data")
            .arg(data)
            .stdout(Stdio::null())
            // Left to show why the start failed.
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut server = Self { process, port };
        let mut exited = None;
        let answers = wait_until(|| {
            exited = server.process.try_wait().unwrap();
            exited.is_some() || TcpStream::connect(("127.0.0.1", port)).is_ok()
        });
        assert_eq!(exited, None, "the server stopped, see its message above");
        assert!(answers, "the server does not listen after {PATIENCE:?}");
        server
    }

    fn get(&self, path: &str) -> Vec<u8> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(ANSWER_PATIENCE)).unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            self.port
        )
        .unwrap();
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .unwrap_or_else(|error| panic!("no whole answer from {path}: {error}"));
        let status = response.split(|&byte| byte == b'\r').next().unwrap();
        assert_eq!(status, b"HTTP/1.1 200 OK", "{path}");
        response
    }

    fn ids(&self) -> Vec<String> {
        let list = String::from_utf8(self.get("/")).unwrap();
        list.split("href=\"/works/")
            .skip(1)
            .map(|rest| rest[..32].to_owned())
            .collect()
    }

    fn memory_mib(&self, field: &str) -> u64 {
        let status = fs::read_to_string(format!("/proc/{}/status", self.process.id())).unwrap();
        let line = status.lines().find(|line| line.starts_with(field));
        let kib = line.unwrap().split_whitespace().nth(1).unwrap();
        kib.parse::<u64>().unwrap() / 1024
    }
}

fn wait_until(mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        if done() {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    false
}

fn make_library(root: &Path) {
    // Not left at the current time: the scanner would defer the folders.
    let settled = SystemTime::now() - Duration::from_secs(600);
    let page = root.join("page.jpg");
    RgbImage::from_pixel(2400, 3400, Rgb([200, 180, 160]))
        .save(&page)
        .unwrap();
    File::open(&page).unwrap().set_modified(settled).unwrap();
    for work in 0..WORKS {
        let folder = root.join(format!("book {work}"));
        fs::create_dir(&folder).unwrap();
        fs::hard_link(&page, folder.join("1.jpg")).unwrap();
        File::open(&folder).unwrap().set_modified(settled).unwrap();
    }
    fs::remove_file(page).unwrap();
}

#[test]
fn memory_stays_bounded_and_is_given_back_when_making_many_covers_at_once() {
    let (library, data) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    make_library(library.path());
    let server = Server::start(library.path(), data.path());
    let ids = server.ids();
    assert_eq!(ids.len(), WORKS);

    thread::scope(|scope| {
        for id in &ids {
            let path = format!("/api/works/{id}/thumb");
            let server = &server;
            scope.spawn(move || server.get(&path));
        }
    });

    let peak = server.memory_mib("VmHWM:");
    assert!(peak < PEAK_LIMIT_MIB, "{peak} MiB at the peak");
    let given_back = wait_until(|| server.memory_mib("RssAnon:") < LIMIT_MIB);
    let left = server.memory_mib("RssAnon:");
    assert!(given_back, "still {left} MiB");
}
