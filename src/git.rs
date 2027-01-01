//! The code of an app from a Git server. A small container with `git` and `ssh` fetches one commit and writes it out
//! as a zip file, which is taken apart as one that a stranger sent.
//!
//! The container gets no folder of this machine. The key or the token goes in as its input, so it is in no list of
//! processes and no variable, and stays in the memory of the container. It only goes to the server that was named.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::build_source::{self, Source as BuildSource};
use crate::config::Stack;
use crate::history;
use crate::lock::{self, LockError};
use crate::machine::{Machine, Output, RunError};
use crate::probe::{clean, message_of};
use crate::secret::Secret;
use crate::settings::Settings;
use crate::units::Bytes;
use crate::uploads::MOST;

/// Git 2.56.1 and OpenSSH 10.6 for every kind of processor.
const IMAGE: &str =
    "alpine/git:v2.56.1@sha256:6b1d697616ee661cada7b2eb3e46202087ccb6aa14cdee2b316b3cf0f2930d06";
/// Where the code of an app comes from, beside its history.
const SOURCE: &str = "git.json";
/// The key or the token alone, as the container reads it.
const SECRET: &str = "git.secret";
/// Held while the address and the secret are written or read together, so that neither is taken with another one's.
const PAIR: &str = "git.lock";
/// Getting the image can take long.
const LIMIT: Duration = Duration::from_mins(10);
/// The name that a server with tokens is given when the address holds none. Most look at the token only.
const USER: &str = "git";
/// The longest address or name of a branch.
const LONGEST: usize = 1_000;

/// Makes a key, and writes both halves.
const MAKE_KEY: &str =
    "umask 077; ssh-keygen -q -t ed25519 -N '' -C orcargo -f /secret/key && cat /secret/key.pub /secret/key";
/// Asks a server for its key, and says the fingerprint after it. One kind is enough, the best that it has.
const ASK_SERVER: &str = r#"for kind in ed25519 ecdsa rsa; do
  timeout 20 ssh-keyscan -T 15 -p "$2" -t "$kind" -- "$1" 2> /dev/null | grep -v '^#' | head -n 1 > /secret/found
  if [ -s /secret/found ]; then cat /secret/found; exec ssh-keygen -lf /secret/found; fi
done
exit 1"#;
/// Docker would keep a copy of all that a container writes, in a log of the machine or on another computer.
const FETCH: &str = r#"exec docker run --rm -i --init --log-driver none --cap-drop ALL --security-opt no-new-privileges --memory 1g --tmpfs /secret:size=1m,mode=700 -e ORCARGO_GIT_ADDRESS -e ORCARGO_GIT_SERVER -e ORCARGO_GIT_USER -e ORCARGO_GIT_KNOWN -e ORCARGO_GIT_REF -e ORCARGO_GIT_MOST --entrypoint sh "$ORCARGO_GIT_IMAGE" -c "$ORCARGO_GIT_SCRIPT" < "$ORCARGO_GIT_SECRET" > "$ORCARGO_GIT_ZIP""#;
/// The commit that was last fetched or tried.
const COMMIT: &str = "git.commit";
/// Asking for the newest commit ends by itself before this, except when the image has to be fetched first.
const ASKING: Duration = Duration::from_mins(2);

/// Runs in the container first: what lets Git read there.
const READY: &str = r#"set -euo pipefail
umask 077
ulimit -f 4194304
cat > /secret/given
export HOME=/secret GIT_TERMINAL_PROMPT=0 GIT_CONFIG_NOSYSTEM=1
# All that comes stays in one file, so the limit above counts for the whole of it.
git config --global fetch.unpackLimit 1
if [ -n "$ORCARGO_GIT_SERVER" ]; then
  export GIT_ALLOW_PROTOCOL=https
  git config --global http.lowSpeedLimit 1000
  git config --global http.lowSpeedTime 60
  if [ -s /secret/given ]; then
    git config --global "credential.$ORCARGO_GIT_SERVER.username" "$ORCARGO_GIT_USER"
    git config --global "credential.$ORCARGO_GIT_SERVER.helper" '!f() { [ "$1" = get ] && printf "password=%s\n" "$(cat /secret/given)"; }; f'
  fi
else
  export GIT_ALLOW_PROTOCOL=ssh
  printf '%s\n' "$ORCARGO_GIT_KNOWN" > /secret/known
  export GIT_SSH_COMMAND="ssh -F none -i /secret/given -o IdentitiesOnly=yes -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=/secret/known -o GlobalKnownHostsFile=/dev/null -o ConnectTimeout=20 -o ServerAliveInterval=15"
fi
"#;
/// Says which commit is the newest, and fetches nothing.
const ASK_NEWEST: &str =
    r#"timeout 40 git ls-remote -- "$ORCARGO_GIT_ADDRESS" "$ORCARGO_GIT_REF" | head -c 100000"#;
/// Fetches it. The rules in the code itself about what an archive leaves out do not count: what is not for a build is
/// decided in one place, for a folder and a zip file too.
const SCRIPT: &str = r#"git init -q --bare /code
cd /code
printf '* -export-ignore -export-subst\n' > info/attributes
timeout 600 git fetch -q --depth 1 --no-tags -- "$ORCARGO_GIT_ADDRESS" "$ORCARGO_GIT_REF" >&2
echo "Commit $(git rev-parse FETCH_HEAD)" >&2
title=$(set +o pipefail
  timeout 5 git show -s --format=%s FETCH_HEAD 2>/dev/null | head -c 4096 | head -n 1
) || title=
printf 'Orcargo commit title: %s\n' "$title" >&2
if git cat-file -e FETCH_HEAD:.gitmodules 2> /dev/null; then
  echo "The code names submodules. They are not fetched, so their folders are empty." >&2
fi
timeout 600 git archive --format=zip FETCH_HEAD | head -c "$ORCARGO_GIT_MOST""#;
const TITLE: &str = "Orcargo commit title: ";

/// Why the code cannot come from there.
#[derive(Debug, Error)]
pub enum GitError {
    /// The address makes no sense, or is not safe. It is not repeated, because it can hold a password or a token.
    #[error("this is not an address of a repository: {0}")]
    Address(&'static str),
    /// A name of a branch that Git does not allow.
    #[error("`{0}` is not the name of a branch")]
    Branch(String),
    /// A token that cannot be sent.
    #[error("the token must be one line of letters, digits and signs, without spaces")]
    Token,
    /// A token for a server that takes a key.
    #[error("a token is for an address with `https`; this one gets a key of its own")]
    NoToken,
    /// The server gave no key.
    #[error("{0} does not answer with a key of SSH: is the address right, and can this machine reach it?")]
    Silent(String),
    /// The container did not do its work.
    #[error("the container with Git does not work here: {0}")]
    Container(String),
    /// The folder of the app cannot be used.
    #[error(transparent)]
    Lock(#[from] LockError),
    /// `docker` cannot run.
    #[error(transparent)]
    Run(#[from] RunError),
    /// A file cannot be used.
    #[error("cannot use {path}: {source}")]
    File {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
    /// The file with the address is not what Orcargo wrote.
    #[error("{0} is not a file of this Orcargo; give the address again, on the page of the app or with `orcargo build <app> --git <address>`")]
    Unreadable(PathBuf),
    /// GitHub refused the installation credential.
    #[error("GitHub would not let Orcargo read the code. Check that the App installation on GitHub can read this repository.")]
    GithubClosed,
    /// The server lets nobody in without a token, or not with this one.
    #[error("the Git server lets nobody read the code this way: is the address right? When the code is private, the app needs a token that may only read it: give one with the address, on the page of the app or with `--git <address> --token`")]
    Closed,
    /// The server does not know the key.
    #[error("the Git server does not take the key of this app. Add it there as a deploy key that may only read.\n\nIts public half is:\n{0}\n")]
    KeyRefused(String),
    /// Another server answers, or the same with a new key.
    #[error("the Git server shows another key than the one you agreed to, so nothing was fetched. When its owner says that the key changed, give the address again, on the page of the app or with `--git <address>`, and look at the new one")]
    OtherServer,
    /// Another command gave the app another address.
    #[error("another address was given for this app meanwhile, so nothing was fetched")]
    Replaced,
    /// The server shows another key than a moment ago, or nobody said that it is the right one.
    #[error("the Git server shows another key than the one you agreed to; look at it again")]
    NotAgreed,
    /// No such branch.
    #[error("the Git server has no branch {0}")]
    NoBranch(String),
    /// Too much code.
    #[error("the code is too large: packed it may have at most {}", Bytes(MOST as u64))]
    TooLarge,
    /// Anything else.
    #[error("the code was not fetched; what is above says why")]
    Failed,
    /// It does not say which commit is the newest.
    #[error("the Git server does not say which commit is the newest: {0}")]
    NoAnswer(String),
}

fn at(path: &Path) -> impl FnOnce(std::io::Error) -> GitError + '_ {
    |source| GitError::File {
        path: path.to_owned(),
        source,
    }
}

/// How a server is reached.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Way {
    /// `server` is the address without the path: the token goes nowhere else.
    Https {
        server: String,
        user: String,
    },
    Ssh {
        host: String,
        port: u16,
    },
}

/// The address of a repository, without a secret in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Address {
    given: String,
    /// As Git gets it.
    text: String,
    way: Way,
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.given)
    }
}

impl From<Address> for String {
    fn from(address: Address) -> Self {
        address.given
    }
}

/// Whether this can be the name of a machine or of a person there. It never looks like an option.
fn is_name(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(['-', '.'])
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte))
}

/// Whether the name of a person in an address is a token by its look: the usual beginnings, or longer than names are.
fn is_token(user: &str) -> bool {
    const BEGINNINGS: [&str; 10] = [
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "gldt-",
        "ATBB",
        "ATCTT",
    ];
    user.len() >= 40 || BEGINNINGS.iter().any(|begin| user.starts_with(begin))
}

/// The host and the port, when one is given.
fn host_and_port(text: &str) -> Option<(&str, Option<u16>)> {
    let (host, port) = match text.split_once(':') {
        Some((host, port)) => (host, Some(port.parse().ok().filter(|port| *port > 0)?)),
        None => (text, None),
    };
    is_name(host).then_some((host, port))
}

impl TryFrom<String> for Address {
    type Error = GitError;

    fn try_from(given: String) -> Result<Self, GitError> {
        const FORM: &str =
            "write it as `https://host/team/app.git`, `git@host:team/app.git` or `ssh://git@host:22/team/app.git`";
        const SECRET: &str =
            "it holds a password or a token; leave that out and give the token by itself (in a terminal: `--token`)";
        let wrong = GitError::Address;
        if given.split_once("://").is_some_and(|(_, rest)| {
            let server = rest.split('/').next().unwrap_or_default();
            server
                .rsplit_once('@')
                .is_some_and(|(who, _)| who.contains(':'))
        }) {
            return Err(wrong(SECRET));
        }
        if given.len() > LONGEST || !given.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(wrong(FORM));
        }
        if given.starts_with("http://") {
            return Err(wrong(
                "without `https` anybody on the way can change the code",
            ));
        }
        let (user, server, path, https) = if let Some((scheme, rest)) = given.split_once("://") {
            let (server, path) = rest.split_once('/').ok_or_else(|| wrong(FORM))?;
            let (user, server) = match server.split_once('@') {
                Some((user, server)) => (Some(user), server),
                None => (None, server),
            };
            let https = match scheme {
                "https" => true,
                "ssh" => false,
                _ => return Err(wrong(FORM)),
            };
            (user, server, path, https)
        } else {
            let (server, path) = given.split_once(':').ok_or_else(|| wrong(FORM))?;
            let (user, server) = server.split_once('@').ok_or_else(|| wrong(FORM))?;
            (Some(user), server, path, false)
        };
        if user.is_some_and(is_token) {
            return Err(wrong(SECRET));
        }
        let (host, port) = host_and_port(server).ok_or_else(|| wrong(FORM))?;
        if !user.is_none_or(is_name) || path.is_empty() || path.starts_with('-') {
            return Err(wrong(FORM));
        }
        let (text, way) = if https {
            if path.contains(['?', '#']) {
                return Err(wrong(FORM));
            }
            let server = format!("https://{server}");
            let user = user.unwrap_or(USER).to_owned();
            (format!("{server}/{path}"), Way::Https { server, user })
        } else {
            let port = port.unwrap_or(22);
            let host = host.to_owned();
            (given.clone(), Way::Ssh { host, port })
        };
        Ok(Self { given, text, way })
    }
}

impl std::str::FromStr for Address {
    type Err = GitError;

    fn from_str(text: &str) -> Result<Self, GitError> {
        Self::try_from(text.to_owned())
    }
}

impl Address {
    /// Whether it is reached with a key of SSH, and not with a token.
    #[must_use]
    pub fn needs_key(&self) -> bool {
        matches!(self.way, Way::Ssh { .. })
    }
}

/// The name of a branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Branch(String);

impl From<Branch> for String {
    fn from(branch: Branch) -> Self {
        branch.0
    }
}

impl TryFrom<String> for Branch {
    type Error = GitError;

    /// A colon or a star would ask Git for something else than one branch.
    fn try_from(name: String) -> Result<Self, GitError> {
        let good = !name.is_empty()
            && name.len() <= LONGEST
            && !name.starts_with(['-', '/'])
            && !name.ends_with(['/', '.'])
            && !name.contains("..")
            && !name.contains("//")
            && !name.contains("@{")
            && !name.contains([':', '*', '?', '[', '\\', '^', '~'])
            && !name.chars().any(|c| c.is_whitespace() || c.is_control());
        if good {
            Ok(Self(name))
        } else {
            Err(GitError::Branch(name))
        }
    }
}

impl std::str::FromStr for Branch {
    type Err = GitError;

    fn from_str(text: &str) -> Result<Self, GitError> {
        Self::try_from(text.to_owned())
    }
}

/// The key that a server showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// As a line of `known_hosts`.
    line: String,
    /// Such as `SHA256:…`, as the owners of Git servers publish it.
    pub fingerprint: String,
    /// The kind of the key, such as `ED25519`.
    pub kind: String,
}

impl Shown {
    /// Reads the line of `ssh-keyscan` and the one of `ssh-keygen`, such as `256 SHA256:… host (ED25519)`. Both hold
    /// words of a stranger.
    fn read(text: &str) -> Option<Self> {
        let printable = |text: &&str| text.bytes().all(|byte| (b' '..=b'~').contains(&byte));
        let mut lines = text.lines().map(str::trim).filter(printable);
        let line = lines.next().filter(|line| line.split(' ').count() == 3)?;
        let words: Vec<&str> = lines.next()?.split_whitespace().collect();
        let fingerprint = words.get(1).filter(|word| word.starts_with("SHA256:"))?;
        let kind = words.last()?.trim_matches(['(', ')']);
        Some(Self {
            line: line.to_owned(),
            fingerprint: (*fingerprint).to_owned(),
            kind: kind.to_owned(),
        })
    }
}

/// Runs a program of the image that needs no secret from here.
fn ask(machine: &dyn Machine, network: &[&str], script: &[&str]) -> Result<Output, RunError> {
    let mut args = vec!["run", "--rm", "--init", "--cap-drop", "ALL"];
    // A new key comes out this way, and must not stay in a log of Docker.
    args.extend(["--log-driver", "none"]);
    args.extend(["--security-opt", "no-new-privileges"]);
    args.extend(["--tmpfs", "/secret:size=1m,mode=700"]);
    args.extend(network);
    args.extend(["--entrypoint", "sh", IMAGE, "-c"]);
    args.extend(script);
    machine.run("docker", &args, LIMIT)
}

/// Asks the server of an address for its key; nothing for a server that has a certificate.
///
/// # Errors
/// When it does not answer.
pub fn server_key(machine: &dyn Machine, address: &Address) -> Result<Option<Shown>, GitError> {
    let Way::Ssh { host, port } = &address.way else {
        return Ok(None);
    };
    let port = port.to_string();
    let output = ask(machine, &[], &[ASK_SERVER, "sh", host, &port])?;
    if !output.success {
        // Docker itself says why it cannot run; the scan says nothing.
        let said = message_of(&Settings::parse(""), &output.stderr);
        if said.contains("docker") {
            return Err(GitError::Container(said));
        }
    }
    Shown::read(&output.stdout)
        .map(Some)
        .ok_or_else(|| GitError::Silent(host.clone()))
}

/// A key that only one app has.
pub struct Key {
    public: String,
    private: Secret,
}

impl Key {
    /// The key that this app has for this address already, so that nobody has to add another one there.
    ///
    /// # Errors
    /// When its file cannot be read.
    pub fn kept(
        stack: &Stack,
        machine: &dyn Machine,
        address: &Address,
    ) -> Result<Option<Self>, GitError> {
        let kept = kept_secret(stack, machine, address)?;
        Ok(kept.and_then(|(source, private)| {
            let public = source.public_key?;
            Some(Self { public, private })
        }))
    }
}

/// Makes a key for one app. The private half stays on this machine.
///
/// # Errors
/// When the container does not make one.
pub fn new_key(machine: &dyn Machine) -> Result<Key, GitError> {
    let output = ask(machine, &["--network", "none"], &[MAKE_KEY])?;
    let made = output.stdout.split_once('\n').filter(|(public, private)| {
        output.success && public.starts_with("ssh-ed25519 ") && private.contains("PRIVATE KEY")
    });
    let (public, private) =
        made.ok_or_else(|| GitError::Container(message_of(&Settings::parse(""), &output.stderr)))?;
    Ok(Key {
        public: public.trim().to_owned(),
        private: Secret::from(private.as_bytes().to_vec()),
    })
}

/// What lets the app read the code.
pub enum Access {
    /// Everybody may read it.
    Open,
    /// A token for a server with `https`.
    Token(Secret),
    /// A key for a server with SSH, and the key of that server.
    Key(Key, Shown),
}

impl Access {
    /// What lets an app read at `address`, for a person who agreed to the server with this fingerprint, and whether that
    /// is a new key. What the app `stack` has for the same address stays when nothing new is given.
    pub(crate) fn agreed(
        machine: &dyn Machine,
        stack: Option<&Stack>,
        address: &Address,
        token: Option<Secret>,
        fingerprint: Option<&str>,
    ) -> Result<(Self, bool), GitError> {
        let Some(server) = server_key(machine, address)? else {
            let kept = match (&token, stack) {
                (None, Some(stack)) => kept_secret(stack, machine, address)?,
                _ => None,
            };
            let token = token.or(kept.map(|(_, token)| token));
            return Ok((token.map_or(Self::Open, Self::Token), false));
        };
        if token.is_some() {
            return Err(GitError::NoToken);
        }
        if fingerprint != Some(server.fingerprint.as_str()) {
            return Err(GitError::NotAgreed);
        }
        let kept = match stack {
            Some(stack) => Key::kept(stack, machine, address)?,
            None => None,
        };
        let new = kept.is_none();
        let key = kept.map_or_else(|| new_key(machine), Ok)?;
        Ok((Self::Key(key, server), new))
    }
}

/// The key or the token that this app has for this address already, and where it belongs to.
fn kept_secret(
    stack: &Stack,
    machine: &dyn Machine,
    address: &Address,
) -> Result<Option<(Source, Secret)>, GitError> {
    let _pair = hold(stack)?;
    // A file that is not readable is about to be replaced.
    let source = match Source::of(stack, machine) {
        Err(GitError::Unreadable(_)) => None,
        source => source?,
    };
    let Some(source) =
        source.filter(|source| source.address == *address && source.github.is_none())
    else {
        return Ok(None);
    };
    let path = history::folder(stack).join(SECRET);
    let secret = machine.read(&path).map_err(at(&path))?;
    Ok((!secret.is_empty()).then(|| (source, Secret::from(secret.into_bytes()))))
}

/// One commit, by its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit(String);

impl Commit {
    fn read(text: &str) -> Option<Self> {
        (build_source::valid_commit(text) && !text.bytes().any(|byte| byte.is_ascii_uppercase()))
            .then(|| Self(text.to_owned()))
    }

    /// As much of it as Git shows to people.
    #[must_use]
    pub fn short(&self) -> &str {
        self.0.get(..7).unwrap_or(&self.0)
    }

    /// The one that was last fetched or tried for this app; nothing when that was not written down.
    pub(crate) fn last(stack: &Stack, machine: &dyn Machine) -> Result<Option<Self>, GitError> {
        let path = history::folder(stack).join(COMMIT);
        match machine.read(&path) {
            Ok(text) => Ok(Self::read(text.trim())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(at(&path)(error)),
        }
    }

    /// Writes down that this one is tried.
    pub(crate) fn note(&self, stack: &Stack, machine: &dyn Machine) -> Result<(), GitError> {
        let path = history::folder(stack).join(COMMIT);
        write(machine, &path, &format!("{}\n", self.0))
    }
}

/// Renews a GitHub source before a terminal build. Other sources can be used as they are.
///
/// # Errors
/// The GitHub connection, repository, or local Git source could not be used.
pub fn renew_for_terminal(
    data: &Path,
    stack: &Stack,
    source: &Source,
    machine: &dyn Machine,
) -> Result<(), impl std::error::Error + Send + Sync> {
    crate::github::terminal(data, stack, source, machine)
}

/// Where the code of an app comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// The repository.
    pub address: Address,
    /// The branch; the one that the server names when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<Branch>,
    /// The public half of the key of the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    /// The key of the server that a person agreed to, as a line of `known_hosts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    server_key: Option<String>,
    /// The GitHub connection and repository that grant this app access.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) github: Option<crate::github::Selection>,
}

/// Holds the address and the secret of an app together.
fn hold(stack: &Stack) -> Result<std::fs::File, LockError> {
    let path = history::folder(stack).join(PAIR);
    lock::hold(
        stack,
        &path,
        "another orcargo uses the Git server of this app now",
    )
}

fn write(machine: &dyn Machine, path: &Path, text: &str) -> Result<(), GitError> {
    if machine.exists(path) {
        machine.replace(path, text)
    } else {
        machine.create_private(path, text)
    }
    .map_err(at(path))
}

/// The text without the key or the token of the app.
fn without(hidden: &str, text: String) -> String {
    match hidden.trim() {
        "" => text,
        hidden => text.replace(hidden, "•••"),
    }
}

impl Source {
    /// Where the code of this app comes from; nothing when it comes from a folder or a zip file.
    ///
    /// # Errors
    /// When the file cannot be read.
    pub fn of(stack: &Stack, machine: &dyn Machine) -> Result<Option<Self>, GitError> {
        Self::at(&history::folder(stack), machine)
    }

    pub(crate) fn at(folder: &Path, machine: &dyn Machine) -> Result<Option<Self>, GitError> {
        let path = folder.join(SOURCE);
        match machine.read(&path) {
            Ok(text) => {
                let source: Self =
                    serde_json::from_str(&text).map_err(|_| GitError::Unreadable(path.clone()))?;
                if source.github.is_some() && !source.github_address() {
                    return Err(GitError::Unreadable(path));
                }
                Ok(Some(source))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(at(&path)(error)),
        }
    }

    /// Whether the app has a token for its server.
    pub(crate) fn has_token(&self, stack: &Stack, machine: &dyn Machine) -> Result<bool, GitError> {
        if self.github.is_some() {
            return Ok(false);
        }
        let path = history::folder(stack).join(SECRET);
        let empty = machine.read(&path).map_err(at(&path))?.is_empty();
        Ok(self.public_key.is_none() && !empty)
    }

    /// Keeps where the code comes from, with what lets the app read it, in two files for their owner only.
    ///
    /// # Errors
    /// When a token has a form that no server gives out, or a file cannot be written.
    pub fn keep(
        stack: &Stack,
        machine: &dyn Machine,
        address: Address,
        branch: Option<Branch>,
        access: &Access,
    ) -> Result<Self, GitError> {
        let (secret, public_key, server_key) = match access {
            Access::Open => (&[][..], None, None),
            Access::Token(token) => (token.expose(), None, None),
            Access::Key(key, server) => (
                key.private.expose(),
                Some(key.public.clone()),
                Some(server.line.clone()),
            ),
        };
        let secret = std::str::from_utf8(secret).map_err(|_| GitError::Token)?;
        if matches!(access, Access::Token(_))
            && (secret.is_empty() || !secret.bytes().all(|byte| byte.is_ascii_graphic()))
        {
            return Err(GitError::Token);
        }
        let source = Self {
            address,
            branch,
            public_key,
            server_key,
            github: None,
        };
        source.write_pair(stack, machine, secret)?;
        Ok(source)
    }

    fn write_pair(
        &self,
        stack: &Stack,
        machine: &dyn Machine,
        secret: &str,
    ) -> Result<(), GitError> {
        let _pair = hold(stack)?;
        let folder = history::folder(stack);
        let path = folder.join(SOURCE);
        if self.github.is_some() && crate::act::removal_started(stack, machine) {
            return Err(GitError::Replaced);
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|error| at(&path)(std::io::Error::other(error)))?;
        // Never an old address with a new secret: that would send it to the wrong server.
        if machine.exists(&path) {
            machine.replace(&path, "").map_err(at(&path))?;
        }
        write(machine, &folder.join(SECRET), secret)?;
        write(machine, &path, &text)
    }

    pub(crate) fn keep_github(
        stack: &Stack,
        machine: &dyn Machine,
        address: Address,
        branch: Option<Branch>,
        selection: crate::github::Selection,
        token: &Secret,
    ) -> Result<Self, GitError> {
        let source = Self {
            address,
            branch,
            public_key: None,
            server_key: None,
            github: Some(selection),
        };
        let secret = std::str::from_utf8(token.expose()).map_err(|_| GitError::GithubClosed)?;
        source.write_pair(stack, machine, secret)?;
        Ok(source)
    }

    fn github_address(&self) -> bool {
        self.address.text.starts_with("https://github.com/")
            && self.public_key.is_none()
            && self.server_key.is_none()
    }

    /// Replaces only the credential. Another choice or a removal wins over the in-flight request.
    pub(crate) fn replace_github_token(
        &self,
        stack: &Stack,
        machine: &dyn Machine,
        token: &Secret,
    ) -> Result<(), GitError> {
        let _pair = hold(stack)?;
        if crate::act::removal_started(stack, machine)
            || Self::of(stack, machine)?.as_ref() != Some(self)
        {
            return Err(GitError::Replaced);
        }
        let secret = std::str::from_utf8(token.expose()).map_err(|_| GitError::GithubClosed)?;
        write(machine, &history::folder(stack).join(SECRET), secret)
    }

    /// The name of the branch as the server knows it.
    fn reference(&self) -> String {
        self.branch.as_ref().map_or_else(
            || "HEAD".to_owned(),
            |branch| format!("refs/heads/{}", branch.0),
        )
    }

    /// What the container has to know. None of it is a secret.
    fn variables<'a>(&'a self, reference: &'a str) -> [(&'static str, &'a str); 5] {
        let (server, user) = match &self.address.way {
            Way::Https { server, user } => (server.as_str(), user.as_str()),
            Way::Ssh { .. } => ("", ""),
        };
        let known = self.server_key.as_deref().unwrap_or_default();
        [
            ("ORCARGO_GIT_ADDRESS", self.address.text.as_str()),
            ("ORCARGO_GIT_SERVER", server),
            (
                "ORCARGO_GIT_USER",
                if self.github.is_some() {
                    "x-access-token"
                } else {
                    user
                },
            ),
            ("ORCARGO_GIT_KNOWN", known),
            ("ORCARGO_GIT_REF", reference),
        ]
    }

    /// Asks the server for the newest commit, without fetching it.
    ///
    /// # Errors
    /// Why it is not known.
    pub(crate) fn newest(&self, stack: &Stack, machine: &dyn Machine) -> Result<Commit, GitError> {
        let hidden = {
            // Not held while the server answers: a build that a person begins must not be refused for this.
            let _pair = hold(stack)?;
            if Self::of(stack, machine)?.as_ref() != Some(self) {
                return Err(GitError::Replaced);
            }
            let secret = history::folder(stack).join(SECRET);
            machine.read(&secret).map_err(at(&secret))?
        };
        let reference = self.reference();
        let variables = self
            .variables(&reference)
            .map(|(name, value)| format!("{name}={value}"));
        let mut args = vec!["run", "--rm", "-i", "--init", "--log-driver", "none"];
        args.extend(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"]);
        args.extend(["--memory", "1g", "--tmpfs", "/secret:size=1m,mode=700"]);
        args.extend(variables.iter().flat_map(|one| ["-e", one.as_str()]));
        let script = format!("{READY}{ASK_NEWEST}");
        args.extend(["--entrypoint", "sh", IMAGE, "-c", &script]);
        let output = machine.feed("docker", &args, &hidden, ASKING)?;
        if output.success {
            // The server looks for names that end like this one.
            let found = output.stdout.lines().find_map(|line| {
                let (commit, name) = line.split_once('\t')?;
                (name == reference).then(|| Commit::read(commit))?
            });
            return found.ok_or_else(|| {
                GitError::NoBranch(reference.trim_start_matches("refs/heads/").to_owned())
            });
        }
        let known = output.stderr.lines().find_map(|line| self.reason(line));
        Err(known.unwrap_or_else(|| {
            let said = message_of(&Settings::parse(""), &output.stderr);
            GitError::NoAnswer(without(&hidden, said))
        }))
    }

    /// Fetches the newest commit into the zip file `to`, which must not be there, and reports its source.
    ///
    /// # Errors
    /// Why there is no code. The file may hold a part of it then.
    pub(crate) fn fetch(
        &self,
        stack: &Stack,
        machine: &dyn Machine,
        to: &Path,
        show: &mut dyn FnMut(&str),
    ) -> Result<Option<BuildSource>, GitError> {
        let _pair = hold(stack)?;
        if Self::of(stack, machine)?.as_ref() != Some(self) {
            return Err(GitError::Replaced);
        }
        let secret = history::folder(stack).join(SECRET);
        let hidden = machine.read(&secret).map_err(at(&secret))?;
        machine.create_private(to, "").map_err(at(to))?;
        let reference = self.reference();
        let script = format!("{READY}{SCRIPT}");
        // One more, to see that it is too large.
        let most = MOST.saturating_add(1).to_string();
        let (secret, zip) = (secret.to_string_lossy(), to.to_string_lossy());
        let mut variables = self.variables(&reference).to_vec();
        variables.extend([
            ("ORCARGO_GIT_MOST", most.as_str()),
            ("ORCARGO_GIT_IMAGE", IMAGE),
            ("ORCARGO_GIT_SCRIPT", &script),
            ("ORCARGO_GIT_SECRET", &secret),
            ("ORCARGO_GIT_ZIP", &zip),
        ]);
        let from = self
            .branch
            .as_ref()
            .map_or_else(String::new, |branch| format!(", branch {}", branch.0));
        show(&format!("Fetching {}{from}.", self.address));
        let (mut why, mut commit) = (None, None);
        let mut title = String::new();
        let settings = Settings::parse("");
        let good = machine.step(FETCH, &variables, &mut |line| {
            if let Some(text) = line.strip_prefix(TITLE) {
                title = build_source::title(&without(&hidden, clean(&settings, text)));
                return;
            }
            why = why.take().or_else(|| self.reason(line));
            commit = line
                .strip_prefix("Commit ")
                .and_then(Commit::read)
                .or(commit.take());
            // What a server says is a text of a stranger, and it was given the token.
            let line = clean(&settings, line);
            show(&without(&hidden, line));
        })?;
        // Whoever asked for it: it does not go live a second time by itself.
        if let Some(commit) = &commit {
            commit.note(stack, machine)?;
        }
        let length = std::fs::metadata(to).map_err(at(to))?.len();
        if length > MOST as u64 {
            return Err(GitError::TooLarge);
        }
        if good {
            return Ok(commit.map(|commit| BuildSource::Git {
                commit: commit.0,
                title: title.into(),
            }));
        }
        Err(why.unwrap_or(GitError::Failed))
    }

    /// What a line of Git or SSH means, when it is one of the usual troubles.
    fn reason(&self, line: &str) -> Option<GitError> {
        if line.contains("Host key verification failed") {
            Some(GitError::OtherServer)
        } else if line.contains("Permission denied (") {
            let key = self.public_key.clone().unwrap_or_default();
            Some(GitError::KeyRefused(key))
        } else if line.contains("could not read Username")
            || line.contains("Authentication failed")
            || (self.github.is_some()
                && (line.contains("Repository not found") || line.contains("returned error: 403")))
        {
            Some(if self.github.is_some() {
                GitError::GithubClosed
            } else {
                GitError::Closed
            })
        } else if line.contains("couldn't find remote ref") {
            let branch = self.branch.clone().map_or_else(String::new, String::from);
            Some(GitError::NoBranch(branch))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::copies::tests::Host;
    use std::os::unix::fs::PermissionsExt as _;

    const SCAN: &str = "[git.example.com]:2222 ssh-ed25519 AAAAC3Nz\n256 SHA256:wHCi/x+Y [git.example.com]:2222 (ED25519)\n";

    fn address(text: &str) -> Address {
        text.parse().unwrap()
    }

    #[test]
    fn an_address_is_one_of_three_forms() {
        let plain = address("https://git.example.com/team/app.git");
        assert!(!plain.needs_key());
        let named = address("https://deploy@git.example.com:8443/team/app.git");
        assert_eq!(named.text, "https://git.example.com:8443/team/app.git");
        assert_eq!(
            named.way,
            Way::Https {
                server: "https://git.example.com:8443".to_owned(),
                user: "deploy".to_owned()
            }
        );
        for (text, port) in [
            ("git@git.example.com:team/app.git", 22),
            ("ssh://git@git.example.com/team/app.git", 22),
            ("ssh://git@git.example.com:2222/team/app.git", 2222),
        ] {
            let host = "git.example.com".to_owned();
            assert_eq!(address(text).way, Way::Ssh { host, port });
            assert_eq!(address(text).text, text);
        }
    }

    #[test]
    fn an_address_cannot_name_a_program_a_file_or_an_option() {
        for text in [
            "",
            "/srv/app",
            "file:///srv/app",
            "ext::sh -c id",
            "http://git.example.com/app.git",
            "git://git.example.com/app.git",
            "https://git.example.com",
            "https://git.example.com/",
            "https://git.example.com/app.git?x=1",
            "https:///app.git",
            "ssh://-oProxyCommand=id/app.git",
            "git@-oProxyCommand=id:app.git",
            "-x@git.example.com:app.git",
            "git@git.example.com:--upload-pack=id",
            "ssh://git@git.example.com:0/app.git",
            "ssh://git@git.example.com:x/app.git",
            "https://git.example.com/a b",
            "https://git.example.com/a\nb",
        ] {
            assert!(text.parse::<Address>().is_err(), "{text}");
        }
        let error = "https://me:topsecret@git.example.com/app.git"
            .parse::<Address>()
            .unwrap_err()
            .to_string();
        assert!(!error.contains("topsecret") && error.contains("--token"));
        for text in [
            "me:topsecret@git.example.com/app.git",
            "https://git.example.com/app.git?access_token=topsecret",
        ] {
            let error = text.parse::<Address>().unwrap_err().to_string();
            assert!(!error.contains("topsecret"), "{error}");
        }
        let long = "a1".repeat(20);
        for token in [
            "ghp_topsecret",
            "github_pat_topsecret",
            "glpat-topsecret",
            &long,
        ] {
            for given in [
                format!("https://{token}@git.example.com/app.git"),
                format!("ssh://{token}@git.example.com/app.git"),
                format!("{token}@git.example.com:app.git"),
            ] {
                let error = given.parse::<Address>().unwrap_err().to_string();
                assert!(
                    !error.contains(token) && error.contains("--token"),
                    "{error}"
                );
            }
        }
    }

    #[test]
    fn a_branch_is_one_name() {
        for name in ["main", "feature/new-page", "v1.2"] {
            assert!(name.parse::<Branch>().is_ok(), "{name}");
        }
        for name in ["", "a:b", "*", "-x", "a b", "a..b", "a@{1}", "/a", "a^"] {
            assert!(name.parse::<Branch>().is_err(), "{name}");
        }
    }

    #[test]
    fn the_key_of_a_server_is_read_whole_or_not_at_all() {
        let shown = Shown::read(SCAN).unwrap();
        assert_eq!(shown.fingerprint, "SHA256:wHCi/x+Y");
        assert_eq!(shown.kind, "ED25519");
        assert_eq!(shown.line, "[git.example.com]:2222 ssh-ed25519 AAAAC3Nz");
        for text in [
            "",
            "one line",
            "a b c\n256 MD5:1 a (X)",
            "a b c d\n256 SHA256:1 a (X)",
        ] {
            assert_eq!(Shown::read(text), None, "{text}");
        }
    }

    struct World {
        folder: PathBuf,
        host: Host,
        stack: Stack,
    }

    impl World {
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("orcargo-git-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let file = folder.join("orcargo.yaml");
            let text = "version: 1\nname: blog\nenvironments:\n  default:\n    compose_file: compose.yaml\n";
            std::fs::write(&file, text).unwrap();
            let host = Host::new(folder.clone());
            *host.lines.borrow_mut() = vec!["Commit abc"];
            let stack = crate::config::load(&file, None).unwrap();
            Self {
                folder,
                host,
                stack,
            }
        }

        fn keep(&self, text: &str, access: &Access) -> Result<Source, GitError> {
            Source::keep(&self.stack, &self.host, address(text), None, access)
        }

        fn fetch(&self, source: &Source) -> (Result<Option<BuildSource>, GitError>, String) {
            let to = history::folder(&self.stack).join("code.zip");
            let mut said = String::new();
            let result = source.fetch(&self.stack, &self.host, &to, &mut |line| {
                said.push_str(line);
                said.push('\n');
            });
            std::fs::remove_file(&to).unwrap();
            (result, said)
        }
    }

    impl Drop for World {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.folder).unwrap();
        }
    }

    fn token(text: &str) -> Access {
        Access::Token(Secret::from(text.as_bytes().to_vec()))
    }

    #[test]
    fn an_old_git_source_keeps_its_file_shape() {
        let text = r#"{"address":"https://git.example.com/team/app.git","branch":"main"}"#;
        let old: Source = serde_json::from_str(text).unwrap();
        assert!(old.github.is_none());
        assert_eq!(serde_json::to_string(&old).unwrap(), text);
        let github = r#"{"address":"https://github.com/team/blog.git","github":{"connection":8,"repository":123}}"#;
        let source: Source = serde_json::from_str(github).unwrap();
        assert_eq!(serde_json::to_string(&source).unwrap(), github);
        assert_eq!(
            source.variables("HEAD")[2],
            ("ORCARGO_GIT_USER", "x-access-token")
        );
    }

    #[test]
    fn a_token_is_in_one_private_file_and_nowhere_else() {
        let world = World::new("token");
        let source = world
            .keep("https://git.example.com/app.git", &token("tok-123"))
            .unwrap();
        assert_eq!(
            Source::of(&world.stack, &world.host).unwrap(),
            Some(source.clone())
        );
        let folder = history::folder(&world.stack);
        for name in [SOURCE, SECRET] {
            let mode = std::fs::metadata(folder.join(name)).unwrap().permissions();
            assert_eq!(mode.mode() & 0o777, 0o600, "{name}");
        }
        let kept = std::fs::read_to_string(folder.join(SOURCE)).unwrap();
        assert!(!kept.contains("tok-123"));

        // A server can say it back.
        *world.host.lines.borrow_mut() = vec!["remote: hello tok-123"];
        let (result, said) = world.fetch(&source);
        assert_eq!(result.unwrap(), None);
        assert!(said.contains("remote: hello •••"), "{said}");
        let ran = world.host.ran.borrow().join("\n");
        assert!(ran.contains("git.secret"), "{ran}");
        assert!(!ran.contains("tok-123") && !said.contains("tok-123"));

        // Another address without a token leaves none behind.
        let open = world.keep("https://other.example.com/app.git", &Access::Open);
        open.unwrap();
        let secret = std::fs::read_to_string(folder.join(SECRET)).unwrap();
        assert_eq!(secret, "");
    }

    #[test]
    fn docker_keeps_no_log_of_what_a_container_writes() {
        let world = World::new("log");
        assert!(new_key(&world.host).is_err());
        let ran = world.host.ran.borrow().join("\n");
        assert!(
            ran.contains("ssh-keygen") && ran.contains("--log-driver none"),
            "{ran}"
        );
        assert!(FETCH.contains(" --log-driver none "));
    }

    #[test]
    fn a_secret_goes_only_to_the_address_it_was_given_with() {
        let world = World::new("pair");
        let first = "https://git.example.com/app.git";
        let old = world.keep(first, &token("tok-1")).unwrap();
        let other = "https://other.example.com/app.git";
        let new = world.keep(other, &token("tok-2")).unwrap();
        let to = history::folder(&world.stack).join("code.zip");
        let fetch = |source: &Source| source.fetch(&world.stack, &world.host, &to, &mut |_| ());
        assert!(matches!(fetch(&old), Err(GitError::Replaced)));
        assert!(world.host.ran.borrow().is_empty());

        // Nor while another command writes them.
        let held = hold(&world.stack).unwrap();
        assert!(matches!(fetch(&new), Err(GitError::Lock(_))));
        assert!(matches!(
            world.keep(first, &Access::Open),
            Err(GitError::Lock(_))
        ));
        drop(held);
        assert_eq!(fetch(&new).unwrap(), None);
    }

    #[test]
    fn the_newest_commit_is_asked_for_without_showing_the_token() {
        let world = World::new("newest");
        let text = "https://git.example.com/app.git";
        let mut source = world.keep(text, &token("tok-123")).unwrap();
        let answers = |text: &str| *world.host.answer.borrow_mut() = Ok(text.to_owned());
        let (one, two) = ("1".repeat(40), "a".repeat(40));
        answers(&format!("{one}\trefs/remotes/origin/HEAD\n{two}\tHEAD\n"));
        let newest = source.newest(&world.stack, &world.host).unwrap();
        assert_eq!(
            (newest.0.as_str(), newest.short()),
            (two.as_str(), "aaaaaaa")
        );
        assert_eq!(world.host.fed.borrow().as_slice(), ["tok-123"]);
        let ran = world.host.ran.borrow().join("\n");
        assert!(ran.contains("ls-remote") && ran.contains("--log-driver none"));
        assert!(!ran.contains("tok-123"), "{ran}");

        for text in ["", "HEAD\tHEAD\n", "1111\tHEAD\n"] {
            answers(text);
            let result = source.newest(&world.stack, &world.host);
            assert!(matches!(result, Err(GitError::NoBranch(_))), "{text}");
        }
        *world.host.answer.borrow_mut() = Err("fatal: tok-123 is no use".to_owned());
        let error = source.newest(&world.stack, &world.host).unwrap_err();
        assert!(!error.to_string().contains("tok-123") && error.to_string().contains("no use"));
        *world.host.answer.borrow_mut() = Err("fatal: Authentication failed".to_owned());
        let result = source.newest(&world.stack, &world.host);
        assert!(matches!(result, Err(GitError::Closed)));
        // Another address was given since the app was read.
        source.branch = Some("other".parse().unwrap());
        let result = source.newest(&world.stack, &world.host);
        assert!(matches!(result, Err(GitError::Replaced)));
    }

    #[test]
    fn a_commit_that_was_fetched_is_written_down() {
        const COMMIT: &str = "1234567890123456789012345678901234567890";
        let world = World::new("commit");
        let source = world.keep("https://git.example.com/app.git", &token("tok-123"));
        let source = source.unwrap();
        assert_eq!(world.fetch(&source).0.unwrap(), None);
        assert_eq!(Commit::last(&world.stack, &world.host).unwrap(), None);
        *world.host.lines.borrow_mut() = vec![
            "Commit 1234567890123456789012345678901234567890",
            "Orcargo commit title: A \u{202e}new\t page tok-123",
            "more",
        ];
        let (fetched, said) = world.fetch(&source);
        assert_eq!(
            fetched.unwrap(),
            Some(BuildSource::Git {
                commit: COMMIT.to_owned(),
                title: "A new page •••".into()
            })
        );
        assert!(!said.contains("tok-123") && !said.contains(TITLE));
        assert!(said.contains(&format!("Commit {COMMIT}\n")));
        let last = Commit::last(&world.stack, &world.host).unwrap().unwrap();
        assert_eq!(last.short(), "1234567");
        world.host.lines.borrow_mut().remove(1);
        assert_eq!(
            world.fetch(&source).0.unwrap(),
            Some(BuildSource::Git {
                commit: COMMIT.to_owned(),
                title: "".into()
            })
        );
    }

    #[test]
    fn a_token_is_one_word() {
        let world = World::new("word");
        for text in ["", "a b", "a\nurl=https://other.example.com"] {
            let result = world.keep("https://git.example.com/app.git", &token(text));
            assert!(matches!(result, Err(GitError::Token)), "{text}");
        }
        assert_eq!(Source::of(&world.stack, &world.host).unwrap(), None);
    }

    #[test]
    fn the_usual_troubles_have_a_sentence() {
        let world = World::new("trouble");
        let key = Key {
            public: "ssh-ed25519 AAAA orcargo".to_owned(),
            private: Secret::from(b"PRIVATE KEY".to_vec()),
        };
        let access = Access::Key(key, Shown::read(SCAN).unwrap());
        let source = world.keep("git@git.example.com:app.git", &access).unwrap();
        let kept = |text| Key::kept(&world.stack, &world.host, &address(text)).unwrap();
        let same = kept("git@git.example.com:app.git").unwrap();
        assert_eq!(same.private.expose(), b"PRIVATE KEY");
        assert!(kept("git@git.example.com:other.git").is_none());
        world.host.good.set(false);
        let said = |line| {
            *world.host.lines.borrow_mut() = vec![line, "fatal: more"];
            world.fetch(&source).0.unwrap_err()
        };
        assert!(matches!(
            said("Host key verification failed."),
            GitError::OtherServer
        ));
        let refused = said("git@git.example.com: Permission denied (publickey).").to_string();
        assert!(refused.contains("ssh-ed25519 AAAA orcargo"), "{refused}");
        assert!(matches!(
            said("fatal: couldn't find remote ref refs/heads/x"),
            GitError::NoBranch(_)
        ));
        assert!(matches!(
            said("fatal: Authentication failed for 'https://…'"),
            GitError::Closed
        ));
        assert!(matches!(said("something else"), GitError::Failed));
        let ran = world.host.ran.borrow().join("\n");
        assert!(ran.contains("[git.example.com]:2222 ssh-ed25519 AAAAC3Nz"));
        assert!(!ran.contains("PRIVATE KEY"), "{ran}");
    }
}
