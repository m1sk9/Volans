use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::jwk::{AlgorithmParameters, Jwk, KeyAlgorithm, PublicKeyUse};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;
use serde::de::IgnoredAny;
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub const HEADER: &str = "cf-access-jwt-assertion";
pub const REFRESH_INTERVAL: Duration = Duration::from_secs(3600);

/// How far the clock here may be off from the one of Cloudflare.
const CLOCK_SKEW: Duration = Duration::from_secs(30);
const TEAM_SUFFIX: &str = ".cloudflareaccess.com";
const MAX_RESPONSE: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    team_domain: String,
    audience: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidSettings {
    TeamDomain,
    Audience,
}

impl Settings {
    pub fn new(team_domain: &str, audience: &str) -> Result<Self, InvalidSettings> {
        let team = team_domain
            .strip_suffix(TEAM_SUFFIX)
            .ok_or(InvalidSettings::TeamDomain)?;
        let is_label = (1..=63).contains(&team.len())
            && !team.starts_with('-')
            && !team.ends_with('-')
            && team
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'));
        if !is_label {
            return Err(InvalidSettings::TeamDomain);
        }
        let is_tag = audience.len() == 64
            && audience
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'f' | b'0'..=b'9'));
        if !is_tag {
            return Err(InvalidSettings::Audience);
        }
        Ok(Self {
            team_domain: team_domain.to_owned(),
            audience: audience.to_owned(),
        })
    }

    fn issuer(&self) -> String {
        format!("https://{}", self.team_domain)
    }
}

/// Where the public keys come from.
#[derive(Debug, Clone)]
pub struct Source {
    pub url: String,
    pub timeout: Duration,
    /// The least time between two downloads, whatever asks for them.
    pub min_interval: Duration,
    /// The same after a failure. Not as long, because without the right key
    /// even the owner is locked out until the next download.
    pub retry_interval: Duration,
}

impl Source {
    pub fn of(settings: &Settings) -> Self {
        Self {
            url: format!("{}/cdn-cgi/access/certs", settings.issuer()),
            timeout: Duration::from_secs(5),
            min_interval: Duration::from_secs(60),
            retry_interval: Duration::from_secs(5),
        }
    }

    fn download(&self) -> Result<HashMap<String, DecodingKey>, DownloadError> {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(self.timeout))
            .max_redirects(0)
            .build()
            .new_agent();
        let mut response = agent.get(&self.url).call()?;
        if response.status() != 200 {
            return Err(DownloadError::Status(response.status().as_u16()));
        }
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE)
            .read_to_vec()?;
        let keys = parse_keys(&body);
        if keys.is_empty() {
            return Err(DownloadError::NoKeys);
        }
        Ok(keys)
    }
}

#[derive(Debug)]
enum DownloadError {
    // Boxed because it is far larger than the rest.
    Http(Box<ureq::Error>),
    Status(u16),
    NoKeys,
}

impl From<ureq::Error> for DownloadError {
    fn from(error: ureq::Error) -> Self {
        Self::Http(Box::new(error))
    }
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http(error) => error.fmt(f),
            Self::Status(status) => write!(f, "unexpected status {status}"),
            Self::NoKeys => f.write_str("no usable key in the response"),
        }
    }
}

fn parse_keys(body: &[u8]) -> HashMap<String, DecodingKey> {
    #[derive(Deserialize)]
    struct Body {
        // Not `JwkSet`: one key of an unknown shape would make all the others
        // unreadable.
        keys: Vec<serde_json::Value>,
    }
    let Ok(Body { keys }) = serde_json::from_slice(body) else {
        return HashMap::new();
    };
    keys.into_iter()
        .filter_map(|key| {
            let key: Jwk = serde_json::from_value(key).ok()?;
            let usable = matches!(key.algorithm, AlgorithmParameters::RSA(_))
                && matches!(key.common.key_algorithm, None | Some(KeyAlgorithm::RS256))
                && matches!(
                    key.common.public_key_use,
                    None | Some(PublicKeyUse::Signature)
                );
            let decoding = DecodingKey::from_jwk(&key).ok()?;
            Some((key.common.key_id.filter(|_| usable)?, decoding))
        })
        .collect()
}

/// Checks the tokens that Cloudflare Access adds to the requests it lets pass.
pub struct Access {
    source: Source,
    validation: Validation,
    keys: RwLock<HashMap<String, DecodingKey>>,
    next_download: Arc<Mutex<Option<Instant>>>,
}

impl Access {
    pub fn new(settings: &Settings, source: Source) -> Self {
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_issuer(&[settings.issuer()]);
        validation.set_audience(&[&settings.audience]);
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);
        validation.validate_nbf = true;
        validation.leeway = CLOCK_SKEW.as_secs();
        Self {
            source,
            validation,
            keys: RwLock::default(),
            next_download: Arc::default(),
        }
    }

    /// The reason for a refusal never holds any part of the token, so it can be
    /// logged.
    pub async fn check(self: &Arc<Self>, token: &[u8]) -> Result<(), &'static str> {
        let header = decode_header(token).map_err(|_| "malformed token")?;
        // `decode` checks this too, but only after an unknown key has already
        // caused a download.
        if header.alg != Algorithm::RS256 {
            return Err("algorithm not allowed");
        }
        let kid = header.kid.ok_or("no key id")?;
        let key = match self.key(&kid) {
            Some(key) => key,
            None => {
                self.refresh(Some(&kid)).await;
                self.key(&kid).ok_or("unknown key")?
            }
        };
        decode::<IgnoredAny>(token, &key, &self.validation)
            .map(|_| ())
            .map_err(|error| match error.kind() {
                ErrorKind::InvalidSignature => "wrong signature",
                ErrorKind::ExpiredSignature => "expired",
                ErrorKind::ImmatureSignature => "not valid yet",
                ErrorKind::InvalidIssuer => "wrong issuer",
                ErrorKind::InvalidAudience => "wrong audience",
                ErrorKind::MissingRequiredClaim(_) => "missing claim",
                _ => "invalid token",
            })
    }

    pub async fn refresh_every(self: Arc<Self>, period: Duration) {
        loop {
            // Not always the whole period: a withdrawn key would stay in use for
            // as long again.
            let wait = if self.refresh(None).await {
                period
            } else {
                period.min(self.source.min_interval)
            };
            tokio::time::sleep(wait).await;
        }
    }

    fn key(&self, kid: &str) -> Option<DecodingKey> {
        let keys = self.keys.read().unwrap_or_else(PoisonError::into_inner);
        keys.get(kid).cloned()
    }

    /// Downloads the keys, unless that happened a moment ago or, while waiting
    /// for another download, `wanted` has arrived. Returns whether it got them.
    async fn refresh(self: &Arc<Self>, wanted: Option<&str>) -> bool {
        let mut next = self.next_download.clone().lock_owned().await;
        let arrived = wanted.is_some_and(|kid| self.key(kid).is_some());
        if arrived || next.is_some_and(|at| Instant::now() < at) {
            return false;
        }
        let access = self.clone();
        // The lock moves into the work itself: when the browser gives up, the
        // request is dropped but the download goes on, and others wait for it.
        let work = tokio::task::spawn_blocking(move || {
            let source = &access.source;
            *next = Some(Instant::now() + source.min_interval);
            match source.download() {
                Ok(keys) => {
                    *access.keys.write().unwrap_or_else(PoisonError::into_inner) = keys;
                    true
                }
                Err(error) => {
                    // Not counted from the start: a download that ran into the
                    // time limit would be followed by the next one at once.
                    *next = Some(Instant::now() + source.retry_interval);
                    tracing::warn!(%error, "could not get the Access keys");
                    false
                }
            }
        });
        work.await.unwrap_or_else(|_| {
            tracing::error!("getting the Access keys panicked");
            false
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAG: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn the_keys_come_from_the_team_domain() {
        let settings = Settings::new("team-1.cloudflareaccess.com", TAG).unwrap();
        assert_eq!(
            Source::of(&settings).url,
            "https://team-1.cloudflareaccess.com/cdn-cgi/access/certs"
        );
    }

    #[test]
    fn the_keys_are_downloaded_hourly_and_at_most_once_a_minute() {
        let source = Source::of(&Settings::new("team.cloudflareaccess.com", TAG).unwrap());
        assert_eq!(REFRESH_INTERVAL, Duration::from_secs(60 * 60));
        assert_eq!(source.min_interval, Duration::from_secs(60));
        assert_eq!(source.retry_interval, Duration::from_secs(5));
        assert_eq!(source.timeout, Duration::from_secs(5));
    }

    #[test]
    fn malformed_settings_are_refused() {
        for domain in [
            "",
            "team",
            ".cloudflareaccess.com",
            "https://team.cloudflareaccess.com",
            "team.cloudflareaccess.com/",
            "team.cloudflareaccess.com\n",
            "a.b.cloudflareaccess.com",
            "evil.example/.cloudflareaccess.com",
            "user@team.cloudflareaccess.com",
            "-team.cloudflareaccess.com",
            "Team.cloudflareaccess.com",
            "team.cloudflareaccess.com.evil.example",
        ] {
            let result = Settings::new(domain, TAG);
            assert_eq!(result, Err(InvalidSettings::TeamDomain), "{domain:?}");
        }
        for tag in ["", " ", &TAG[1..], &format!("{TAG}\n"), &"g".repeat(64)] {
            let result = Settings::new("team.cloudflareaccess.com", tag);
            assert_eq!(result, Err(InvalidSettings::Audience), "{tag:?}");
        }
    }

    #[test]
    fn only_rsa_signing_keys_with_an_id_are_kept() {
        let body = serde_json::json!({ "keys": [
            { "kid": "good", "kty": "RSA", "alg": "RS256", "use": "sig", "n": "AQAB", "e": "AQAB" },
            { "kid": "encryption", "kty": "RSA", "use": "enc", "n": "AQAB", "e": "AQAB" },
            { "kid": "other-algorithm", "kty": "RSA", "alg": "RS512", "n": "AQAB", "e": "AQAB" },
            { "kid": "secret", "kty": "oct", "k": "AQAB" },
            { "kty": "RSA", "n": "AQAB", "e": "AQAB" },
            { "kid": "broken", "kty": "RSA" },
            7,
        ] });
        let keys = parse_keys(body.to_string().as_bytes());
        assert_eq!(keys.keys().collect::<Vec<_>>(), ["good"]);
    }
}
