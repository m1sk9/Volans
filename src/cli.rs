use std::ffi::OsString;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Component, Path, PathBuf};

pub const USAGE: &str =
    "使い方: volans --library <フォルダ> --data <フォルダ> --no-auth [--listen 127.0.0.1:4870]";

const DEFAULT_LISTEN: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4870);

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub library: PathBuf,
    pub data: PathBuf,
    pub listen: SocketAddr,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    UnknownArgument,
    MissingValue(&'static str),
    MissingOption(&'static str),
    InvalidListen,
    AuthNotImplemented,
    NotLoopback,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownArgument => f.write_str("知らない引数があります．"),
            Self::MissingValue(name) => write!(f, "{name} に値がありません．"),
            Self::MissingOption(name) => write!(f, "{name} を指定してください．"),
            Self::InvalidListen => {
                f.write_str("--listen は 127.0.0.1:4870 の形で指定してください．")
            }
            Self::AuthNotImplemented => f.write_str(
                "認証はまだ実装されていません．この Mac の中だけで使う場合は --no-auth を付けてください．",
            ),
            Self::NotLoopback => {
                f.write_str("--no-auth では 127.0.0.1 以外で待ち受けできません．")
            }
        }
    }
}

impl std::error::Error for Error {}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Options, Error> {
    let mut library = None;
    let mut data = None;
    let mut listen = DEFAULT_LISTEN;
    let mut no_auth = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name| args.next().ok_or(Error::MissingValue(name));
        match arg.to_str() {
            Some("--library") => library = Some(PathBuf::from(value("--library")?)),
            Some("--data") => data = Some(PathBuf::from(value("--data")?)),
            Some("--listen") => {
                listen = value("--listen")?
                    .to_str()
                    .and_then(|value| value.parse().ok())
                    .ok_or(Error::InvalidListen)?;
            }
            Some("--no-auth") => no_auth = true,
            _ => return Err(Error::UnknownArgument),
        }
    }
    if !no_auth {
        return Err(Error::AuthNotImplemented);
    }
    if listen.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) {
        return Err(Error::NotLoopback);
    }
    Ok(Options {
        library: library.ok_or(Error::MissingOption("--library"))?,
        data: data.ok_or(Error::MissingOption("--data"))?,
        listen,
    })
}

/// Whether creating `data` would write inside `library`. `data` need not exist.
pub fn is_inside(data: &Path, library: &Path) -> io::Result<bool> {
    let library = fs::canonicalize(library)?;
    let data = std::path::absolute(data)?;
    // `absolute` keeps `..`, whose meaning depends on symlinks that a folder
    // yet to be created cannot answer for.
    if data.components().any(|part| part == Component::ParentDir) && !data.exists() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    for ancestor in data.ancestors() {
        match fs::canonicalize(ancestor) {
            Ok(ancestor) => return Ok(ancestor.starts_with(&library)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn parse_words(words: &[&str]) -> Result<Options, Error> {
        parse(words.iter().map(OsString::from))
    }

    #[test]
    fn listens_on_loopback_by_default() {
        let options = parse_words(&["--library", "a", "--data", "b", "--no-auth"]).unwrap();
        assert_eq!(options.listen.to_string(), "127.0.0.1:4870");
    }

    #[test]
    fn refuses_to_start_without_no_auth() {
        assert_eq!(
            parse_words(&["--library", "a", "--data", "b"]),
            Err(Error::AuthNotImplemented)
        );
    }

    #[test]
    fn refuses_any_address_other_than_127_0_0_1() {
        for listen in [
            "0.0.0.0:80",
            "192.0.2.1:80",
            "127.0.0.2:80",
            "[::]:80",
            "[::1]:80",
        ] {
            assert_eq!(
                parse_words(&[
                    "--library",
                    "a",
                    "--data",
                    "b",
                    "--no-auth",
                    "--listen",
                    listen
                ]),
                Err(Error::NotLoopback)
            );
        }
    }

    #[test]
    fn reports_missing_and_unknown_arguments() {
        assert_eq!(
            parse_words(&["--no-auth", "--data", "b"]),
            Err(Error::MissingOption("--library"))
        );
        assert_eq!(
            parse_words(&["--library"]),
            Err(Error::MissingValue("--library"))
        );
        assert_eq!(parse_words(&["--port"]), Err(Error::UnknownArgument));
        assert_eq!(
            parse_words(&["--no-auth", "--listen", "localhost"]),
            Err(Error::InvalidListen)
        );
    }

    #[test]
    fn a_data_folder_inside_the_library_is_detected() {
        let root = TempDir::new().unwrap();
        let library = root.path().join("library");
        fs::create_dir(&library).unwrap();
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&library, &link).unwrap();

        for inside in [
            library.clone(),
            library.join("new/data"),
            link.join("data"),
            library.join("../library"),
        ] {
            assert!(is_inside(&inside, &library).unwrap());
        }
        for outside in [root.path().join("data"), root.path().join("library-data")] {
            assert!(!is_inside(&outside, &library).unwrap());
        }
        assert!(is_inside(&root.path().join("x/../library/data"), &library).is_err());
    }
}
