//! Runs the real program, because it sets up the allocator before anything else.
#![cfg(all(target_os = "linux", target_env = "gnu"))]

use image::codecs::jpeg::JpegEncoder;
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
/// Two at a time need about 26, and all the bodies at once would need over 150.
const SENT_PEAK_LIMIT_MIB: u64 = 60;
const SENT: usize = 200;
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
        self.ask(&format!("GET {path}"), "200 OK", "", &[])
    }

    fn send_cover(&self, drawing: &str, body: &[u8]) {
        let (id, version) = drawing.split_once('/').unwrap();
        let request = format!("POST /api/works/{id}/thumb?version={version}");
        let length = format!(
            "Content-Type: image/jpeg\r\nContent-Length: {}\r\n",
            body.len()
        );
        self.ask(&request, "204 No Content", &length, body);
    }

    fn ask(&self, request: &str, expected: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(ANSWER_PATIENCE)).unwrap();
        write!(
            stream,
            "{request} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n{headers}\r\n",
            self.port
        )
        .unwrap();
        stream.write_all(body).unwrap();
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .unwrap_or_else(|error| panic!("no whole answer from {request}: {error}"));
        let status = response.split(|&byte| byte == b'\r').next().unwrap();
        assert_eq!(
            status,
            format!("HTTP/1.1 {expected}").as_bytes(),
            "{request}"
        );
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

/// Of noise, so that it takes about as many bytes as the server accepts.
fn large_cover() -> Vec<u8> {
    let mut state = 1_u32;
    let picture = RgbImage::from_fn(800, 800, |_, _| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [red, green, blue, _] = state.to_be_bytes();
        Rgb([red, green, blue])
    });
    let mut body = Vec::new();
    JpegEncoder::new_with_quality(&mut body, 80)
        .encode_image(&picture)
        .unwrap();
    assert!((700_000..1_048_576).contains(&body.len()), "{}", body.len());
    body
}

#[test]
fn memory_stays_bounded_when_browsers_send_many_covers_at_once() {
    let (library, data) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let settled = SystemTime::now() - Duration::from_secs(600);
    for work in 0..SENT {
        let path = library.path().join(format!("{work}.pdf"));
        fs::write(&path, format!("%PDF-1.7 {work}")).unwrap();
        File::open(&path).unwrap().set_modified(settled).unwrap();
    }
    File::open(library.path())
        .unwrap()
        .set_modified(settled)
        .unwrap();
    let server = Server::start(library.path(), data.path());
    let list = String::from_utf8(server.get("/")).unwrap();
    let drawings: Vec<_> = list
        .split("data-draw=\"")
        .skip(1)
        .map(|rest| rest.split_once('"').unwrap().0)
        .collect();
    assert_eq!(drawings.len(), SENT);
    let body = large_cover();

    thread::scope(|scope| {
        for drawing in drawings {
            let (server, body) = (&server, &body);
            scope.spawn(move || server.send_cover(drawing, body));
        }
    });

    let peak = server.memory_mib("VmHWM:");
    println!("{peak} MiB at the peak");
    assert!(peak < SENT_PEAK_LIMIT_MIB, "{peak} MiB at the peak");
}
