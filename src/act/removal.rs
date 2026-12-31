//! Removal of a managed app. One that has a backup command is backed up first, always. One that
//! has none is removed only when the owner said in the request that there is no backup. The
//! caller holds the stack change lock.

use std::path::PathBuf;

use thiserror::Error;

use crate::backup::{self, BackupError};
use crate::compose::{NetworkState, ProjectNetwork};
use crate::config::Stack;
use crate::gateway::{docker as gateway, way};
use crate::history::{self, Attempt, History};
use crate::machine::Machine;
use crate::probe::{self, message_of};
use crate::update::Person;
use crate::{compose, lock, settings::Settings};

#[derive(Debug, Error)]
pub(crate) enum Error {
    #[error("the app name no longer matches the removal request")]
    Name,
    #[error("the final backup could not be made: {0}")]
    Backup(#[from] BackupError),
    #[error("Docker could not remove the app: {0}")]
    Docker(String),
    #[error("cannot record app removal: {0}")]
    Record(std::io::Error),
    #[error("{0}")]
    Settings(String),
    /// The request asked to skip a backup that this app can make.
    #[error(
        "this app has a backup command, so its final backup is always made: ask again without `without_backup`"
    )]
    BackupExists,
    /// Nothing can back this app up, and the request did not say that this is known.
    #[error(
        "Orcargo has no backup of this app, as it has no backup command. Removing it loses what is inside its containers. To remove it all the same, confirm that there is no backup (`without_backup`)"
    )]
    NoBackup,
}

/// What comes before the containers go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Before {
    /// The backup command of the settings file, verified.
    Backup,
    /// Nothing: there is no backup command, and the owner said so.
    Nothing,
}

/// Decides from the settings file, never from the request alone, what comes before the removal.
/// A request cannot skip a backup that can be made, and cannot remove what has none without
/// saying that it knows.
pub(crate) fn before(stack: &Stack, without_backup: bool) -> Result<Before, Error> {
    match (backup::command(stack).is_some(), without_backup) {
        (true, false) => Ok(Before::Backup),
        (true, true) => Err(Error::BackupExists),
        (false, true) => Ok(Before::Nothing),
        (false, false) => Err(Error::NoBackup),
    }
}

/// What the file of a begun removal holds when no backup was made.
const NO_BACKUP: &str = "no backup";

fn pending(stack: &Stack) -> PathBuf {
    history::folder(stack).join("removal-started")
}

fn done(stack: &Stack) -> PathBuf {
    history::folder(stack).join("removed")
}

pub(crate) fn removal_started(stack: &Stack, machine: &dyn Machine) -> bool {
    machine.exists(&pending(stack))
}

pub(crate) fn removed(stack: &Stack, machine: &dyn Machine) -> bool {
    machine.exists(&done(stack))
}

pub(crate) fn remove(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    name: &str,
    without_backup: bool,
) -> Result<(), Error> {
    if stack.name != name {
        return Err(Error::Name);
    }
    // Decided here, under the lock: the settings file may differ from what the page believed.
    let mut before = before(stack, without_backup)?;
    if removed(stack, machine) {
        return Ok(());
    }
    let settings = probe::settings(stack, machine).map_err(Error::Settings)?;
    if !removal_started(stack, machine) {
        let owned = owned(stack, machine, &settings)?;
        // The backup command needs the container of the app, and one that never came to run has nothing to lose:
        // its volumes stay.
        if owned.is_empty() && never_ran(stack, machine)? {
            before = Before::Nothing;
            person.show(
                "This app never ran, so there is nothing to back up. A volume that it has stays.",
            );
        }
        let made = match before {
            Before::Backup => {
                person.show("Making the final backup.");
                backup::under_lock(stack, machine, person.asker(), true)?.to_string()
            }
            Before::Nothing if backup::command(stack).is_some() => NO_BACKUP.to_owned(),
            Before::Nothing => {
                person.show(
                    "Orcargo has no backup of this app: it has no backup command, so none is made. What is inside its containers is lost.",
                );
                NO_BACKUP.to_owned()
            }
        };
        machine
            .create(&pending(stack), &made)
            .map_err(Error::Record)?;
    }
    let ids = owned(stack, machine, &settings)?;
    for id in &ids {
        compose::control(machine, "stop", id)
            .map_err(|error| Error::Docker(message_of(&settings, &error)))?;
    }
    for id in &ids {
        compose::control(machine, "rm", id)
            .map_err(|error| Error::Docker(message_of(&settings, &error)))?;
    }
    // Before the removal is written down as done, so that one that was cut off here tries again.
    remove_networks(stack, machine, person, &settings);
    machine
        .create(&done(stack), &machine.now().to_string())
        .map_err(Error::Record)?;
    person.show(match before {
        Before::Backup => "Containers removed. The app files, backups and volumes are retained.",
        Before::Nothing => {
            "Containers removed without a backup. The app files and volumes are retained."
        }
    });
    Ok(())
}

/// Whether no version ever ran, so that no person can have put anything into the app.
fn never_ran(stack: &Stack, machine: &dyn Machine) -> Result<bool, Error> {
    let history =
        History::read(stack, machine).map_err(|error| Error::Settings(error.to_string()))?;
    Ok(!history.attempts.iter().any(Attempt::settled))
}

/// Removes the networks that Compose made for this app alone, once its containers are gone. A
/// network that stays is said and never fails the removal: the containers are gone by now, and an
/// empty network costs nothing. Nothing is forced, so Docker itself refuses a network that a
/// running container joined in the meantime.
///
/// The gateway is in the network of an app that has an address. It leaves one that holds nothing
/// but the gateway: by then no address can lead there.
fn remove_networks(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    settings: &Settings,
) {
    // Keeps the gateway from joining a network again between its leaving and the removal. Where it
    // cannot be held, Docker refuses to remove a network that was joined, and it stays.
    let _hold = machine.hold(&lock::step_file(stack), way::JOINING);
    let networks = match compose::project_networks(stack, machine) {
        Ok(networks) => networks,
        Err(error) => {
            person.show(&format!(
                "The networks of the app could not be looked at, so they stay: {}",
                message_of(settings, &error)
            ));
            return;
        }
    };
    for network in networks {
        let name = message_of(settings, &network.name);
        // The gateway's own network is never an app's, whatever labels it carries.
        let gateways = [gateway::NETWORK, gateway::NETWORK_BEFORE].contains(&network.name.as_str())
            || network.has_label(gateway::MARK);
        let line = match network.state {
            NetworkState::Unproven => format!(
                "The network {name} stays: nothing shows that Compose made it for this app alone."
            ),
            _ if gateways => format!("The network {name} stays: it is the gateway's."),
            NetworkState::Attached => match gateway_leaves(machine, &network) {
                Ok(true) => remove_network(machine, &network, &name, settings),
                Ok(false) => format!(
                    "The network {name} stays: a container is still attached to it. When nothing uses it any more, `docker network rm {name}` removes it."
                ),
                Err(error) => format!(
                    "The network {name} stays: the gateway could not leave it: {}",
                    message_of(settings, &error)
                ),
            },
            NetworkState::Free => remove_network(machine, &network, &name, settings),
        };
        person.show(&line);
    }
}

/// Takes the gateway out of a network that holds nothing else. Says whether it did; with any other
/// container in the network, nothing is touched.
fn gateway_leaves(machine: &dyn Machine, network: &ProjectNetwork) -> Result<bool, String> {
    let Some(gateway) = gateway::id(machine)? else {
        return Ok(false);
    };
    if network.attached.iter().any(|one| *one != gateway) {
        return Ok(false);
    }
    gateway::disconnect(machine, &network.name)?;
    Ok(true)
}

fn remove_network(
    machine: &dyn Machine,
    network: &ProjectNetwork,
    name: &str,
    settings: &Settings,
) -> String {
    match compose::remove_network(machine, &network.id) {
        Ok(()) => format!("Network {name} removed."),
        Err(error) => format!(
            "The network {name} could not be removed and stays: {}",
            message_of(settings, &error)
        ),
    }
}

fn owned(stack: &Stack, machine: &dyn Machine, settings: &Settings) -> Result<Vec<String>, Error> {
    compose::owned_container_ids(stack, machine)
        .map_err(|error| Error::Docker(message_of(settings, &error)))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a panic here is the failure report")]

    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;
    use crate::config;
    use crate::machine::{Held, Output, RunError};

    const WITH_BACKUP: &str =
        "    backup: {max_age: 1d, last_backup_command: ./last.sh, command: ./backup.sh}\n";

    /// A machine with one app of two containers, which remembers what was done to it.
    #[allow(
        clippy::struct_excessive_bools,
        reason = "each one is a separate thing that goes wrong"
    )]
    #[derive(Default)]
    struct Host {
        folder: String,
        /// The app has no container.
        empty: bool,
        /// A container of another folder is in the same Compose project.
        shared: bool,
        backup_fails: AtomicBool,
        /// Docker removes nothing, as when the change is cut off before it.
        rm_fails: AtomicBool,
        /// What `docker compose config` answers, when not one app without networks.
        config: Option<String>,
        /// The networks Docker lists for the project, by their IDs.
        networks: Vec<Net>,
        /// Docker cannot list networks.
        no_list: bool,
        /// Docker refuses to remove a network.
        network_stays: bool,
        /// The mark of the container that has the gateway's name, when there is one.
        gateway: Option<&'static str>,
        /// The gateway cannot leave a network.
        gateway_stays: bool,
        /// What was held while Docker was told to change something about a network.
        holds: Mutex<Vec<String>>,
        held: Arc<Mutex<Option<String>>>,
        did: Mutex<Vec<String>>,
        files: Mutex<BTreeMap<String, String>>,
        history: Mutex<String>,
    }

    /// One network as the pretend Docker has it.
    struct Net {
        id: String,
        /// What `docker network inspect` answers.
        inspect: String,
        /// A stopped container is in it, which only the list of containers shows.
        stopped: bool,
    }

    impl Host {
        fn did(&self) -> Vec<String> {
            self.did.lock().unwrap().clone()
        }

        /// The name Compose gives the project: that of the app's folder.
        fn project(&self) -> &str {
            self.folder.rsplit('/').next().unwrap()
        }

        /// Gives the app a Compose file with these networks, and Docker these networks.
        fn with_networks(mut self, config: &str, networks: Vec<Net>) -> Self {
            let project = self.project().to_owned();
            self.config = Some(format!(
                r#"{{"name":"{project}","services":{{"app":{{}}}},"networks":{config}}}"#
            ));
            self.networks = networks;
            self
        }

        fn file(&self, name: &str) -> Option<String> {
            let files = self.files.lock().unwrap();
            let found = files.iter().find(|(path, _)| path.ends_with(name));
            found.map(|(_, text)| text.clone())
        }
    }

    /// The step file while it is held.
    struct Hold(Arc<Mutex<Option<String>>>);

    impl Drop for Hold {
        fn drop(&mut self) {
            *self.0.lock().unwrap() = None;
        }
    }

    fn gateway_id() -> String {
        "9".repeat(64)
    }

    impl Machine for Host {
        fn run(&self, program: &str, args: &[&str], _: Duration) -> Result<Output, RunError> {
            let line = format!("{program} {}", args.join(" "));
            let good = |stdout: String| {
                Ok(Output {
                    success: true,
                    stdout,
                    stderr: String::new(),
                })
            };
            if line.contains(" config ") {
                let plain = r#"{"name":"site","services":{"app":{}}}"#;
                return good(self.config.clone().unwrap_or_else(|| plain.to_owned()));
            }
            if line.starts_with("docker network ls ") {
                if self.no_list {
                    return Ok(Output::default());
                }
                let ids = self.networks.iter().map(|net| format!("\"{}\"\n", net.id));
                return good(ids.collect());
            }
            if let Some(id) = line.strip_prefix("docker network inspect --format {{json .}} -- ") {
                let net = self.networks.iter().find(|net| net.id == id).unwrap();
                return good(format!("{}\n", net.inspect));
            }
            if line.contains("--filter network=") {
                let stopped = self.networks.iter().any(|net| {
                    net.stopped && line.contains(&format!("--filter network={} ", net.id))
                });
                return good(if stopped {
                    "c".repeat(64)
                } else {
                    String::new()
                });
            }
            if line.contains("{{json .Names}}") {
                let row = self.gateway.map(|mark| {
                    let mut fields = [""; 14];
                    let id = gateway_id();
                    fields[..3].copy_from_slice(&[gateway::NAME, &id, "running"]);
                    fields[8] = mark;
                    fields.map(|field| format!("\"{field}\"")).join("\t")
                });
                return good(row.unwrap_or_default());
            }
            if line.contains("inspect --type container") {
                // It is still in the network that it could not leave.
                let mark = self.gateway.unwrap_or_default();
                return good(format!("\"{mark}\"\t{}_default,\n", self.project()));
            }
            if line.contains("ps -a") {
                let other = if self.shared {
                    "/srv/other"
                } else {
                    &self.folder
                };
                if self.empty {
                    return good(String::new());
                }
                let (first, second) = ("a".repeat(64), "b".repeat(64));
                return good(format!(
                    "\"{first}\"\t\"{}\"\n\"{second}\"\t\"{other}\"\n",
                    self.folder
                ));
            }
            if line == "sh -c ./last.sh" {
                return good("1800000000\n".to_owned());
            }
            self.did.lock().unwrap().push(line.clone());
            if line.starts_with("docker network") {
                let held = self.held.lock().unwrap().clone();
                self.holds.lock().unwrap().push(held.unwrap_or_default());
            }
            if line.starts_with("docker network disconnect") && self.gateway_stays {
                return Ok(Output {
                    stderr: "the daemon is busy".to_owned(),
                    ..Output::default()
                });
            }
            if line.starts_with("docker network rm") && self.network_stays {
                return Ok(Output {
                    stderr: "network has active endpoints".to_owned(),
                    ..Output::default()
                });
            }
            if line.starts_with("docker rm") && self.rm_fails.load(Ordering::Relaxed) {
                return Ok(Output {
                    stderr: "the daemon went away".to_owned(),
                    ..Output::default()
                });
            }
            good(String::new())
        }
        fn feed(&self, _: &str, _: &[&str], _: &str, _: Duration) -> Result<Output, RunError> {
            unreachable!("a removal sends nothing")
        }
        fn step(
            &self,
            line: &str,
            flags: &[(&str, &str)],
            _: &mut dyn FnMut(&str),
        ) -> Result<bool, RunError> {
            assert_eq!(flags, [("ORCARGO_FINAL_BACKUP", "1")]);
            self.did.lock().unwrap().push(line.to_owned());
            Ok(!self.backup_fails.load(Ordering::Relaxed))
        }
        fn read(&self, path: &Path) -> std::io::Result<String> {
            if path.ends_with(".env") {
                Ok(String::new())
            } else if path.ends_with("history.jsonl") {
                Ok(self.history.lock().unwrap().clone())
            } else {
                Err(std::io::ErrorKind::NotFound.into())
            }
        }
        fn replace(&self, _: &Path, _: &str) -> std::io::Result<()> {
            unreachable!("a removal replaces no file")
        }
        fn create(&self, path: &Path, text: &str) -> std::io::Result<()> {
            let path = path.to_str().unwrap().to_owned();
            self.files.lock().unwrap().insert(path, text.to_owned());
            Ok(())
        }
        fn list(&self, _: &Path) -> std::io::Result<Vec<String>> {
            unreachable!("a removal lists no folder")
        }
        fn append(&self, _: &Path, line: &str) -> std::io::Result<()> {
            self.history.lock().unwrap().push_str(line);
            Ok(())
        }
        fn has_variable(&self, _: &str) -> bool {
            false
        }
        fn locked(&self, _: &Path) -> bool {
            false
        }
        fn hold(&self, path: &Path, _: Duration) -> std::io::Result<Option<Held>> {
            let name = path.file_name().unwrap().to_str().unwrap();
            *self.held.lock().unwrap() = Some(name.to_owned());
            Ok(Some(Box::new(Hold(Arc::clone(&self.held)))))
        }
        fn wait(&self, _: Duration) {}
        fn exists(&self, path: &Path) -> bool {
            let files = self.files.lock().unwrap();
            files.contains_key(path.to_str().unwrap())
        }
        fn port_in_use(&self, _: &str, _: u16) -> bool {
            false
        }
        fn now(&self) -> u64 {
            1_800_000_000
        }
    }

    #[derive(Default)]
    struct Told(Vec<String>);

    impl Person for Told {
        fn show(&mut self, line: &str) {
            self.0.push(line.to_owned());
        }
        fn agrees(&mut self, _: &str) -> bool {
            unreachable!("a removal asks nothing")
        }
    }

    fn app(test: &str, backup: &str) -> (Stack, Host) {
        let folder =
            std::env::temp_dir().join(format!("orcargo-removal-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(config::FILE_NAME);
        let settings = format!(
            "version: 1\nname: site\nenvironments:\n  apps:\n    compose_file: compose.yaml\n    env_file: .env\n{backup}"
        );
        std::fs::write(&path, settings).unwrap();
        let stack = config::load(&path, None).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        let host = Host {
            folder: stack.folder.to_str().unwrap().to_owned(),
            ..Host::default()
        };
        (stack, host)
    }

    /// What Docker is told when both containers of the app go, and nothing else.
    fn gone() -> Vec<String> {
        let (first, second) = ("a".repeat(64), "b".repeat(64));
        vec![
            format!("docker stop {first}"),
            format!("docker stop {second}"),
            format!("docker rm {first}"),
            format!("docker rm {second}"),
        ]
    }

    #[test]
    fn an_app_without_a_backup_command_is_refused_until_the_owner_says_there_is_none() {
        let (stack, host) = app("word", "");
        let mut told = Told::default();
        let refused = remove(&stack, &host, &mut told, "site", false).unwrap_err();
        assert!(matches!(refused, Error::NoBackup), "{refused}");
        assert!(refused.to_string().contains("without_backup"));
        // Refused before anything changed or was written.
        assert_eq!(host.did(), [""; 0]);
        assert!(!removal_started(&stack, &host) && host.history.lock().unwrap().is_empty());

        remove(&stack, &host, &mut told, "site", true).unwrap();
        assert_eq!(host.did(), gone());
        assert!(removed(&stack, &host));
        assert_eq!(host.file("removal-started").as_deref(), Some("no backup"));
        // No backup is claimed anywhere: not in what is shown, not in the history.
        assert!(told.0.concat().contains("no backup of this app"));
        assert!(told.0.concat().contains("removed without a backup"));
        assert!(host.history.lock().unwrap().is_empty());
    }

    #[test]
    fn an_app_with_a_backup_command_is_backed_up_whatever_the_request_says() {
        let (stack, host) = app("skip", WITH_BACKUP);
        let mut told = Told::default();
        let refused = remove(&stack, &host, &mut told, "site", true).unwrap_err();
        assert!(matches!(refused, Error::BackupExists), "{refused}");
        assert_eq!(host.did(), [""; 0]);
        assert!(!removal_started(&stack, &host));

        // A backup that fails leaves the containers, and the word does not help afterwards.
        host.backup_fails.store(true, Ordering::Relaxed);
        let failed = remove(&stack, &host, &mut told, "site", false).unwrap_err();
        assert!(matches!(failed, Error::Backup(_)), "{failed}");
        assert_eq!(host.did(), ["./backup.sh"]);
        assert!(!removal_started(&stack, &host));
        let refused = remove(&stack, &host, &mut told, "site", true).unwrap_err();
        assert!(matches!(refused, Error::BackupExists), "{refused}");
        assert_eq!(host.did(), ["./backup.sh"]);

        host.backup_fails.store(false, Ordering::Relaxed);
        remove(&stack, &host, &mut told, "site", false).unwrap();
        assert_eq!(host.did().get(2..).unwrap(), gone());
        assert_eq!(host.file("removal-started").as_deref(), Some("1800000000"));
        assert!(removed(&stack, &host));
    }

    #[test]
    fn an_app_that_never_ran_goes_without_the_backup_that_it_cannot_make() {
        let (stack, mut host) = app("never", WITH_BACKUP);
        host.empty = true;
        host.backup_fails.store(true, Ordering::Relaxed);
        let mut told = Told::default();
        // One that ran has data in its volume, also when somebody took its container away.
        let change = |ending: &str| {
            format!(
                "{{\"event\":\"started\",\"time\":1,\"kind\":\"install\",\"from\":\"1\",\"to\":\"1\",\"first\":1,\"before\":null}}\n{{\"event\":\"finished\",\"time\":2,\"ending\":\"{ending}\",\"message\":\"\"}}\n"
            )
        };
        *host.history.lock().unwrap() = change("succeeded");
        let failed = remove(&stack, &host, &mut told, "site", false).unwrap_err();
        assert!(matches!(failed, Error::Backup(_)), "{failed}");

        *host.history.lock().unwrap() = change("failed");
        remove(&stack, &host, &mut told, "site", false).unwrap();
        assert!(removed(&stack, &host));
    }

    #[test]
    fn a_removal_that_was_cut_off_goes_on_and_makes_no_second_backup() {
        for (name, backup, word) in [("cut-plain", "", true), ("cut-backup", WITH_BACKUP, false)] {
            let (stack, host) = app(name, backup);
            let mut told = Told::default();
            host.rm_fails.store(true, Ordering::Relaxed);
            let cut = remove(&stack, &host, &mut told, "site", word).unwrap_err();
            assert!(matches!(cut, Error::Docker(_)), "{cut}");
            assert!(removal_started(&stack, &host) && !removed(&stack, &host));
            let before = host.did().len();

            // The rule about the word holds for the second request too.
            let refused = remove(&stack, &host, &mut told, "site", !word).unwrap_err();
            assert!(
                matches!(refused, Error::NoBackup | Error::BackupExists),
                "{refused}"
            );
            assert_eq!(host.did().len(), before);

            host.rm_fails.store(false, Ordering::Relaxed);
            remove(&stack, &host, &mut told, "site", word).unwrap();
            assert_eq!(host.did().get(before..).unwrap(), gone());
            assert!(removed(&stack, &host));
            let backups = host
                .did()
                .iter()
                .filter(|line| *line == "./backup.sh")
                .count();
            assert_eq!(backups, usize::from(!word));
        }
    }

    #[test]
    fn nothing_is_removed_for_another_name_or_beside_a_container_of_another_folder() {
        let (stack, host) = app("name", "");
        let mut told = Told::default();
        let wrong = remove(&stack, &host, &mut told, "sites", true).unwrap_err();
        assert!(matches!(wrong, Error::Name), "{wrong}");

        let (stack, mut host) = app("shared", "");
        host.shared = true;
        let foreign = remove(&stack, &host, &mut told, "site", true).unwrap_err();
        assert!(foreign.to_string().contains("another folder"), "{foreign}");
        assert_eq!(host.did(), [""; 0]);
        assert!(!removal_started(&stack, &host));
    }

    /// A network as Compose labels it, with the containers Docker lists in it.
    fn net(id: char, name: &str, project: &str, key: &str, containers: &str) -> Net {
        let id = id.to_string().repeat(64);
        let inspect = format!(
            r#"{{"Name":"{name}","Id":"{id}","Driver":"bridge","Labels":{{"com.docker.compose.network":"{key}","com.docker.compose.project":"{project}"}},"Containers":{containers}}}"#
        );
        Net {
            id,
            inspect,
            stopped: false,
        }
    }

    fn network_gone(id: char) -> String {
        format!("docker network rm -- {}", id.to_string().repeat(64))
    }

    #[test]
    fn the_network_that_compose_made_for_the_app_goes_after_its_containers() {
        let (stack, host) = app("network", "");
        let project = host.project().to_owned();
        let own = format!("{project}_default");
        let host = host.with_networks(
            &format!(r#"{{"default":{{"name":"{own}","ipam":{{}}}}}}"#),
            vec![net('1', &own, &project, "default", "{}")],
        );
        let mut told = Told::default();
        remove(&stack, &host, &mut told, "site", true).unwrap();
        let mut all = gone();
        all.push(network_gone('1'));
        assert_eq!(host.did(), all);
        assert!(removed(&stack, &host));
        assert!(told.0.contains(&format!("Network {own} removed.")));
    }

    #[test]
    fn a_network_in_use_or_not_proven_to_be_the_apps_stays_and_the_removal_still_finishes() {
        let (stack, host) = app("kept", "");
        let project = host.project().to_owned();
        let name = |key: &str| format!("{project}_{key}");
        let config = format!(
            r#"{{"busy":{{"name":"{}"}},"idle":{{"name":"{}"}},"renamed":{{"name":"{}"}},"shared":{{"name":"shared","external":true}}}}"#,
            name("busy"),
            name("idle"),
            name("renamed"),
        );
        let mut idle = net('2', &name("idle"), &project, "idle", "null");
        idle.stopped = true;
        let gateways = Net {
            id: "7".repeat(64),
            inspect: format!(
                r#"{{"Name":"{}","Id":"{}","Labels":{{"com.docker.compose.network":"busy","com.docker.compose.project":"{project}","{}":"x"}},"Containers":{{}}}}"#,
                name("busy"),
                "7".repeat(64),
                gateway::MARK,
            ),
            stopped: false,
        };
        let host = host.with_networks(
            &config,
            vec![
                // A running container of somebody else is in it.
                net(
                    '1',
                    &name("busy"),
                    &project,
                    "busy",
                    r#"{"f00":{"Name":"other"}}"#,
                ),
                // A stopped one, which the network does not list.
                idle,
                // The file does not have this network.
                net('3', &name("old"), &project, "old", "{}"),
                // The file has it under another name.
                net('4', "elsewhere", &project, "renamed", "{}"),
                // The file says that somebody else made it.
                net('5', "shared", &project, "shared", "{}"),
                // Its own label names another project than the one asked for.
                net('6', &name("busy"), "other", "busy", "{}"),
                gateways,
            ],
        );
        let mut told = Told::default();
        remove(&stack, &host, &mut told, "site", true).unwrap();
        assert_eq!(host.did(), gone());
        assert!(removed(&stack, &host));
        let said = told.0.join("\n");
        for (network, why) in [
            (name("busy"), "a container is still attached"),
            (name("idle"), "a container is still attached"),
            (name("old"), "nothing shows"),
            ("elsewhere".to_owned(), "nothing shows"),
            ("shared".to_owned(), "nothing shows"),
            (name("busy"), "it is the gateway's"),
        ] {
            let line = format!("The network {network} stays: {why}");
            assert!(said.contains(&line), "{line}\n{said}");
        }
        assert!(!said.contains("removed."), "{said}");
    }

    /// An app whose only network holds the container of the gateway's name, with this mark, and
    /// these others.
    fn with_address(test: &str, mark: &'static str, others: &[&str]) -> (Stack, Host, String) {
        let (stack, host) = app(test, "");
        let project = host.project().to_owned();
        let own = format!("{project}_default");
        let inside: Vec<String> = others
            .iter()
            .map(|id| (*id).to_owned())
            .chain([gateway_id()])
            .map(|id| format!(r#""{id}":{{}}"#))
            .collect();
        let inside = format!("{{{}}}", inside.join(","));
        let mut host = host.with_networks(
            &format!(r#"{{"default":{{"name":"{own}"}}}}"#),
            vec![net('1', &own, &project, "default", &inside)],
        );
        host.gateway = Some(mark);
        (stack, host, own)
    }

    #[test]
    fn the_gateway_leaves_the_network_of_an_app_with_an_address_and_the_network_goes() {
        let (stack, host, own) = with_address("address", "/srv/data", &[]);
        let mut told = Told::default();
        remove(&stack, &host, &mut told, "site", true).unwrap();
        let mut all = gone();
        all.push(format!(
            "docker network disconnect -- {own} {}",
            gateway::NAME
        ));
        all.push(network_gone('1'));
        assert_eq!(host.did(), all);
        // The gateway joins only while nobody holds this file, so it cannot come back in between.
        assert_eq!(*host.holds.lock().unwrap(), ["step.lock", "step.lock"]);
        assert_eq!(*host.held.lock().unwrap(), None);
        assert!(told.0.contains(&format!("Network {own} removed.")));
        assert!(removed(&stack, &host));
    }

    #[test]
    fn the_gateway_stays_where_another_container_is_and_a_foreign_one_of_its_name_is_not_touched() {
        for (test, mark, others) in [
            ("address-shared", "/srv/data", &["f00"][..]),
            ("address-foreign", "", &[]),
        ] {
            let (stack, host, own) = with_address(test, mark, others);
            let mut told = Told::default();
            remove(&stack, &host, &mut told, "site", true).unwrap();
            assert_eq!(host.did(), gone());
            let line = format!("The network {own} stays: a container is still attached");
            assert!(told.0.concat().contains(&line), "{:?}", told.0);
            assert!(removed(&stack, &host));
        }
    }

    #[test]
    fn a_gateway_that_cannot_leave_is_said_and_fails_nothing() {
        let (stack, mut host, own) = with_address("address-stuck", "/srv/data", &[]);
        host.gateway_stays = true;
        let mut told = Told::default();
        remove(&stack, &host, &mut told, "site", true).unwrap();
        assert!(!host.did().contains(&network_gone('1')));
        let line =
            format!("The network {own} stays: the gateway could not leave it: the daemon is busy");
        assert!(told.0.contains(&line), "{:?}", told.0);
        assert!(removed(&stack, &host));
    }

    #[test]
    fn no_network_goes_when_the_project_is_not_named_after_the_apps_own_folder() {
        let (stack, mut host) = app("project", "");
        host.config = Some(
            r#"{"name":"site","services":{"app":{}},"networks":{"default":{"name":"site_default"}}}"#
                .to_owned(),
        );
        host.networks = vec![net('1', "site_default", "site", "default", "{}")];
        let mut told = Told::default();
        remove(&stack, &host, &mut told, "site", true).unwrap();
        // Another folder may hold a project of that name: a network does not say which made it.
        assert_eq!(host.did(), gone());
        assert!(told
            .0
            .join("\n")
            .contains("The network site_default stays: nothing shows"));
    }

    #[test]
    fn a_network_that_docker_does_not_list_or_remove_is_said_and_fails_nothing() {
        for (test, no_list, word) in [
            ("unlisted", true, "could not be looked at"),
            (
                "refused",
                false,
                "could not be removed and stays: network has active endpoints",
            ),
        ] {
            let (stack, host) = app(test, "");
            let project = host.project().to_owned();
            let own = format!("{project}_default");
            let mut host = host.with_networks(
                &format!(r#"{{"default":{{"name":"{own}"}}}}"#),
                vec![net('1', &own, &project, "default", "{}")],
            );
            host.no_list = no_list;
            host.network_stays = true;
            let mut told = Told::default();
            remove(&stack, &host, &mut told, "site", true).unwrap();
            assert!(removed(&stack, &host));
            assert!(told.0.join("\n").contains(word), "{:?}", told.0);
        }
    }

    #[test]
    fn a_removal_cut_off_before_its_network_went_removes_it_when_ordered_again() {
        let (stack, host) = app("cut-network", WITH_BACKUP);
        let project = host.project().to_owned();
        let own = format!("{project}_default");
        let host = host.with_networks(
            &format!(r#"{{"default":{{"name":"{own}"}}}}"#),
            vec![net('1', &own, &project, "default", "{}")],
        );
        let mut told = Told::default();
        host.rm_fails.store(true, Ordering::Relaxed);
        remove(&stack, &host, &mut told, "site", false).unwrap_err();
        // The network waits for the containers: nothing of it was touched yet.
        assert!(!host.did().contains(&network_gone('1')));
        host.rm_fails.store(false, Ordering::Relaxed);
        remove(&stack, &host, &mut told, "site", false).unwrap();
        assert_eq!(host.did().last(), Some(&network_gone('1')));
        assert_eq!(
            host.did()
                .iter()
                .filter(|line| *line == "./backup.sh")
                .count(),
            1
        );
    }
}
