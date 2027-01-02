//! The settings file, `orcargo.yaml`.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use std::num::NonZeroU16;

use serde::Deserialize;
use thiserror::Error;

use crate::gateway::name::Name;
use crate::gateway::plan::PER_STACK;
use crate::rules::{InForce, ReleaseRules};
use crate::schedule::Times;
use crate::units::{Bytes, Length};

/// The name of the settings file.
pub const FILE_NAME: &str = "orcargo.yaml";

/// The JSON schema of the settings file, for editors. A test keeps it the same as the types below.
pub const SCHEMA: &str = include_str!("../schema/orcargo.schema.json");

/// Why the settings file cannot be used.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// No settings file here or in a parent folder.
    #[error("no {FILE_NAME} in {0}, in its deployment folder, or in a folder above it")]
    NotFound(PathBuf),
    /// The file exists but cannot be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
    /// The file is not valid.
    #[error("{path} is not valid: {source}")]
    Parse {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        source: Box<serde_saphyr::Error>,
    },
    /// The file was written for another version of this tool.
    #[error("{path} says version {found}; this orcargo reads version 1")]
    Version {
        /// The file.
        path: PathBuf,
        /// The version it names.
        found: u32,
    },
    /// The health address is not a web address.
    #[error("the health address of `{0}` must start with http:// or https://")]
    HealthUrl(String),
    /// The settings to update an environment are not complete.
    #[error("`{environment}` cannot be updated: {reason}")]
    Update {
        /// The environment.
        environment: String,
        /// What is missing.
        reason: &'static str,
    },
    /// The folder on the server is not a full path.
    #[error("the server folder of `{0}` must be a full path, such as /srv/shop")]
    ServerFolder(String),
    /// The rules of a release name no version, so nothing could ever pass.
    #[error("`release.versions` of `{0}` must name at least one form of a version, such as *.*.*")]
    ReleaseVersions(String),
    /// The settings to watch an environment are not complete.
    #[error("`{environment}` cannot be watched: {reason}")]
    Watch {
        /// The environment.
        environment: String,
        /// What is wrong.
        reason: &'static str,
    },
    /// The settings of backups by themselves are not complete.
    #[error("`{environment}` cannot be backed up by itself: {reason}")]
    Schedule {
        /// The environment.
        environment: String,
        /// What is missing.
        reason: &'static str,
    },
    /// The settings that put a backup back are not complete.
    #[error("the backups of `{environment}` cannot be put back: {reason}")]
    Restore {
        /// The environment.
        environment: String,
        /// What is missing.
        reason: &'static str,
    },
    /// The settings of the copies cannot be right.
    #[error("the backups of `{environment}` cannot be copied: {reason}")]
    Copy {
        /// The environment.
        environment: String,
        /// What is wrong.
        reason: &'static str,
    },
    /// The settings of a restore drill are not complete.
    #[error("no restore drill can be made for `{environment}`: {reason}")]
    Drill {
        /// The environment.
        environment: String,
        /// What is missing.
        reason: &'static str,
    },
    /// The addresses of an environment are not right.
    #[error("the routes of `{environment}` are not right: {reason}")]
    Routes {
        /// The environment.
        environment: String,
        /// What is wrong.
        reason: String,
    },
    /// The environment asked for is not in the file.
    #[error("there is no environment `{asked}`; the file has: {known}")]
    UnknownEnvironment {
        /// The name asked for.
        asked: String,
        /// The names in the file.
        known: String,
    },
    /// Several environments and none was chosen.
    #[error("choose an environment with --env: {0}")]
    ChooseEnvironment(String),
}

/// The settings file as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    version: u32,
    /// The name of the stack, shown in reports.
    pub name: String,
    environments: BTreeMap<String, Environment>,
}

impl Config {
    /// Every environment of the file with its name, in the order of the names.
    pub fn environments(&self) -> impl Iterator<Item = (&str, &Environment)> {
        self.environments
            .iter()
            .map(|(name, environment)| (name.as_str(), environment))
    }
}

/// One place the stack runs, such as `dev` or `production`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    /// The Compose file, relative to the settings file.
    pub compose_file: PathBuf,
    /// The file with the settings of the stack. Without it, Compose reads `.env` by itself.
    pub env_file: Option<PathBuf>,
    /// Services that do their work and stop, so a stopped one is not a problem.
    #[serde(default)]
    pub finishes: Vec<String>,
    /// What `check` looks at besides the basics.
    #[serde(default)]
    pub check: CheckConfig,
    /// How to ask the application itself whether it is healthy.
    #[serde(default)]
    pub health: HealthConfig,
    /// How to learn when the last backup was made.
    pub backup: Option<BackupConfig>,
    /// The setting in the env file that holds the version, or an image with its version.
    pub version_setting: Option<String>,
    /// Whether to ask before every change.
    #[serde(default = "yes")]
    pub confirm: bool,
    /// The steps of an update.
    pub update: Option<UpdateConfig>,
    /// The steps of going back.
    #[serde(default)]
    pub rollback: RollbackConfig,
    /// How to watch, and whom to tell.
    pub watch: Option<WatchConfig>,
    /// The steps of the first start on a new server.
    #[serde(default)]
    pub install: Vec<String>,
    /// Where `deploy` finds the server.
    pub server: Option<ServerConfig>,
    /// The names under which visitors reach services of the stack, through the gateway.
    #[serde(default)]
    pub routes: Vec<Route>,
    /// What a release must be like to change this environment.
    pub release: Option<ReleaseRules>,
}

/// One name under which visitors reach a service.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    /// The name, such as `shop.example.com` or `shop.localhost`.
    pub name: Name,
    /// The service of the Compose file.
    pub service: String,
    /// The port inside its containers; it need not be published.
    pub port: NonZeroU16,
}

/// Where `deploy` finds the server.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// What `ssh` takes: `user@host`, or a name from `~/.ssh/config`.
    pub address: Option<String>,
    /// The folder on the server that gets the files of the folder this settings file is in.
    pub folder: String,
    /// What stands before the version in a git tag, such as `v`.
    #[serde(default)]
    pub tag_prefix: String,
}

/// How to watch, and whom to tell.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchConfig {
    /// The time between two looks.
    #[serde(default = "one_minute")]
    pub every: Length,
    /// Tell when a change ends.
    #[serde(default = "yes")]
    pub changes: bool,
    /// The address and signing secret of the alert receiver.
    pub webhook: Option<AlertWebhookConfig>,
    /// The server and addresses used for alert mail.
    pub email: Option<EmailConfig>,
    /// The chat that gets the alerts.
    pub telegram: Option<TelegramConfig>,
    /// Opt-in reporting of error records from named Compose services.
    pub logs: Option<LogWatchConfig>,
}

/// Env setting names for signed webhook alerts.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertWebhookConfig {
    /// The setting holding the receiver URL.
    pub url_setting: String,
    /// The setting holding the signing secret.
    pub secret_setting: String,
}

/// Env setting names for SMTP alerts.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmailConfig {
    /// The setting holding the server URL.
    pub server_setting: String,
    /// The setting holding the sender address.
    pub from_setting: String,
    /// The setting holding the comma-separated recipient addresses.
    pub to_setting: String,
    /// The setting holding the login name, when authentication is required.
    pub user_setting: Option<String>,
    /// The setting holding the login password, when authentication is required.
    pub password_setting: Option<String>,
}

/// Which services to read and what to send from their logs.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogWatchConfig {
    /// Compose service names whose Docker logs may be read.
    pub services: Vec<String>,
    /// Include one short, sanitized example message per batch.
    #[serde(default)]
    pub include_excerpt: bool,
    /// An optional second destination for log events.
    pub webhook: Option<LogWebhookConfig>,
}

/// Where the URL and authentication for the log webhook are kept.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogWebhookConfig {
    /// The env setting holding the receiver URL.
    pub url_setting: String,
    /// The env setting holding the receiver's bearer token.
    pub token_setting: String,
}

/// Which settings in the env file hold the bot and the chat. The values themselves do not belong in
/// the settings file, which is often in a repository.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelegramConfig {
    /// The name of the setting with the token of the bot.
    pub token_setting: String,
    /// The name of the setting with the number of the chat.
    pub chat_setting: String,
}

impl Environment {
    /// An environment that only names its files, as a file with nothing else set would.
    #[must_use]
    pub fn of(compose_file: PathBuf, env_file: Option<PathBuf>) -> Self {
        Self {
            compose_file,
            env_file,
            finishes: Vec::new(),
            check: CheckConfig::default(),
            health: HealthConfig::default(),
            backup: None,
            version_setting: None,
            confirm: yes(),
            update: None,
            rollback: RollbackConfig::default(),
            watch: None,
            install: Vec::new(),
            server: None,
            routes: Vec::new(),
            release: None,
        }
    }

    /// The rules that hold between settings, which reading the file alone does not check.
    ///
    /// # Errors
    /// The first rule that does not hold; `name` is the name of this environment.
    pub fn verify(&self, name: &str) -> Result<(), ConfigError> {
        let environment = || name.to_owned();
        if let Some(url) = &self.health.url {
            if !url.starts_with("http://") && !url.starts_with("https://") {
                return Err(ConfigError::HealthUrl(environment()));
            }
        }
        if self.update.is_some() || !self.install.is_empty() {
            let reason = if self.version_setting.is_none() {
                Some("`version_setting` is missing")
            } else if self.env_file.is_none() {
                Some("`env_file` is missing, and the version is kept there")
            } else {
                None
            };
            if let Some(reason) = reason {
                return Err(ConfigError::Update {
                    environment: environment(),
                    reason,
                });
            }
        }
        self.verify_backup(name)?;
        if let Some(server) = &self.server {
            if !server.folder.starts_with('/') || server.folder.trim_end_matches('/').is_empty() {
                return Err(ConfigError::ServerFolder(environment()));
            }
        }
        let empty = |rules: &ReleaseRules| rules.versions.is_empty();
        if self.release.as_ref().is_some_and(empty) {
            return Err(ConfigError::ReleaseVersions(environment()));
        }
        if self.routes.len() > PER_STACK {
            return Err(ConfigError::Routes {
                environment: environment(),
                reason: format!("a stack has at most {PER_STACK} names"),
            });
        }
        for (at, route) in self.routes.iter().enumerate() {
            let twice = self
                .routes
                .iter()
                .take(at)
                .any(|one| one.name == route.name);
            let reason = if route.service.is_empty() {
                Some(format!("`{}` names no service", route.name))
            } else if twice {
                Some(format!("`{}` is there twice", route.name))
            } else {
                None
            };
            if let Some(reason) = reason {
                return Err(ConfigError::Routes {
                    environment: environment(),
                    reason,
                });
            }
        }
        if let Some(watch) = &self.watch {
            let reason = if self.env_file.is_none() {
                Some("`env_file` is missing, and alert settings are kept there")
            } else if watch.every.0 < std::time::Duration::from_secs(10) {
                Some("`every` must be at least 10s")
            } else if watch.telegram.is_none()
                && watch.webhook.is_none()
                && watch.email.is_none()
                && watch
                    .logs
                    .as_ref()
                    .is_none_or(|logs| logs.webhook.is_none())
            {
                Some("set `telegram`, `webhook`, `email` or `logs.webhook`")
            } else if watch.email.as_ref().is_some_and(|email| {
                email.user_setting.is_some() != email.password_setting.is_some()
            }) {
                Some("set both `email.user_setting` and `email.password_setting`, or neither")
            } else if watch.logs.as_ref().is_some_and(|logs| {
                logs.services.is_empty() || logs.services.iter().any(String::is_empty)
            }) {
                Some("`logs.services` must name at least one Compose service")
            } else {
                None
            };
            if let Some(reason) = reason {
                return Err(ConfigError::Watch {
                    environment: environment(),
                    reason,
                });
            }
        }
        Ok(())
    }

    fn verify_backup(&self, name: &str) -> Result<(), ConfigError> {
        if self.rollback.automatic
            && !self.rollback.restore_database.is_empty()
            && self.backup.is_none()
        {
            return Err(ConfigError::Restore {
                environment: name.to_owned(),
                reason: "`backup` is missing, and with `rollback.automatic` only a backup that is known to be of that update goes back",
            });
        }
        if let Some(reason) = self.cannot_schedule() {
            return Err(ConfigError::Schedule {
                environment: name.to_owned(),
                reason,
            });
        }
        if let Some(reason) = self.cannot_put_back() {
            return Err(ConfigError::Restore {
                environment: name.to_owned(),
                reason,
            });
        }
        if let Some(reason) = self.cannot_copy() {
            return Err(ConfigError::Copy {
                environment: name.to_owned(),
                reason,
            });
        }
        if let Some(reason) = self.cannot_drill() {
            return Err(ConfigError::Drill {
                environment: name.to_owned(),
                reason,
            });
        }
        Ok(())
    }

    /// What is missing beside the times of backups; nothing when there are none.
    fn cannot_schedule(&self) -> Option<&'static str> {
        let backup = self
            .backup
            .as_ref()
            .filter(|backup| backup.schedule.is_some())?;
        let command = backup.command.as_deref().unwrap_or("");
        if command.trim().is_empty() {
            Some("`backup.command` is missing")
        } else if self.watch.is_none() {
            Some("`watch` is missing: what watches the stack makes the backups, and tells when one failed or was missed")
        } else {
            None
        }
    }

    /// What is missing beside the steps that put a backup back; nothing when there are none.
    fn cannot_put_back(&self) -> Option<&'static str> {
        let backup = self
            .backup
            .as_ref()
            .filter(|backup| !backup.restore.is_empty())?;
        let listed = backup.list_command.as_deref().unwrap_or("");
        if listed.trim().is_empty() {
            Some("`backup.list_command` is missing, so there is nothing to choose from")
        } else if self.version_setting.is_none() || self.env_file.is_none() {
            Some("`version_setting` or `env_file` is missing, and a backup is put back only while its version runs")
        } else {
            None
        }
    }

    /// What is wrong with the copies; nothing when none are set.
    fn cannot_copy(&self) -> Option<&'static str> {
        let copy = self.backup.as_ref()?.copy.as_ref()?;
        let named = |path: &Path| {
            path.components()
                .any(|part| matches!(part, Component::Normal(_)))
        };
        if !named(&copy.folder) {
            Some("`backup.copy.folder` must be a folder with nothing but backups in it, such as `backups`")
        } else if !named(&copy.env_file) {
            Some("`backup.copy.env_file` must name the file with the storage and its keys")
        } else if copy.env_file.starts_with(&copy.folder) {
            Some("`backup.copy.env_file` is inside `backup.copy.folder`, so the passphrase would go into the copies it opens")
        } else {
            None
        }
    }

    /// What is missing for a restore drill; nothing when none is set.
    fn cannot_drill(&self) -> Option<&'static str> {
        let backup = self.backup.as_ref()?;
        let drill = backup.drill.as_ref()?;
        let listed = backup.list_command.as_deref().unwrap_or("");
        if listed.trim().is_empty() {
            Some("`backup.list_command` is missing, so there is no backup to try")
        } else if drill.services.is_empty() || drill.services.iter().any(String::is_empty) {
            Some("`backup.drill.services` must name at least one Compose service")
        } else if drill.steps.is_empty() {
            Some("`backup.drill.steps` must have at least one step")
        } else {
            None
        }
    }
}

fn one_minute() -> Length {
    Length(std::time::Duration::from_mins(1))
}

fn yes() -> bool {
    true
}

/// The steps of an update, in three parts, because what may happen after a failure depends on the part.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateConfig {
    /// Fetch, stop, back up. After a failure here the old version starts again.
    pub before_migrate: Vec<String>,
    /// Change the database. From here on, only a person decides to go back.
    #[serde(default)]
    pub migrate: Vec<String>,
    /// Start the new version.
    pub after_migrate: Vec<String>,
}

/// The steps of going back.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollbackConfig {
    /// Put the database back to the moment before the migration. Empty when a person does that by hand.
    #[serde(default)]
    pub restore_database: Vec<String>,
    /// Start the old version. Without it, `docker compose up -d` does.
    #[serde(default)]
    pub start: Vec<String>,
    /// Go back without asking when an update fails after the database could change: with `restore_database`, and
    /// without such steps on the data as it is then.
    #[serde(default)]
    pub automatic: bool,
}

/// What `check` looks at besides the basics.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckConfig {
    /// An example of the env file; settings named there and missing here are reported.
    pub settings_example: Option<PathBuf>,
    /// The least free disk space.
    pub min_free_disk: Option<Bytes>,
    /// The least memory of the machine Docker runs on.
    pub min_memory: Option<Bytes>,
    /// Commands of the product that must succeed.
    #[serde(default)]
    pub commands: Vec<String>,
}

/// How to ask the application itself whether it is healthy.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealthConfig {
    /// An address that answers with a success code while the application works.
    pub url: Option<String>,
    /// A command that succeeds while the application works.
    pub command: Option<String>,
    /// Whether a change of the version must prove that the application works. Without it, one that `deploy`
    /// sent must, and any other one is written down as not proven.
    pub required: Option<bool>,
    /// How long a new version may take to become healthy.
    #[serde(default = "two_minutes")]
    pub wait: Length,
    /// The certificate to look at. Without it, the one of `url`.
    pub certificate: Option<CertificateConfig>,
}

/// The certificate of a web address.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CertificateConfig {
    /// The setting in the env file that holds the address, such as `APP_URL`.
    pub address_setting: String,
}

impl Default for HealthConfig {
    fn default() -> Self {
        Self {
            url: None,
            command: None,
            required: None,
            wait: two_minutes(),
            certificate: None,
        }
    }
}

fn two_minutes() -> Length {
    Length(std::time::Duration::from_mins(2))
}

/// How to make a backup and learn when the last one was made.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupConfig {
    /// The oldest the last backup may be.
    pub max_age: Length,
    /// A command that prints the time of the last backup in seconds since 1970.
    pub last_backup_command: String,
    /// The command that makes a backup now.
    pub command: Option<String>,
    /// A command that lists the backups that are there, one on each line: the time it was made in seconds since
    /// 1970, a space, and its name.
    pub list_command: Option<String>,
    /// The steps that put the backup named by `ORCARGO_BACKUP` back, for `orcargo restore`.
    #[serde(default)]
    pub restore: Vec<String>,
    /// How `orcargo restore-drill` proves that the newest backup can be put back.
    pub drill: Option<DrillConfig>,
    /// Where the backups are copied to after each good one.
    pub copy: Option<CopyConfig>,
    /// When `watch` or `serve` makes a backup by itself, as times of the day in UTC.
    pub schedule: Option<Times>,
}

/// The copies of the backups in S3 storage.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyConfig {
    /// The file with the address of the storage, its keys and the passphrase of the copies.
    pub env_file: PathBuf,
    /// The folder that `backup.command` writes into. All of it is copied.
    pub folder: PathBuf,
}

/// How the newest backup is tried in a copy, beside the stack.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrillConfig {
    /// The services to copy, such as the database.
    pub services: Vec<String>,
    /// The steps that put the backup named by `ORCARGO_BACKUP` into the copy, and look whether it is right.
    pub steps: Vec<String>,
}

/// One environment, with everything needed to look at it.
#[derive(Debug)]
pub struct Stack {
    /// The name of the stack.
    pub name: String,
    /// The name of the environment.
    pub environment: String,
    /// The settings file.
    pub file: PathBuf,
    /// The folder of the settings file; every path and command starts here.
    pub folder: PathBuf,
    /// The settings of the environment.
    pub settings: Environment,
}

impl Stack {
    /// A path from the settings file as a full path.
    #[must_use]
    pub fn path(&self, path: &Path) -> PathBuf {
        self.folder.join(path)
    }
}

/// Finds the settings file in `start`, its `deployment` folder, or the same in a folder above it.
///
/// # Errors
/// When there is none.
pub fn find(start: &Path) -> Result<PathBuf, ConfigError> {
    start
        .ancestors()
        .flat_map(|folder| {
            [
                folder.join(FILE_NAME),
                folder.join("deployment").join(FILE_NAME),
            ]
        })
        .find(|path| path.is_file())
        .ok_or_else(|| ConfigError::NotFound(start.to_path_buf()))
}

/// Reads the settings file and picks one environment.
///
/// # Errors
/// When the file cannot be read or is not valid, or the environment is not clear.
pub fn load(path: &Path, environment: Option<&str>) -> Result<Stack, ConfigError> {
    load_for(path, path, environment)
}

/// Reads the settings file at `path` as if it were at `place` already, where a release will put it.
///
/// # Errors
/// As [`load`].
pub fn load_for(
    path: &Path,
    place: &Path,
    environment: Option<&str>,
) -> Result<Stack, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    pick(parse(&text, path)?, place, environment)
}

/// The rules for releases in the settings file at `path`, before a release puts its own there. An environment
/// that is not in it yet has none, and so has a folder without the file.
#[must_use]
pub fn in_force(path: &Path, environment: &str) -> InForce {
    match load(path, Some(environment)) {
        Ok(stack) => InForce::Known(stack.settings.release),
        Err(ConfigError::UnknownEnvironment { .. }) => InForce::Known(None),
        Err(ConfigError::Read { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            InForce::Known(None)
        }
        Err(_) => InForce::Unreadable,
    }
}

/// Reads the text of a settings file. The rules between settings are [`Environment::verify`].
///
/// # Errors
/// When the text is not a settings file of the version this tool reads; `path` names it in the message.
pub fn parse(text: &str, path: &Path) -> Result<Config, ConfigError> {
    let config: Config = serde_saphyr::from_str(text).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source: Box::new(source),
    })?;
    if config.version != 1 {
        return Err(ConfigError::Version {
            path: path.to_path_buf(),
            found: config.version,
        });
    }
    Ok(config)
}

fn pick(config: Config, file: &Path, asked: Option<&str>) -> Result<Stack, ConfigError> {
    let known = config
        .environments
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let mut environments = config.environments;
    let (environment, settings) = match asked {
        Some(asked) => {
            environments
                .remove_entry(asked)
                .ok_or_else(|| ConfigError::UnknownEnvironment {
                    asked: asked.to_owned(),
                    known,
                })?
        }
        None if environments.len() == 1 => environments
            .pop_first()
            .ok_or(ConfigError::ChooseEnvironment(known))?,
        None => return Err(ConfigError::ChooseEnvironment(known)),
    };
    settings.verify(&environment)?;
    Ok(Stack {
        name: config.name,
        environment,
        file: file.to_owned(),
        folder: file.parent().unwrap_or(Path::new(".")).to_owned(),
        settings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = "
version: 1
name: shop
environments:
  dev: {compose_file: compose.dev.yaml}
  production:
    compose_file: compose.yaml
    env_file: .env
    backup: {max_age: 26h, last_backup_command: ./last.sh}
";

    fn stack(text: &str, environment: Option<&str>) -> Result<Stack, ConfigError> {
        pick(
            serde_saphyr::from_str(text).unwrap(),
            Path::new("/srv/shop/orcargo.yaml"),
            environment,
        )
    }

    #[test]
    fn alert_settings_can_use_only_one_destination() {
        for watch in [
            "{webhook: {url_setting: HOOK, secret_setting: SIGN}}",
            "{email: {server_setting: SMTP, from_setting: FROM, to_setting: TO}}",
            "{email: {server_setting: SMTP, from_setting: FROM, to_setting: TO, user_setting: USER, password_setting: PASS}}",
        ] {
            let parsed = stack(&format!("{TWO}    watch: {watch}\n"), Some("production")).unwrap();
            assert!(parsed.settings.watch.unwrap().changes);
        }
        let parsed = stack(&format!("{TWO}    watch: {{changes: false, webhook: {{url_setting: HOOK, secret_setting: SIGN}}}}\n"), Some("production")).unwrap();
        assert!(!parsed.settings.watch.unwrap().changes);
    }

    #[test]
    fn alert_settings_require_a_destination_and_a_complete_login() {
        for (watch, why) in [
            ("{}", "set `telegram`, `webhook`, `email` or `logs.webhook`"),
            ("{logs: {services: [app]}}", "set `telegram`, `webhook`, `email` or `logs.webhook`"),
            ("{email: {server_setting: SMTP, from_setting: FROM, to_setting: TO, user_setting: USER}}", "or neither"),
            ("{email: {server_setting: SMTP, from_setting: FROM, to_setting: TO, password_setting: PASS}}", "or neither"),
        ] {
            let error = stack(&format!("{TWO}    watch: {watch}\n"), Some("production")).unwrap_err();
            assert!(error.to_string().contains(why), "{error}");
        }
        for watch in [
            "{webhook: {url_setting: HOOK}}",
            "{webhook: {url_setting: HOOK, secret_setting: SIGN, stray: true}}",
            "{email: {server_setting: SMTP, from_setting: FROM}}",
            "{email: {server_setting: SMTP, from_setting: FROM, to_setting: TO, stray: true}}",
        ] {
            assert!(parse(
                &format!("{TWO}    watch: {watch}\n"),
                Path::new("orcargo.yaml")
            )
            .is_err());
        }
    }

    #[test]
    fn picks_the_environment_asked_for() {
        let stack = stack(TWO, Some("production")).unwrap();
        assert_eq!(stack.environment, "production");
        assert_eq!(
            stack.path(&stack.settings.compose_file),
            PathBuf::from("/srv/shop/compose.yaml")
        );
    }

    #[test]
    fn asks_to_choose_between_several() {
        let error = stack(TWO, None).unwrap_err().to_string();
        assert!(error.contains("dev, production"), "{error}");
        let error = stack(TWO, Some("uat")).unwrap_err().to_string();
        assert!(error.contains("`uat`"), "{error}");
    }

    #[test]
    fn a_misspelled_setting_is_refused() {
        let text = TWO.replace("env_file", "envfile");
        let error = serde_saphyr::from_str::<Config>(&text)
            .unwrap_err()
            .to_string();
        assert!(error.contains("envfile"), "{error}");
    }

    #[test]
    fn an_update_needs_a_place_for_the_version() {
        let text = TWO.replace(
            "    env_file: .env\n",
            "    env_file: .env\n    update: {before_migrate: [], after_migrate: []}\n",
        );
        let error = stack(&text, Some("production")).unwrap_err().to_string();
        assert!(error.contains("version_setting"), "{error}");
    }

    #[test]
    fn routes_name_a_service_and_each_name_once() {
        let text = |routes: &str| {
            format!("version: 1\nname: shop\nenvironments:\n  dev: {{compose_file: c.yaml, routes: [{routes}]}}\n")
        };
        let one = "{name: shop.localhost, service: web, port: 80}";
        let found = stack(&text(one), None).unwrap();
        assert_eq!(found.settings.routes[0].name.as_str(), "shop.localhost");
        for (routes, word) in [
            (format!("{one}, {one}"), "twice"),
            (
                "{name: a.localhost, service: '', port: 80}".to_owned(),
                "no service",
            ),
        ] {
            let error = stack(&text(&routes), None).unwrap_err().to_string();
            assert!(error.contains(word), "{error}");
        }
        for (routes, word) in [
            ("{name: shop, service: web, port: 80}", "no dot"),
            ("{name: shop.localhost, service: web, port: 0}", "0"),
            ("{name: shop.localhost, service: web}", "port"),
        ] {
            let error = serde_saphyr::from_str::<Config>(&text(routes))
                .unwrap_err()
                .to_string();
            assert!(error.contains(word), "{error}");
        }
    }

    #[test]
    fn the_health_address_must_be_a_web_address() {
        let text = "
version: 1
name: shop
environments:
  dev: {compose_file: c.yaml, health: {url: 'file:///etc/passwd'}}
";
        assert!(matches!(stack(text, None), Err(ConfigError::HealthUrl(_))));
    }
}
