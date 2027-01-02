//! Questions that both `check` and `status` ask.

use std::io::ErrorKind;
use std::time::Duration;

use crate::config::Stack;
use crate::machine::Machine;
use crate::report::{DiskUse, Finding, Outcome};
use crate::settings::Settings;
use crate::units::Bytes;

const QUICK: Duration = Duration::from_secs(15);
const COMMAND: Duration = Duration::from_secs(120);
const LONGEST_MESSAGE: usize = 300;

/// What Docker says about the machine it runs on.
#[derive(Debug)]
pub struct Engine {
    /// Its version.
    pub version: String,
    /// The memory it can use.
    pub memory: Bytes,
    /// Where it keeps images and volumes.
    pub folder: String,
}

/// Asks the Docker engine who it is.
///
/// # Errors
/// Why Docker cannot be reached.
pub fn engine(machine: &dyn Machine) -> Result<Engine, String> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Info {
        #[serde(default)]
        server_version: String,
        #[serde(default)]
        mem_total: u64,
        #[serde(default)]
        docker_root_dir: String,
    }
    let output = machine
        .run("docker", &["info", "--format", "{{json .}}"], QUICK)
        .map_err(|error| error.to_string())?;
    let info: Option<Info> = serde_json::from_str(&output.stdout).ok();
    match info {
        Some(info) if output.success && !info.server_version.is_empty() => Ok(Engine {
            version: info.server_version,
            memory: Bytes(info.mem_total),
            folder: info.docker_root_dir,
        }),
        _ => Err(if output.stderr.trim().is_empty() {
            "Docker does not answer".to_owned()
        } else {
            output.stderr
        }),
    }
}

/// The free space where Docker keeps its data, or beside the stack when Docker runs in a virtual
/// machine whose disk is not visible from here.
pub fn disk(
    stack: &Stack,
    machine: &dyn Machine,
    engine: Option<&Engine>,
    least: Option<Bytes>,
) -> Finding {
    const LABEL: &str = "disk";
    let docker = engine
        .map(|engine| engine.folder.as_str())
        .filter(|folder| !folder.is_empty() && machine.exists(folder.as_ref()));
    let folder = docker.map_or_else(
        || stack.folder.to_string_lossy().into_owned(),
        ToOwned::to_owned,
    );
    let Space { free, used, .. } = match space(machine, &folder) {
        Ok(space) => space,
        Err(why) => return Finding::new(LABEL, Outcome::Unknown, why),
    };
    let outcome = match least {
        Some(least) if free < least => Outcome::Fail,
        None if used >= 90 => Outcome::Warn,
        _ => Outcome::Ok,
    };
    let mut detail = format!("{used}% used, {free} free");
    if let (Outcome::Fail, Some(least)) = (outcome, least) {
        detail = format!("{detail}; at least {least} is needed");
    }
    if docker.is_none() {
        detail.push_str(" (the disk of this folder; Docker's own disk is not visible from here)");
    }
    Finding {
        disk: Some(DiskUse {
            used_percent: used,
            free: free.0,
        }),
        ..Finding::new(LABEL, outcome, detail)
    }
}

/// How full the disk under a folder is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Space {
    /// All of it.
    pub(crate) total: Bytes,
    /// What is free for a program.
    pub(crate) free: Bytes,
    /// The used percentage, as `df` rounds it.
    pub(crate) used: u8,
}

/// Asks `df` about the disk under a folder.
///
/// # Errors
/// Why it is not known.
pub(crate) fn space(machine: &dyn Machine, folder: &str) -> Result<Space, String> {
    let output = machine
        .run("df", &["-Pk", folder], QUICK)
        .map_err(|error| error.to_string())?;
    parse_df(&output.stdout).ok_or_else(|| format!("cannot read the disk of {folder}"))
}

/// Read from the right: a disk name can hold spaces.
fn parse_df(text: &str) -> Option<Space> {
    let words: Vec<&str> = text.lines().nth(1)?.split_whitespace().collect();
    let percent = words.iter().position(|word| {
        word.strip_suffix('%')
            .is_some_and(|n| n.parse::<u8>().is_ok())
    })?;
    let used = words.get(percent)?.strip_suffix('%')?.parse().ok()?;
    let blocks = |back: usize| -> Option<Bytes> {
        let blocks: u64 = words.get(percent.checked_sub(back)?)?.parse().ok()?;
        Some(Bytes(blocks.checked_mul(1024)?))
    };
    Some(Space {
        total: blocks(3)?,
        free: blocks(1)?,
        used,
    })
}

/// Runs a command of the product; it is good when it succeeds.
pub fn command(machine: &dyn Machine, settings: &Settings, label: &str, line: &str) -> Finding {
    // The label can be the command itself, and a command can hold the value of a setting.
    let label = settings.hide(label);
    match machine.run("sh", &["-c", line], COMMAND) {
        Ok(output) if output.success => Finding::new(label, Outcome::Ok, "succeeded"),
        Ok(output) => {
            let message = if output.stderr.trim().is_empty() {
                &output.stdout
            } else {
                &output.stderr
            };
            Finding::new(
                label,
                Outcome::Fail,
                format!("failed: {}", message_of(settings, message)),
            )
        }
        Err(error) => Finding::new(label, Outcome::Fail, error.to_string()),
    }
}

/// An address as it may be shown: without a login and without what follows `?`, which can hold a token.
fn shown_address(url: &str) -> String {
    let (place, query) = url
        .split_once('?')
        .map_or((url, ""), |(place, _)| (place, "?[hidden]"));
    let (scheme, rest) = place.split_once("://").unwrap_or(("", place));
    let (host, path) = rest.split_at(rest.find(['/', '#']).unwrap_or(rest.len()));
    match host.rsplit_once('@') {
        Some((_, host)) => format!("{scheme}://[hidden]@{host}{path}{query}"),
        None => format!("{place}{query}"),
    }
}

/// What `curl` says about an address, without the parts that [`shown_address`] leaves out.
fn said_of_address(settings: &Settings, url: &str, said: &str) -> String {
    let (place, query) = url.split_once('?').unwrap_or((url, ""));
    let rest = place.split_once("://").map_or(place, |(_, rest)| rest);
    let host = rest.split('/').next().unwrap_or(rest);
    let login = host.rsplit_once('@').map_or("", |(login, _)| login);
    let password = login.split_once(':').map_or("", |(_, password)| password);
    let said = [login, password, query]
        .iter()
        .filter(|part| !part.is_empty())
        .fold(said.replace(url, &shown_address(url)), |said, part| {
            said.replace(part, "[hidden]")
        });
    message_of(settings, &said)
}

/// Asks a web address; it is good when the answer is a success code.
pub fn address(machine: &dyn Machine, settings: &Settings, url: &str) -> Finding {
    let args = [
        "--silent",
        "--show-error",
        "--output",
        "/dev/null",
        "--max-time",
        "10",
        "--proto",
        "=http,https",
        "--write-out",
        "%{http_code}",
        "--url",
        url,
    ];
    let label = "address";
    let shown = shown_address(url);
    match machine.run("curl", &args, QUICK) {
        Ok(output) if output.success && output.stdout.starts_with('2') => Finding::new(
            label,
            Outcome::Ok,
            format!("{shown} answers {}", output.stdout),
        ),
        Ok(output) if output.success => Finding::new(
            label,
            Outcome::Fail,
            format!("{shown} answers {}", output.stdout),
        ),
        Ok(output) => Finding::new(
            label,
            Outcome::Fail,
            format!(
                "{shown} does not answer: {}",
                said_of_address(settings, url, &output.stderr)
            ),
        ),
        Err(error @ crate::machine::RunError::Missing(_)) => {
            Finding::new(label, Outcome::Unknown, error.to_string())
        }
        Err(error) => Finding::new(label, Outcome::Fail, error.to_string()),
    }
}

/// How long the certificate of a web address is still valid. Two weeks leave time to repair a renewal
/// that stopped working.
pub fn certificate(machine: &dyn Machine, address: &str) -> Finding {
    certificate_at(machine, address, None)
}

/// The same, asking where `resolve` says (`name:port:address`) instead of where DNS does.
pub(crate) fn certificate_at(
    machine: &dyn Machine,
    address: &str,
    resolve: Option<&str>,
) -> Finding {
    const LABEL: &str = "certificate";
    const LEAST: Duration = Duration::from_hours(14 * 24);
    if !address.starts_with("https://") {
        return Finding::new(
            LABEL,
            Outcome::Unknown,
            "the address does not start with https://",
        );
    }
    // `--disable` must be first: no .curlrc may turn on redirects or a proxy.
    let mut args = vec![
        "--disable",
        "--silent",
        "--verbose",
        "--head",
        "--output",
        "/dev/null",
        "--max-time",
        "10",
        "--proto",
        "=https",
    ];
    if let Some(resolve) = resolve {
        args.extend(["--noproxy", "*", "--resolve", resolve]);
    }
    args.extend(["--url", address]);
    let output = match machine.run("curl", &args, QUICK) {
        Ok(output) => output,
        Err(error) => return Finding::new(LABEL, Outcome::Unknown, error.to_string()),
    };
    let end = output
        .stderr
        .lines()
        .find_map(|line| line.split_once("expire date:"))
        .and_then(|(_, text)| crate::time::from_words(text));
    match end {
        // An address that does not answer is a problem of its own; this one is about the date.
        None if output.stderr.contains("certificate has expired") => {
            Finding::new(LABEL, Outcome::Fail, "has expired")
        }
        None => Finding::new(LABEL, Outcome::Unknown, "its end date could not be read"),
        Some(end) => match end.checked_sub(machine.now()).map(Duration::from_secs) {
            None => Finding::new(LABEL, Outcome::Fail, "has expired"),
            Some(left) => Finding::new(
                LABEL,
                if left < LEAST {
                    Outcome::Fail
                } else {
                    Outcome::Ok
                },
                format!("valid for {} more", crate::units::Length(left)),
            ),
        },
    }
}

/// The last lines of a message of another program, on one line, without values of settings and
/// without the codes that change colours or move the cursor.
#[must_use]
pub fn message_of(settings: &Settings, text: &str) -> String {
    let clean = clean(settings, text);
    let lines: Vec<&str> = clean
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let last = lines
        .iter()
        .skip(lines.len().saturating_sub(3))
        .copied()
        .collect::<Vec<_>>();
    let line = last.join(" | ");
    let length = line.chars().count();
    if length > LONGEST_MESSAGE {
        let end: String = line.chars().skip(length - LONGEST_MESSAGE).collect();
        format!("…{end}")
    } else {
        line
    }
}

/// A text of another program, without values of settings and without codes for the terminal.
#[must_use]
pub fn clean(settings: &Settings, text: &str) -> String {
    settings.hide(&without_escapes(text))
}

fn without_escapes(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.next() == Some('[') {
                // The sequence ends at its first letter.
                chars.by_ref().find(char::is_ascii_alphabetic);
            }
        } else if c == '\n' || !c.is_control() {
            clean.push(c);
        }
    }
    clean
}

/// Reads the env file of the stack. Without one named it is the `.env` beside the Compose file, which
/// Compose reads by itself; that one may be missing.
///
/// # Errors
/// Why the file cannot be read.
pub fn settings(stack: &Stack, machine: &dyn Machine) -> Result<Settings, String> {
    let mut settings =
        read_settings(stack, machine)?.with_version_in(stack.settings.version_setting.as_deref());
    if let Some(watch) = &stack.settings.watch {
        let webhook = watch.webhook.as_ref();
        let email = watch.email.as_ref();
        let telegram = watch.telegram.as_ref();
        settings.hide_named(
            [
                webhook.map(|webhook| webhook.url_setting.as_str()),
                webhook.map(|webhook| webhook.secret_setting.as_str()),
                email.and_then(|email| email.password_setting.as_deref()),
                telegram.map(|telegram| telegram.token_setting.as_str()),
            ]
            .into_iter()
            .flatten(),
        );
    }
    Ok(settings)
}

fn read_settings(stack: &Stack, machine: &dyn Machine) -> Result<Settings, String> {
    let Some(path) = &stack.settings.env_file else {
        let path = stack
            .path(&stack.settings.compose_file)
            .with_file_name(".env");
        return match machine.read(&path) {
            Ok(text) => Ok(Settings::parse(&text)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Settings::default()),
            Err(error) => Err(format!("cannot read {}: {error}", path.display())),
        };
    };
    machine
        .read(&stack.path(path))
        .map(|text| Settings::parse(&text))
        .map_err(|error| format!("cannot read {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_disk_also_when_its_name_has_spaces() {
        let text = "Filesystem 1024-blocks Used Available Capacity Mounted on\n//nas/my share 1000 410 590 41% /mnt/my disk\n";
        let space = parse_df(text).unwrap();
        assert_eq!((space.free, space.used), (Bytes(604_160), 41));
        assert_eq!(space.total, Bytes(1_024_000));
        assert_eq!(parse_df("df: no such file\n"), None);
    }

    #[test]
    fn a_message_is_short_clean_and_without_values() {
        let settings = Settings::parse("KEY=hunter2222");
        let text = "one\ntwo\n\u{1b}[31mthree hunter2222\u{1b}[0m\n\nfour\u{7}\n";
        assert_eq!(message_of(&settings, text), "two | three [hidden] | four");
        assert!(message_of(&settings, &"x".repeat(1_000)).chars().count() <= LONGEST_MESSAGE + 1);
    }

    #[test]
    fn a_certificate_is_asked_for_without_the_curlrc_of_the_person() {
        use crate::machine::{Output, RunError};
        use std::path::Path;

        struct First(std::cell::RefCell<Vec<String>>);
        impl Machine for First {
            fn run(&self, _: &str, args: &[&str], _: Duration) -> Result<Output, RunError> {
                self.0
                    .borrow_mut()
                    .extend(args.first().map(ToString::to_string));
                Err(RunError::Missing("curl".to_owned()))
            }
            fn feed(&self, _: &str, _: &[&str], _: &str, _: Duration) -> Result<Output, RunError> {
                unreachable!()
            }
            fn step(
                &self,
                _: &str,
                _: &[(&str, &str)],
                _: &mut dyn FnMut(&str),
            ) -> Result<bool, RunError> {
                unreachable!()
            }
            fn read(&self, _: &Path) -> std::io::Result<String> {
                unreachable!()
            }
            fn create(&self, _: &Path, _: &str) -> std::io::Result<()> {
                unreachable!()
            }
            fn replace(&self, _: &Path, _: &str) -> std::io::Result<()> {
                unreachable!()
            }
            fn list(&self, _: &Path) -> std::io::Result<Vec<String>> {
                unreachable!()
            }
            fn append(&self, _: &Path, _: &str) -> std::io::Result<()> {
                unreachable!()
            }
            fn has_variable(&self, _: &str) -> bool {
                false
            }
            fn locked(&self, _: &Path) -> bool {
                false
            }
            fn wait(&self, _: Duration) {}
            fn exists(&self, _: &Path) -> bool {
                false
            }
            fn port_in_use(&self, _: &str, _: u16) -> bool {
                false
            }
            fn now(&self) -> u64 {
                0
            }
        }
        let machine = First(std::cell::RefCell::default());
        certificate(&machine, "https://shop.example.com/");
        assert_eq!(*machine.0.borrow(), ["--disable"]);
    }
}
