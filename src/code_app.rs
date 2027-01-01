//! What an app from code tells Orcargo about itself, and the files that follow from it.
//!
//! The settings file of the app holds these answers in one line of comment, and the rest of it and the Compose file
//! are made from them. So they are read back only from files that are exactly what was made: a file that somebody
//! changed by hand is never written over.

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::apps::Draft;
use crate::catalogue::{restore_of_update, BACKUP};
use crate::code_file::Runtime;
use crate::config::UpdateConfig;
use crate::machine::Machine;
use crate::probe::message_of;
use crate::settings::Settings;
use crate::version::Version;

/// The settings of the app's env file with the name of its image and the version that runs.
pub(crate) const NAME: &str = "APP_IMAGE";
/// The setting that names the version of an app built from code.
pub(crate) const VERSION: &str = "APP_VERSION";
const START: &str = "docker compose up -d app";
/// Shown in every update, before anything changes.
const NO_BACKUP: &str = "echo 'Orcargo makes no backup of this app: it was not told where the app keeps its data (orcargo build --data). What the app keeps inside its container is gone with every new version.'";
/// Stops an update to a version that was never built here, while the one before still runs.
const THERE: &str = "docker image inspect \"$(docker compose config --images app)\" > /dev/null";
/// Ends a command before a start, or a backup, that went on alone after its Orcargo was killed: it could still write
/// into the data. By the folder of the app and not by its project, a name that the shell can set to another stack's.
const LEFTOVERS: &str = r#"set -eu
old="$(docker ps -q --filter "label=com.docker.compose.project.working_dir=$PWD" --filter label=com.docker.compose.oneoff=True)"
if [ -n "$old" ]; then docker rm -f $old; fi"#;
/// Gets what asks for the health page while nothing has changed yet: without it a good version would look bad.
const ASKER: &str =
    "docker image inspect busybox:1.37 > /dev/null 2>&1 || docker pull busybox:1.37";
/// How the line in the settings file starts that holds the answers.
const MARK: &str = "    # Made by Orcargo from: ";
/// The folders of the system in a container. Data over one of them would hide what every program there needs.
const SYSTEM: [&str; 14] = [
    "bin", "boot", "dev", "etc", "lib", "lib32", "lib64", "libx32", "proc", "run", "sbin", "sys",
    "usr", "var",
];

/// Why an answer cannot be used.
#[derive(Debug, Error)]
pub enum EntryError {
    /// The folder.
    #[error("give the data folder as a full path in the container, such as `/data`, of letters, digits, `.`, `_` and `-`, and not a folder of the system")]
    Data,
    /// The command.
    #[error("give the command before a start on one line, of at most 1000 characters")]
    Before,
    /// The page.
    #[error("give the health page as its port and path, such as `3000/health`, with letters, digits, `.`, `_`, `~`, `-` and `/` in the path")]
    Health,
    /// The files are not what Orcargo made.
    #[error("the {0} of this app was changed by hand, so Orcargo does not write over it; make the change there yourself")]
    ByHand(&'static str),
    /// Somebody else was faster.
    #[error("what this app says about itself was changed meanwhile, so nothing of it was written over; look at it again")]
    Meanwhile,
}

/// The folder in the container where the app keeps its data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DataFolder(String);

/// The command that prepares the data for a version, before that version starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Before(String);

/// The page that answers with a success code while the app works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HealthPage {
    port: u16,
    /// Without the `/` it starts with.
    path: String,
}

fn plain(text: &str, more: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii_alphanumeric() || more.contains(c))
}

impl TryFrom<String> for DataFolder {
    type Error = EntryError;

    fn try_from(text: String) -> Result<Self, EntryError> {
        let parts: Vec<&str> = text
            .strip_prefix('/')
            .ok_or(EntryError::Data)?
            .split('/')
            .collect();
        let good = text.len() <= 200
            && parts.iter().all(|part| {
                !part.is_empty() && *part != "." && *part != ".." && plain(part, "._-")
            });
        // `/var` itself is the system's, and `/var/lib/app` is where many apps keep their data.
        let system = match parts.as_slice() {
            ["var", _, ..] => false,
            [first, ..] => SYSTEM.contains(first),
            [] => true,
        };
        (good && !system)
            .then_some(Self(text))
            .ok_or(EntryError::Data)
    }
}

impl From<DataFolder> for String {
    fn from(folder: DataFolder) -> Self {
        folder.0
    }
}

impl DataFolder {
    /// The path in the container.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// An error when this image has its code there. A volume over it would keep the code of the first version, and
    /// every later one would only seem to start.
    pub(crate) fn is_not_the_code_of(
        &self,
        machine: &dyn Machine,
        image: &str,
    ) -> Result<(), String> {
        let args = [
            "image",
            "inspect",
            "--format",
            "{{.Config.WorkingDir}}",
            image,
        ];
        let said = machine
            .run("docker", &args, Duration::from_secs(30))
            .map_err(|error| error.to_string())?;
        if !said.success {
            return Err(format!(
                "cannot see where the image has its code: {}",
                message_of(&Settings::parse(""), &said.stderr)
            ));
        }
        if Path::new(said.stdout.trim()).starts_with(&self.0) {
            return Err(format!(
                "the data folder {} is where the code is (WORKDIR in the Dockerfile), so a new version would never \
                 change there; give a folder that holds only data",
                self.0
            ));
        }
        Ok(())
    }
}

impl TryFrom<String> for Before {
    type Error = EntryError;

    fn try_from(text: String) -> Result<Self, EntryError> {
        let good = !text.trim().is_empty()
            && text.chars().count() <= 1000
            && !text
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}'));
        good.then_some(Self(text)).ok_or(EntryError::Before)
    }
}

impl From<Before> for String {
    fn from(command: Before) -> Self {
        command.0
    }
}

impl Before {
    /// The validated shell command.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// Runs it with the shell of the new image, beside the app and with its data and variables.
    fn line(&self) -> String {
        format!(
            "docker compose --progress quiet run --rm -T --no-deps --entrypoint sh app -c '{}'",
            self.0.replace('\'', r"'\''")
        )
    }
}

impl TryFrom<String> for HealthPage {
    type Error = EntryError;

    fn try_from(text: String) -> Result<Self, EntryError> {
        let (port, path) = text.split_once('/').unwrap_or((&text, ""));
        let digits = !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit());
        let port = port.parse().ok().filter(|port| digits && *port != 0);
        match port {
            Some(port) if path.len() <= 200 && plain(path, "._~-/") => Ok(Self {
                port,
                path: path.to_owned(),
            }),
            _ => Err(EntryError::Health),
        }
    }
}

impl From<HealthPage> for String {
    fn from(page: HealthPage) -> Self {
        format!("{}/{}", page.port, page.path)
    }
}

impl HealthPage {
    /// The port that serves this page.
    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// The path with its first slash.
    pub(crate) fn path(&self) -> String {
        format!("/{}", self.path)
    }

    /// Asks for the page from inside the network of the app's container, on the address that the gateway uses too,
    /// so an app that listens for itself only is found. The image of the app needs no program for this.
    pub(crate) fn line(&self) -> String {
        let Self { port, path } = self;
        format!(
            "set -eu\napp=\"$(docker compose ps -q app)\"\nif [ -z \"$app\" ]; then echo 'the app does not run'; exit 1; fi\n\
             docker run --rm --network \"container:$app\" --log-driver none --memory 64m --read-only --cap-drop ALL --user 65534:65534 busybox:1.37 \
             sh -c 'wget -q -T 5 -O /dev/null --header \"Host: localhost:{port}\" \"http://$(hostname -i | cut -d \" \" -f 1):{port}/{path}\"'"
        )
    }
}

/// Steps for an install or update of an app from code.
pub(crate) struct Steps {
    pub(crate) install: Vec<String>,
    pub(crate) update: UpdateConfig,
}

/// What the owner of an app from code said about it. Each answer can be missing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entries {
    /// Where it keeps its data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<DataFolder>,
    /// What runs before a version starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Before>,
    /// Which page says that it works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<HealthPage>,
}

impl Entries {
    /// The files of a new app with this image.
    pub(crate) fn draft(&self, image: &str, version: &Version) -> Draft {
        Draft {
            compose: self.compose(),
            env: format!("{NAME}={image}\n{VERSION}={version}\n"),
            settings: self.settings(),
        }
    }

    /// The Compose file. An image that is not here was never sent anywhere, so asking a registry for it would only
    /// find another one.
    pub(crate) fn compose(&self) -> String {
        let app = format!(
            "services:\n  app:\n    image: \"${{{NAME}:?}}:${{{VERSION}:?}}\"\n    pull_policy: never\n    restart: unless-stopped\n    env_file: .env\n"
        );
        self.data.as_ref().map_or_else(
            || app.clone(),
            |DataFolder(path)| {
                format!(
                    "{app}    volumes: [\"data:{path}\"]\n  snapshot:\n    image: busybox:1.37\n    profiles: [backup]\n    network_mode: none\n    volumes: [\"data:/data\"]\nvolumes:\n  data: {{}}\n"
                )
            },
        )
    }

    /// Steps for the version being started, with each answer from code taking precedence.
    pub(crate) fn steps(&self, code: &Runtime) -> Steps {
        let before: Vec<String> = code
            .before
            .as_ref()
            .or(self.before.as_ref())
            .into_iter()
            .map(Before::line)
            .collect();
        let backup = if self.data.is_some() {
            BACKUP
        } else {
            NO_BACKUP
        };
        let mut first = vec![THERE.to_owned(), LEFTOVERS.to_owned()];
        if code.health.is_some() || self.health.is_some() {
            first.push(ASKER.to_owned());
        }
        let mut before_migrate = first.clone();
        before_migrate.push(backup.to_owned());
        let after_migrate = vec![START.to_owned()];
        let install = [first, before.clone(), after_migrate.clone()].concat();
        Steps {
            install,
            update: UpdateConfig {
                before_migrate,
                migrate: before,
                after_migrate,
            },
        }
    }

    /// What stands in the settings file after the names of the files.
    pub(crate) fn settings(&self) -> String {
        let steps = self.steps(&Runtime::default());
        let restore = self.data.as_ref().map_or_else(String::new, |_| {
            format!(
                "      restore_database: {}\n    backup:\n      command: {}\n      last_backup_command: cat backups/latest\n      max_age: 7d\n",
                serde_json::json!([LEFTOVERS, &restore_of_update()]),
                serde_json::json!(BACKUP),
            )
        });
        let health = self.health.as_ref().map_or_else(String::new, |page| {
            format!(
                "    health:\n      command: {}\n",
                serde_json::json!(page.line())
            )
        });
        let answers = if *self == Self::default() {
            String::new()
        } else {
            format!("{MARK}{}\n", serde_json::json!(self))
        };
        format!(
            "    version_setting: {VERSION}\n    install: {}\n    update:\n      before_migrate: {}\n      migrate: {}\n      after_migrate: {}\n    rollback:\n      automatic: true\n      start: {}\n{restore}{health}{answers}",
            serde_json::json!(steps.install),
            serde_json::json!(steps.update.before_migrate),
            serde_json::json!(steps.update.migrate),
            serde_json::json!(steps.update.after_migrate),
            serde_json::json!([LEFTOVERS, START]),
        )
    }

    /// Reads the answers back from the files of an app.
    ///
    /// # Errors
    /// When a file is not what Orcargo makes from them.
    pub(crate) fn read(compose: &str, settings: &str) -> Result<Self, EntryError> {
        const SETTINGS: EntryError = EntryError::ByHand("settings file");
        let entries = match settings
            .lines()
            .last()
            .and_then(|line| line.strip_prefix(MARK))
        {
            Some(json) => serde_json::from_str(json).map_err(|_| SETTINGS)?,
            None => Self::default(),
        };
        if !settings.ends_with(&entries.settings()) {
            return Err(SETTINGS);
        }
        if compose != entries.compose() {
            return Err(EntryError::ByHand("Compose file"));
        }
        Ok(entries)
    }

    /// The settings file with these answers in the place of the ones it has.
    pub(crate) fn put_into(&self, settings: &str, now: &Self) -> Result<String, EntryError> {
        let head = settings
            .strip_suffix(&now.settings())
            .ok_or(EntryError::ByHand("settings file"))?;
        Ok(format!("{head}{}", self.settings()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(data: &str, before: &str, health: &str) -> Entries {
        Entries {
            data: Some(data.to_owned().try_into().unwrap()),
            before: Some(before.to_owned().try_into().unwrap()),
            health: Some(health.to_owned().try_into().unwrap()),
        }
    }

    #[test]
    fn only_a_folder_for_data_is_taken() {
        for good in [
            "/data",
            "/app/data",
            "/var/lib/my-app_2",
            "/home/node/.store",
        ] {
            assert!(DataFolder::try_from(good.to_owned()).is_ok(), "{good}");
        }
        for bad in [
            "",
            "/",
            "data",
            "/data/",
            "//data",
            "/a/../etc",
            "/./a",
            "/etc",
            "/usr/share",
            "/var",
            "/proc/1",
            "/a b",
            "/a:ro",
            "/a\"b",
            "/a\nb",
            "/$HOME",
            "/a'b",
            "/é",
        ] {
            assert!(DataFolder::try_from(bad.to_owned()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_health_page_is_a_port_and_a_plain_path() {
        for (text, kept) in [
            ("3000/health", "3000/health"),
            ("80", "80/"),
            ("8080/", "8080/"),
            ("8080/a/b.c~d_e-f", "8080/a/b.c~d_e-f"),
        ] {
            let page = HealthPage::try_from(text.to_owned()).unwrap();
            assert_eq!(String::from(page), kept);
        }
        for bad in [
            "",
            "/health",
            "0/health",
            "70000/x",
            "+80/x",
            "http://a/x",
            "80/a b",
            "80/'",
            "80/\"",
            "80/$(id)",
            "80/`id`",
            "80/a?b=c",
            "80/a\n",
        ] {
            assert!(HealthPage::try_from(bad.to_owned()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_command_reaches_the_shell_of_the_image_as_it_was_written() {
        for bad in ["", "  ", "a\nb", "a\u{0}b", "a\u{2028}b"] {
            assert!(Before::try_from(bad.to_owned()).is_err(), "{bad:?}");
        }
        assert!(Before::try_from("x".repeat(1001)).is_err());
        let hard = r#"echo 'it'"'"'s' "$HOME" \ `x` $(y) ; # : {a} é"#;
        let line = Before::try_from(hard.to_owned()).unwrap().line();
        // A pretend `docker` prints its last argument.
        let script = format!("docker() {{ for last; do :; done; printf %s \"$last\"; }}\n{line}");
        let output = std::process::Command::new("sh")
            .args(["-c", &script])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(output.stdout).unwrap(), hard);
    }

    #[test]
    fn the_answers_are_read_back_only_from_files_that_nobody_changed() {
        let head = "version: 1\nname: 'blog'\nenvironments:\n  default:\n    compose_file: compose.yaml\n    env_file: .env\n";
        let all = [
            Entries::default(),
            entries(
                "/data",
                r#"./migrate --to 'new' "$X" # { [ é"#,
                "3000/health",
            ),
            Entries {
                data: None,
                ..entries("/data", "./migrate", "80")
            },
        ];
        for entries in &all {
            let settings = format!("{head}{}", entries.settings());
            let compose = entries.compose();
            assert_eq!(Entries::read(&compose, &settings).unwrap(), *entries);
            crate::config::parse(&settings, "orcargo.yaml".as_ref()).unwrap();
            assert!(Entries::read(&format!("{compose}# mine\n"), &settings).is_err());
            assert!(Entries::read(&compose, &format!("{settings}    confirm: false\n")).is_err());
            let changed = settings.replace("docker compose up -d app", "true");
            assert!(Entries::read(&compose, &changed).is_err());
            for other in &all {
                let new = other.put_into(&settings, entries).unwrap();
                assert_eq!(Entries::read(&other.compose(), &new).unwrap(), *other);
            }
        }
        // A person put something of their own before what Orcargo made: it stays.
        let own = format!("{head}    confirm: false\n{}", all[1].settings());
        let new = all[0].put_into(&own, &all[1]).unwrap();
        assert!(new.contains("    confirm: false\n"));
    }

    #[test]
    fn generated_files_match_the_previous_format_byte_for_byte() {
        let old = include_str!("../tests/fixtures/code-app.yaml");
        let start = old.find("    version_setting:").unwrap();
        let entries = Entries {
            data: None,
            before: Some("./owner-migrate".to_owned().try_into().unwrap()),
            health: Some("80/owner".to_owned().try_into().unwrap()),
        };
        let draft = entries.draft("orcargo-code/abc", &"3".parse().unwrap());
        assert_eq!(draft.settings.as_bytes(), &old.as_bytes()[start..]);
        assert_eq!(draft.compose.as_bytes(), b"services:\n  app:\n    image: \"${APP_IMAGE:?}:${APP_VERSION:?}\"\n    pull_policy: never\n    restart: unless-stopped\n    env_file: .env\n");
        assert_eq!(
            draft.env.as_bytes(),
            b"APP_IMAGE=orcargo-code/abc\nAPP_VERSION=3\n"
        );
        assert_eq!(Entries::read(&draft.compose, old).unwrap(), entries);
    }

    #[test]
    fn code_answers_override_owner_answers_independently() {
        let owner = entries("/data", "./owner-migrate", "80/owner");
        let only_before = Runtime::from_label(r#"{"before":"./code-migrate"}"#).unwrap();
        let steps = owner.steps(&only_before);
        assert_eq!(
            steps.update.migrate,
            [only_before.before.as_ref().unwrap().line()]
        );
        assert!(steps.install.iter().any(|step| step == ASKER));
        let only_health = Runtime::from_label(r#"{"port":3000,"health":"3000/ready"}"#).unwrap();
        let steps = owner.steps(&only_health);
        assert_eq!(
            steps.update.migrate,
            [owner.before.as_ref().unwrap().line()]
        );
        assert!(Entries::default()
            .steps(&only_health)
            .update
            .before_migrate
            .iter()
            .any(|step| step == ASKER));
    }

    #[test]
    fn the_backup_is_the_one_whose_archives_orcargo_knows() {
        let settings = entries("/data", "x", "80").settings();
        assert!(settings.contains(&serde_json::json!(BACKUP).to_string()));
        assert!(!Entries::default()
            .settings()
            .contains("last_backup_command"));
    }
}
