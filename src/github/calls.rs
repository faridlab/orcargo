//! The narrow HTTPS client. Only validated data and fixed advice leave this module.

use std::collections::BTreeSet;
use std::time::Duration;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{printable_token, repository_name, Converted, Error, Key, RepositoryId};
use crate::machine::{Machine, RunError};
use crate::people::Moment;
use crate::secret::Secret;
use crate::telegram::quoted;

const BASE: &str = "https://api.github.com";
const LIMIT: Duration = Duration::from_secs(20);
const PAGE_SIZE: usize = 100;
const PAGES: usize = 10;

/// Requests GitHub for a single operation.
pub(crate) struct Api<'a>(pub(crate) &'a dyn Machine);

#[derive(Deserialize)]
struct Installation {
    id: u64,
    suspended_at: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct Issued {
    token: ZeroizingToken,
    expires_at: String,
    #[serde(default)]
    repositories: Vec<NamedRepository>,
}

struct ZeroizingToken(Zeroizing<String>);

impl<'de> Deserialize<'de> for ZeroizingToken {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = Zeroizing::new(String::deserialize(d)?);
        if !printable_token(&text) {
            return Err(serde::de::Error::custom("invalid installation credential"));
        }
        Ok(Self(text))
    }
}

#[derive(Deserialize)]
struct NamedRepository {
    id: RepositoryId,
    full_name: String,
}

#[derive(Deserialize)]
struct Repository {
    #[serde(flatten)]
    named: NamedRepository,
    private: bool,
    default_branch: String,
    pushed_at: Option<String>,
}

#[derive(Deserialize)]
struct Page {
    total_count: usize,
    repositories: Vec<Repository>,
}

#[derive(Serialize)]
pub(crate) struct ListedRepository {
    id: RepositoryId,
    name: String,
    private: bool,
    branch: String,
    pushed: Option<u64>,
}

impl TryFrom<Repository> for ListedRepository {
    type Error = Error;

    fn try_from(row: Repository) -> Result<Self, Error> {
        if row.named.id.0 == 0 || !repository_name(&row.named.full_name) {
            return Err(Error::Answer);
        }
        let branch = crate::git::Branch::try_from(row.default_branch).map_err(|_| Error::Answer)?;
        let pushed = row.pushed_at.as_deref().map(date).transpose()?;
        Ok(Self {
            id: row.named.id,
            name: row.named.full_name,
            private: row.private,
            branch: String::from(branch),
            pushed,
        })
    }
}

#[derive(Serialize)]
pub(crate) struct Readable {
    installed: bool,
    repositories: Vec<ListedRepository>,
    more: bool,
}

/// A repository and its short-lived credential from a scoped response.
pub(crate) struct Grant {
    pub(crate) address: crate::git::Address,
    pub(crate) token: Secret,
    pub(crate) expires: Moment,
}

fn date(text: &str) -> Result<u64, Error> {
    crate::time::from_iso_utc(text).ok_or(Error::Answer)
}

impl Api<'_> {
    /// The code is used in the URL, which goes in the input with all credentials.
    pub(crate) fn convert(
        &self,
        code: &str,
        organization: Option<&str>,
    ) -> Result<Converted, Error> {
        if !(1..=2000).contains(&code.len())
            || !code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(Error::Conversion);
        }
        let converted: Converted = self
            .ask(
                &format!("/app-manifests/{code}/conversions"),
                None,
                Some(&json!({})),
            )
            .map_err(|error| match error {
                Error::Key | Error::Repository => Error::Conversion,
                other => other,
            })?;
        converted.checked(organization)
    }

    fn ask<T: DeserializeOwned>(
        &self,
        path: &str,
        bearer: Option<&str>,
        post: Option<&Value>,
    ) -> Result<T, Error> {
        use std::fmt::Write as _;
        let mut config = Zeroizing::new(format!("url = {}\n", quoted(&format!("{BASE}{path}"))));
        if let Some(bearer) = bearer {
            let header = Zeroizing::new(format!("Authorization: Bearer {bearer}"));
            let escaped = Zeroizing::new(quoted(&header));
            writeln!(config, "header = {}", *escaped).map_err(|_| Error::Answer)?;
        }
        if let Some(body) = post {
            writeln!(config, "data-binary = {}", quoted(&body.to_string()))
                .map_err(|_| Error::Answer)?;
        }
        let args = [
            "--disable",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--max-time",
            "20",
            "--max-filesize",
            "8000000",
            "--header",
            "Accept: application/vnd.github+json",
            "--header",
            "X-GitHub-Api-Version: 2026-03-10",
            "--header",
            "User-Agent: orcargo",
            "--header",
            "Content-Type: application/json",
            "--write-out",
            "\n%{http_code}",
            "--config",
            "-",
        ];
        let answer = self
            .0
            .feed("curl", &args, &config, LIMIT)
            .map_err(|error| match error {
                RunError::Missing(_) => Error::Curl,
                _ => Error::Network,
            })?;
        // Neither curl's diagnostic nor the server's error body is safe to repeat. Even a
        // conversion failure can echo a key we did not have beforehand to redact.
        let stdout = Zeroizing::new(answer.stdout);
        let _stderr = Zeroizing::new(answer.stderr);
        if !answer.success {
            return Err(Error::Network);
        }
        let (json, status) = stdout.rsplit_once('\n').ok_or(Error::Answer)?;
        match status {
            "200" | "201" => serde_json::from_str(json).map_err(|_| Error::Answer),
            "401" => Err(Error::Key),
            "403" | "429" => Err(Error::Wait),
            "404" | "422" => Err(Error::Repository),
            "000" => Err(Error::Network),
            _ => Err(Error::Answer),
        }
    }

    fn installations(&self, jwt: &str) -> Result<Vec<Installation>, Error> {
        let rows: Vec<Installation> = self
            .ask("/app/installations?per_page=100", Some(jwt), None)
            .map_err(|error| match error {
                // Nothing was asked about a repository yet: the App itself is gone.
                Error::Repository => Error::Key,
                other => other,
            })?;
        if rows.len() > PAGE_SIZE {
            return Err(Error::Answer);
        }
        Ok(rows
            .into_iter()
            .filter(|row| row.id != 0 && row.suspended_at.is_none())
            .collect())
    }

    fn issue(
        &self,
        jwt: &str,
        installation: u64,
        repository: Option<RepositoryId>,
    ) -> Result<Issued, Error> {
        let body = match repository {
            Some(id) => json!({"repository_ids": [id], "permissions": {"contents": "read"}}),
            None => json!({"permissions": {"contents": "read", "metadata": "read"}}),
        };
        self.ask(
            &format!("/app/installations/{installation}/access_tokens"),
            Some(jwt),
            Some(&body),
        )
    }

    /// The App's repositories, with a bound on requests and results.
    pub(crate) fn repositories(&self, key: &Key, now: Moment) -> Result<Readable, Error> {
        let jwt = key.jwt(now)?;
        let installations = self.installations(jwt.as_str())?;
        let mut answer = Readable {
            installed: !installations.is_empty(),
            repositories: Vec::new(),
            more: false,
        };
        let (mut remaining, mut ids) = (PAGES, BTreeSet::new());
        for installation in installations {
            if remaining == 0 {
                answer.more = true;
                break;
            }
            let issued = self.issue(jwt.as_str(), installation.id, None)?;
            for page in 1..=PAGES {
                let path = format!("/installation/repositories?per_page={PAGE_SIZE}&page={page}");
                let listed: Page = self.ask(&path, Some(&issued.token.0), None)?;
                if listed.repositories.len() > PAGE_SIZE {
                    return Err(Error::Answer);
                }
                for row in listed.repositories {
                    if ids.insert(row.named.id.0) {
                        answer.repositories.push(row.try_into()?);
                    }
                }
                remaining = remaining.saturating_sub(1);
                if listed.total_count <= page.saturating_mul(PAGE_SIZE) {
                    break;
                }
                if remaining == 0 {
                    answer.more = true;
                    break;
                }
            }
        }
        answer
            .repositories
            .sort_by(|a, b| b.pushed.cmp(&a.pushed).then(a.name.cmp(&b.name)));
        Ok(answer)
    }

    /// The token and verified Git address for one repository selected by number.
    pub(crate) fn grant(&self, key: &Key, id: RepositoryId, now: Moment) -> Result<Grant, Error> {
        if id.0 == 0 {
            return Err(Error::Repository);
        }
        let jwt = key.jwt(now)?;
        let installations = self.installations(jwt.as_str())?;
        if installations.is_empty() {
            return Err(Error::Installation);
        }
        for installation in installations {
            let issued = match self.issue(jwt.as_str(), installation.id, Some(id)) {
                Err(Error::Repository) => continue,
                result => result?,
            };
            let expires = Moment(date(&issued.expires_at)?).min(now.after(3600));
            if expires <= now {
                return Err(Error::Answer);
            }
            let [repo] = issued.repositories.as_slice() else {
                return Err(Error::Repository);
            };
            if repo.id != id || !repository_name(&repo.full_name) {
                return Err(Error::Repository);
            }
            let address = format!("https://github.com/{}.git", repo.full_name)
                .parse()
                .map_err(|_| Error::Repository)?;
            return Ok(Grant {
                address,
                token: Secret::from(issued.token.0.as_bytes().to_vec()),
                expires,
            });
        }
        Err(Error::Repository)
    }
}
