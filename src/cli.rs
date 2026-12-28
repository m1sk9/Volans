use crate::access::{InvalidSettings, Settings};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Component, Path, PathBuf};

pub const USAGE: &str =
    "usage: volans --library <folder> --data <folder> [--no-auth] [--listen 127.0.0.1:4870]";

pub const TEAM_DOMAIN: &str = "VOLANS_ACCESS_TEAM_DOMAIN";
pub const AUDIENCE: &str = "VOLANS_ACCESS_AUD";

const DEFAULT_LISTEN: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4870);

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub library: PathBuf,
    pub data: PathBuf,
    pub listen: SocketAddr,
    /// `None` only with `--no-auth`.
    pub access: Option<Settings>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    UnknownArgument,
    MissingValue(&'static str),
    MissingOption(&'static str),
    InvalidListen,
    MissingVariable(&'static str),
    InvalidVariable(&'static str),
    NoAuthentication,
    TwoAuthentications,
    NotLoopback,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownArgument => f.write_str("Unknown argument."),
            Self::MissingValue(name) => write!(f, "{name} needs a value."),
            Self::MissingOption(name) => write!(f, "{name} is required."),
            Self::InvalidListen => {
                f.write_str("--listen must be an address such as 127.0.0.1:4870.")
            }
            Self::MissingVariable(name) => {
                write!(f, "Environment variable {name} must also be set.")
            }
            Self::InvalidVariable(name) => write!(f, "Environment variable {name} is malformed."),
            Self::NoAuthentication => write!(
                f,
                "Set environment variables {TEAM_DOMAIN} and {AUDIENCE}, or pass --no-auth to use Volans only on this machine.",
            ),
            Self::TwoAuthentications => write!(
                f,
                "--no-auth cannot be combined with environment variables {TEAM_DOMAIN} and {AUDIENCE}.",
            ),
            Self::NotLoopback => f.write_str("--no-auth can listen only on 127.0.0.1."),
        }
    }
}

impl std::error::Error for Error {}

pub fn parse(
    args: impl IntoIterator<Item = OsString>,
    variable: impl Fn(&'static str) -> Option<OsString>,
) -> Result<Options, Error> {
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
    let access = access_settings(variable(TEAM_DOMAIN), variable(AUDIENCE))?;
    match (no_auth, &access) {
        (false, None) => return Err(Error::NoAuthentication),
        (true, Some(_)) => return Err(Error::TwoAuthentications),
        _ => {}
    }
    if no_auth && listen.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) {
        return Err(Error::NotLoopback);
    }
    Ok(Options {
        library: library.ok_or(Error::MissingOption("--library"))?,
        data: data.ok_or(Error::MissingOption("--data"))?,
        listen,
        access,
    })
}

fn access_settings(
    team_domain: Option<OsString>,
    audience: Option<OsString>,
) -> Result<Option<Settings>, Error> {
    let (team_domain, audience) = match (team_domain, audience) {
        (None, None) => return Ok(None),
        (None, Some(_)) => return Err(Error::MissingVariable(TEAM_DOMAIN)),
        (Some(_), None) => return Err(Error::MissingVariable(AUDIENCE)),
        (Some(team_domain), Some(audience)) => (team_domain, audience),
    };
    let team_domain = team_domain
        .to_str()
        .ok_or(Error::InvalidVariable(TEAM_DOMAIN))?;
    let audience = audience.to_str().ok_or(Error::InvalidVariable(AUDIENCE))?;
    Settings::new(team_domain, audience)
        .map(Some)
        .map_err(|error| match error {
            InvalidSettings::TeamDomain => Error::InvalidVariable(TEAM_DOMAIN),
            InvalidSettings::Audience => Error::InvalidVariable(AUDIENCE),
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
        parse_with(words, None, None)
    }

    fn parse_with(
        words: &[&str],
        team_domain: Option<&str>,
        audience: Option<&str>,
    ) -> Result<Options, Error> {
        parse(words.iter().map(OsString::from), |name| {
            let value = match name {
                TEAM_DOMAIN => team_domain,
                AUDIENCE => audience,
                _ => None,
            };
            value.map(OsString::from)
        })
    }

    const FOLDERS: [&str; 4] = ["--library", "a", "--data", "b"];
    const TEAM: Option<&str> = Some("team.cloudflareaccess.com");
    const TAG: Option<&str> =
        Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");

    #[test]
    fn listens_on_loopback_by_default() {
        let options = parse_words(&["--library", "a", "--data", "b", "--no-auth"]).unwrap();
        assert_eq!(options.listen.to_string(), "127.0.0.1:4870");
    }

    #[test]
    fn refuses_to_start_without_any_choice_of_authentication() {
        assert_eq!(parse_words(&FOLDERS), Err(Error::NoAuthentication));
    }

    #[test]
    fn listens_anywhere_only_with_access() {
        let options = parse_with(&FOLDERS, TEAM, TAG).unwrap();
        assert_eq!(options.listen, DEFAULT_LISTEN);
        assert!(options.access.is_some());

        for listen in ["0.0.0.0:80", "[::]:80", "192.0.2.1:80"] {
            let words = [&FOLDERS[..], &["--listen", listen]].concat();
            let options = parse_with(&words, TEAM, TAG).unwrap();
            assert_eq!(options.listen.to_string(), listen);
            assert_eq!(parse_words(&words), Err(Error::NoAuthentication));
        }
    }

    #[test]
    fn refuses_access_together_with_no_auth() {
        let words = [&FOLDERS[..], &["--no-auth"]].concat();
        assert_eq!(
            parse_with(&words, TEAM, TAG),
            Err(Error::TwoAuthentications)
        );
        assert_eq!(
            parse_with(&words, TEAM, None),
            Err(Error::MissingVariable(AUDIENCE))
        );
    }

    #[test]
    fn refuses_incomplete_and_malformed_access_settings() {
        for (team_domain, audience, error) in [
            (TEAM, None, Error::MissingVariable(AUDIENCE)),
            (None, TAG, Error::MissingVariable(TEAM_DOMAIN)),
            (Some(""), TAG, Error::InvalidVariable(TEAM_DOMAIN)),
            (TEAM, Some(""), Error::InvalidVariable(AUDIENCE)),
            (Some("team"), TAG, Error::InvalidVariable(TEAM_DOMAIN)),
            (TEAM, Some("tag"), Error::InvalidVariable(AUDIENCE)),
        ] {
            assert_eq!(parse_with(&FOLDERS, team_domain, audience), Err(error));
        }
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
