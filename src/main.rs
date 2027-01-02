//! The `orcargo` command.

use std::io::{BufRead as _, IsTerminal as _, Read as _, Write as _};
use std::os::fd::AsFd as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::sync::Arc;

use anyhow::{bail, Context as _};
use clap::{Args, CommandFactory as _, FromArgMatches as _, Parser, Subcommand, ValueEnum};
use orcargo::accounts::Accounts;
use orcargo::addresses::{AddressBook, Addresses};
use orcargo::asker::Asker;
use orcargo::backup::{self, BackupError};
use orcargo::config::{ConfigError, Stack};
use orcargo::copies;
use orcargo::deploy::{DeployError, Plan, Server};
use orcargo::deploy_key::KeyName;
use orcargo::files::{self, Incoming, Recovered};
use orcargo::gateway::{self, Projects};
use orcargo::history::{DeploymentId, History};
use orcargo::http;
use orcargo::inherited;
use orcargo::init;
use orcargo::interrupt::Interrupts;
use orcargo::lock::LockError;
use orcargo::machine::{self, Local, Machine as _};
use orcargo::panel::{Launch, Panel};
use orcargo::people::{Moment, Name};
use orcargo::report::{self, Outcome, Report};
use orcargo::rules::{InForce, Reason};
use orcargo::serve;
use orcargo::stacks;
use orcargo::store::{self, AccessError, Store};
use orcargo::timeline::Timeline;
use orcargo::update::{self, Back, Database, Expected, Person, Release, UpdateError};
use orcargo::version::Version;
use orcargo::watch::{self, Watcher};
use orcargo::{apps, check, compose_app, config, disk, job, lock, review, status, trust};

mod build_command;
#[cfg(test)]
mod command_list;
mod copies_command;
mod deploy_key_command;
mod drill_command;
mod gateway_command;
mod hold_command;
mod logs_command;
mod panel_command;
mod preview_command;
mod restore_command;
mod service_command;
mod tunnel_command;
mod webhook_command;
mod workspace_command;

/// Checks, shows and updates Docker Compose stacks.
///
/// Exit code: 0 when all is well; 1 when something must be fixed or a change failed, also when the
/// check before a change found something and nothing was changed; 2 when it could not run, or did not
/// begin a change for another reason.
#[derive(Parser)]
#[command(version)]
#[command(
    after_help = "Daily work:\n  orcargo                         Open the workspace panel\n  orcargo status -e dev           Inspect service health\n  orcargo check -e production     Check deployment readiness\n  orcargo deploy --follow -e production\n                                  Read the latest remote deployment\n\nUse orcargo <command> --help for arguments and options."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Set up this workspace or add another environment to its panel
    Setup,
    /// Write a first settings file from the Compose files of a folder
    Init {
        /// The folder with the Compose files
        #[arg(default_value = ".")]
        folder: PathBuf,
        /// Use just this file name in the folder for the default environment
        #[arg(long, value_name = "FILE")]
        compose_file: Option<String>,
    },
    /// Is the settings file itself right? Needs no Docker and no env file. Changes nothing
    Config {
        #[command(flatten)]
        options: Look,
        /// Show the JSON schema of the settings file, for editors
        #[arg(long, conflicts_with_all = ["env", "file", "json"])]
        schema: bool,
    },
    /// Is this machine ready for the stack? Changes nothing
    Check(Look),
    /// How is the stack now? Changes nothing
    Status(Look),
    /// Which version ran when, and how each change or backup ended. Changes nothing
    History {
        #[command(flatten)]
        options: Look,
        /// From a laptop: the history on the server together with the deployments from here, and
        /// the ways to recover. Exit code 1 when a person must decide, 2 when the server's history
        /// could not be read
        #[arg(long)]
        server: bool,
    },
    /// What the services write, in one order and without values of settings. Changes nothing
    Logs(logs_command::Options),
    /// What uses the disk of this machine: Docker's totals, and the images no container uses. Changes nothing
    Disk {
        /// The result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Print a JSON inventory of this stack's image, port, mount and variable declarations
    Export(Place),
    /// Compare this stack's declarations against an exported manifest
    Plan {
        /// A file written by `orcargo export`
        baseline: PathBuf,
        #[command(flatten)]
        place: Place,
    },
    /// Make a backup now and verify that a new backup was reported
    Backup(Place),
    /// Which backups are there, with which version each was made, and which can be put back now. Changes nothing
    Backups(Look),
    /// Copies of the backups in S3 storage, sealed with a passphrase
    Copies {
        #[command(subcommand)]
        action: copies_command::Action,
    },
    /// Put the data back to a backup of the version in use. A backup of the data as it is now comes first
    Restore(restore_command::Options),
    /// Hold releases: no new version may change the stack until the hold ends. Without a reason it only looks
    Hold(hold_command::Options),
    /// Prove that the newest backup can be put back: restore it into a copy beside the stack, look at it, remove the copy
    RestoreDrill(drill_command::Options),
    /// Go to another version: check, back up, migrate, start, wait until healthy
    Update {
        /// The version, as in the tag of the image
        version: Version,
        #[command(flatten)]
        sent: Sent,
        #[command(flatten)]
        emergency: Emergency,
        #[command(flatten)]
        options: Act,
    },
    /// The versions of an app from code or from an image that it can go back to. This changes nothing
    Versions(Look),
    /// Go back to the version before the last update, or to an earlier one of an app from code or an image
    Rollback {
        /// One of the versions that `orcargo versions` lists, for an app made in the panel. Nothing is built again
        #[arg(long, value_name = "VERSION")]
        to: Option<Version>,
        /// What to do with a database the update may have changed
        #[arg(long, value_enum)]
        database: Option<DatabaseChoice>,
        /// Restore also when no backup can be made first; everything newer is lost for good
        #[arg(long, requires = "database")]
        without_backup: bool,
        #[command(flatten)]
        options: Act,
    },
    /// Build and start an app from a folder or Git server, using its Dockerfile or Railpack
    Create(build_command::Create),
    /// Build a new version of an app made with `create`. What runs is not touched
    Build(build_command::Build),
    /// Whether new commits of an app from a Git server go live by themselves, and switching that on or off
    Follow(build_command::Follow),
    /// The address where a Git server says that an app has new commits, so that they go live sooner
    Webhook(webhook_command::Options),
    /// The first start on a new server: check, run the first steps, wait until healthy
    Install {
        /// The version, as in the tag of the image
        version: Version,
        #[command(flatten)]
        sent: Sent,
        #[command(flatten)]
        emergency: Emergency,
        #[command(flatten)]
        options: Act,
    },
    /// Forward a private database TCP port from the stack's Linux host
    Tunnel(tunnel_command::Open),
    #[command(hide = true)]
    TunnelEndpoint(tunnel_command::Endpoint),
    /// From a laptop: send the files of a version to the server, and update or install there
    Deploy(DeployOptions),
    /// On the server: print the line that lets an SSH key only look at one environment and change its version
    DeployKey(deploy_key_command::Options),
    #[command(hide = true)]
    DeployKeyAnswer(deploy_key_command::Answer),
    /// Look again and again, tell a chat when a problem starts and ends, and make the backups that are due
    Watch {
        #[command(flatten)]
        place: Place,
        /// Look one time and stop, for a scheduler that starts it again
        #[arg(long)]
        once: bool,
        /// Send a test message and stop
        #[arg(long, conflicts_with = "once")]
        test: bool,
    },
    /// Work with previews of GitHub pull requests
    Preview {
        #[command(subcommand)]
        command: preview_command::Command,
    },
    /// A page in a browser on this machine: see, start, stop, update and read the logs of stacks
    Web {
        /// The folders with an `orcargo.yaml`, one for each stack, such as `shop` or `shop:production`; when left out,
        /// the one found from here, else those of `orcargo stacks`
        stacks: Vec<PathBuf>,
        /// The environment for the stacks that name none; needed when a settings file has more than one
        #[arg(long, short)]
        env: Option<String>,
        /// Open the page in the browser now
        #[arg(long)]
        open: bool,
        /// The port on 127.0.0.1
        #[arg(long, default_value_t = http::PORT)]
        port: u16,
    },
    /// The page and the alerts for every stack of `orcargo stacks`, in one program that keeps running
    Serve {
        /// The port on 127.0.0.1
        #[arg(long, default_value_t = http::PORT)]
        port: u16,
    },
    /// Show the link that makes the first account of `serve`
    SetupLink,
    /// Show a password reset link for the workspace panel or the shared panel
    ResetPassword {
        /// The name they sign in with
        name: String,
        /// Make this name the only one who gets in: everybody is shut out and needs a new link
        #[arg(long)]
        shut_out_others: bool,
        /// Do not ask before shutting everybody out
        #[arg(long, short, requires = "shut_out_others")]
        yes: bool,
    },
    /// Make `serve` start with the machine: install, look at, or remove its service
    Service {
        #[command(subcommand)]
        action: service_command::Action,
    },
    /// A backup of the panel of `serve` itself, and putting one back
    Panel {
        #[command(subcommand)]
        action: panel_command::Action,
    },
    /// Names such as `shop.localhost` for stacks, served by one Caddy container
    Gateway {
        #[command(subcommand)]
        action: gateway_command::Action,
    },
    /// The stacks of this machine: list them, add one, remove one
    #[command(args_conflicts_with_subcommands = true)]
    Stacks {
        #[command(subcommand)]
        action: Option<ListAction>,
        /// The list as JSON
        #[arg(long)]
        json: bool,
    },
    /// Carries out what was ordered on the page; `web` starts this
    #[command(hide = true)]
    Job {
        /// The number of the change
        number: u64,
        /// The order, in JSON
        order: String,
        /// The stack is one of the list, so its settings file is refused when others can change it
        #[arg(long)]
        listed: bool,
        #[command(flatten)]
        place: Place,
    },
}

#[derive(Subcommand)]
enum ListAction {
    /// Add a stack to the list; nothing of the stack is changed
    Add {
        /// The folder with its `orcargo.yaml`, such as `shop` or `shop:production`
        stack: PathBuf,
    },
    /// Make an app from a self-contained Compose document
    Compose {
        /// The app's name in the list
        name: String,
        /// A Compose file, or - to read standard input
        file: PathBuf,
        /// Approve the host access shown in the preview
        #[arg(long, short)]
        yes: bool,
    },
    /// Remove a stack from the list; nothing of the stack is touched
    Remove {
        /// Its name, or its number in the list
        stack: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum DatabaseChoice {
    /// Start the old version on the database as it is now
    Keep,
    /// Make a backup, then put the database back; everything written since the update is lost
    Restore,
}

impl DatabaseChoice {
    fn with(self, without_backup: bool) -> anyhow::Result<Database> {
        match self {
            Self::Restore => Ok(Database::Restore { without_backup }),
            Self::Keep if without_backup => {
                anyhow::bail!("--without-backup goes only with --database restore")
            }
            Self::Keep => Ok(Database::Keep),
        }
    }
}

#[derive(Args)]
struct Place {
    /// The environment in the settings file; needed when it has more than one
    #[arg(long, short)]
    env: Option<String>,
    /// The settings file; found by itself from this folder upward
    #[arg(long, short)]
    file: Option<PathBuf>,
}

#[derive(Args)]
struct Look {
    #[command(flatten)]
    place: Place,
    /// The result as JSON
    #[arg(long)]
    json: bool,
}

/// What `deploy` tells the server about the release that it sent.
#[derive(Args)]
struct Sent {
    /// The digest a service must have, from the review: <service>=sha256:...
    #[arg(long, hide = true)]
    expect: Vec<Expected>,
    /// The number of the files that wait there
    #[arg(long, hide = true, value_parser = deployment_id)]
    release: Option<DeploymentId>,
    /// The key of SSH that asked for it
    #[arg(long, hide = true, conflicts_with = "release")]
    deploy_key: Option<KeyName>,
}

#[derive(Args)]
struct Emergency {
    /// Go on even when releases are held or this environment does not take the version. The reason goes into the history
    #[arg(long = "override", value_name = "WHY")]
    despite: Option<Reason>,
}

#[derive(Args)]
struct Act {
    #[command(flatten)]
    place: Place,
    /// Do not ask; for scripts
    #[arg(long, short)]
    yes: bool,
}

#[derive(Args)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is an option of the command line by itself"
)]
struct DeployOptions {
    /// The version; its git tag must exist here
    #[arg(required_unless_present = "follow")]
    version: Option<Version>,
    /// The server, as `ssh` takes it; wins over the settings file
    #[arg(long)]
    server: Option<String>,
    /// This is a new server: the first start
    #[arg(long)]
    first: bool,
    /// Send this orcargo too; it must be built for the server
    #[arg(long)]
    program: Option<PathBuf>,
    /// Only show what this deployment would bring; nothing is sent
    #[arg(long, conflicts_with_all = ["follow", "approve", "program", "yes"])]
    review: bool,
    /// The review as JSON
    #[arg(long, requires = "review")]
    json: bool,
    /// Deploy only when the review still has this id
    #[arg(long, value_name = "ID", conflicts_with = "follow")]
    approve: Option<String>,
    /// Only show what the server is doing, or did last
    #[arg(long, conflicts_with_all = ["version", "first", "program"])]
    follow: bool,
    /// With a key from `orcargo deploy-key`: change the version only, with the files that are on the server
    #[arg(long, conflicts_with_all = ["first", "program", "review", "approve", "despite"])]
    version_only: bool,
    #[command(flatten)]
    emergency: Emergency,
    #[command(flatten)]
    options: Act,
}

impl DeployOptions {
    fn run(&self) -> anyhow::Result<ExitCode> {
        let address = self.server.as_deref();
        let place = &self.options.place;
        if let (true, Some(version)) = (self.review, &self.version) {
            return review_release(place, address, version, self.first, self.json);
        }
        if self.version_only {
            let (stack, machine) = open(place)?;
            let server = Server::new(&stack, &machine, address)?;
            let mut terminal = Terminal::new(self.options.yes, &machine);
            return deployed(match &self.version {
                Some(version) => server.move_with_key(version, &mut terminal),
                None => server.follow_with_key(&mut terminal),
            });
        }
        let plan = self.version.as_ref().map(|version| Plan {
            version,
            first: self.first,
            program: self.program.as_deref(),
            approved: self.approve.as_deref(),
            unattended: self.options.yes,
            despite: self.emergency.despite.as_ref(),
        });
        deploy(&self.options, address, self.follow, plan.as_ref())
    }
}

/// The settings file that is meant, as a full path.
fn settings_path(place: &Place) -> anyhow::Result<PathBuf> {
    let path = match &place.file {
        Some(path) => path.clone(),
        None => config::find(&std::env::current_dir().context("cannot read the current folder")?)?,
    };
    std::path::absolute(&path).with_context(|| format!("cannot use {}", path.display()))
}

fn open(place: &Place) -> anyhow::Result<(Stack, Local)> {
    let path = settings_path(place)?;
    let stack = config::load(&path, place.env.as_deref())?;
    let machine = Local::new(stack.folder.clone());
    Ok((stack, machine))
}

struct Terminal {
    yes: bool,
    asker: Option<Asker>,
    interrupts: Option<Interrupts>,
}

impl Terminal {
    /// The person at this terminal, by the name the system has for the user.
    fn new(yes: bool, machine: &Local) -> Self {
        let asker = Asker::at_terminal(machine);
        Self {
            yes,
            asker,
            interrupts: None,
        }
    }
}

impl Person for Terminal {
    fn asker(&self) -> Option<Asker> {
        self.asker.clone()
    }

    fn show(&mut self, line: &str) {
        // A closed terminal must not stop an update halfway.
        drop(writeln!(std::io::stdout(), "{line}"));
    }

    fn report(&mut self, report: &Report) {
        self.show(as_shown(report).trim_end());
    }

    fn changes(&mut self) {
        if self.interrupts.is_some() {
            return;
        }
        match Interrupts::listen() {
            Ok(interrupts) => self.interrupts = Some(interrupts),
            Err(error) => self.show(&format!(
                "Ctrl-C ends Orcargo at once here, halfway through the change: {error}"
            )),
        }
    }

    fn stopped(&mut self) -> bool {
        self.interrupts.as_ref().is_some_and(Interrupts::take)
    }

    fn agrees(&mut self, question: &str) -> bool {
        if self.yes {
            return true;
        }
        if !std::io::stdin().is_terminal() {
            self.show(&format!(
                "{question} Nobody can answer here; add --yes to go on."
            ));
            return false;
        }
        self.show(&format!("{question} Type yes:"));
        typed("yes")
    }

    fn types(&mut self, question: &str, name: &str) -> bool {
        if self.yes || !std::io::stdin().is_terminal() {
            return self.agrees(question);
        }
        self.show(&format!("{question} Type the name of the stack, {name}:"));
        typed(name)
    }
}

/// Whether the next line of the keyboard is this one.
fn typed(wanted: &str) -> bool {
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).is_ok() && answer.trim() == wanted
}

fn change(
    options: &Act,
    act: impl FnOnce(&Stack, &Local, &mut Terminal) -> Result<(), UpdateError>,
) -> anyhow::Result<ExitCode> {
    let (stack, machine) = open(&options.place)?;
    let lock = lock::change(&stack)?;
    let mut terminal = Terminal::new(options.yes, &machine);
    if machine.has_variable("SSH_CONNECTION")
        && !machine.has_variable("TMUX")
        && !machine.has_variable("STY")
        && !machine.has_variable("ORCARGO_DETACHED")
    {
        terminal.show("This runs over SSH: a lost connection stops it halfway. Better run it inside tmux or screen.");
    }
    let result = act(&stack, &machine, &mut terminal);
    drop(lock);
    changed(result)
}

fn changed(result: Result<(), UpdateError>) -> anyhow::Result<ExitCode> {
    match result {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(
            error @ (UpdateError::Restored { .. }
            | UpdateError::TakenBack { .. }
            | UpdateError::Failed(_)
            | UpdateError::NotReady),
        ) => {
            eprintln!("\norcargo: {error}");
            Ok(ExitCode::from(1))
        }
        Err(error) => Err(error.into()),
    }
}

fn roll_back(
    options: &Act,
    to: Option<&Version>,
    database: Option<DatabaseChoice>,
    without_backup: bool,
) -> anyhow::Result<ExitCode> {
    let database = database
        .map(|choice| choice.with(without_backup))
        .transpose()?;
    change(options, |stack, machine, terminal| match to {
        Some(to) => {
            let wish = Back {
                version: to,
                database,
                made: None,
                agreed: false,
            };
            update::rollback_to(stack, machine, terminal, &wish)
        }
        None => update::rollback(stack, machine, terminal, database),
    })
}

fn deployment_id(text: &str) -> Result<DeploymentId, &'static str> {
    text.to_owned().try_into()
}

/// Goes to a version, with the files that a deployment sent when it names them.
fn change_to(
    options: &Act,
    sent: Sent,
    emergency: &Emergency,
    act: impl Fn(&Stack, &Local, &mut Terminal, Release<'_>) -> Result<(), UpdateError>,
) -> anyhow::Result<ExitCode> {
    let expected = &sent.expect;
    let despite = emergency.despite.as_ref();
    let Some(id) = sent.release else {
        return change(options, |stack, machine, terminal| {
            if let Some(name) = &sent.deploy_key {
                terminal.asker = terminal.asker.take().map(|asker| asker.with_key(name));
                if let Some(id) = DeploymentId::of(machine) {
                    if let Err(error) = files::announce(stack, &id) {
                        terminal.show(&format!("Some files stay behind: {error}"));
                    }
                }
            }
            let release = Release {
                expected,
                despite,
                unwatched: sent.deploy_key.is_some(),
                ..Release::default()
            };
            act(stack, machine, terminal, release)
        });
    };
    let folder = std::env::current_dir().context("cannot read the current folder")?;
    let environment = options.place.env.as_deref();
    let environment = environment.context("name the environment of the release with --env")?;
    let incoming = Incoming::new(&folder, environment, id);
    let act = |stack: &Stack, machine: &Local, terminal: &mut Terminal, before: &InForce| {
        let release = Release {
            expected,
            files: Some(incoming.id()),
            before: Some(before),
            despite,
            unwatched: true,
        };
        act(stack, machine, terminal, release)
    };
    let result = change_files(&incoming, options.yes, act);
    if let Err(error) = incoming.discard() {
        eprintln!("orcargo: some files that were sent stay behind: {error}");
    }
    result
}

/// Puts the files of a release into their places and changes the stack. When the change does not even
/// begin, the files from before are back at the end.
fn change_files(
    incoming: &Incoming,
    yes: bool,
    act: impl FnOnce(&Stack, &Local, &mut Terminal, &InForce) -> Result<(), UpdateError>,
) -> anyhow::Result<ExitCode> {
    let stack = incoming.stack()?;
    let machine = Local::new(stack.folder.clone());
    let lock = match lock::change(&stack) {
        // Nothing of this release depends on the files that were just taken back.
        Err(LockError::TakenBack) => lock::change(&stack)?,
        result => result?,
    };
    // Under the lock, with the files from before in their places: after `place` the release has its own there.
    let before = config::in_force(&stack.file, &stack.environment);
    incoming.announce()?;
    let history = History::read(&stack, &machine)?;
    let unfinished = history.attempts.last().filter(|last| !last.settled());
    let unfinished = unfinished.and_then(|last| last.files.as_ref());
    let mut terminal = Terminal::new(yes, &machine);
    let result = incoming
        .place(&stack, unfinished)
        .map(|()| act(&stack, &machine, &mut terminal, &before));
    let recovered = files::recover(&stack).context("the files from before are not all back")?;
    if recovered == Recovered::Undone {
        eprintln!("\nThe files from before are in their places again.");
    }
    drop(lock);
    changed(result?)
}

/// Shows what a deployment would bring. The code says whether something must be fixed first.
fn review_release(
    place: &Place,
    address: Option<&str>,
    version: &Version,
    first: bool,
    json: bool,
) -> anyhow::Result<ExitCode> {
    let (stack, machine) = open(place)?;
    let server = Server::new(&stack, &machine, address)?;
    let review = server.review(version, first)?;
    if json {
        print(&(serde_json::to_string_pretty(&review)? + "\n"))?;
    } else {
        print(&format!(
            "{}, {}: what version {version} would bring\n{}",
            stack.name,
            stack.environment,
            review.text()
        ))?;
    }
    if let Err(error) = server.keep(&review) {
        eprintln!(
            "orcargo: this review is not kept, so a later one cannot say what changed: {error}"
        );
    }
    Ok(match review.failure() {
        Some(_) => ExitCode::from(1),
        None => ExitCode::SUCCESS,
    })
}

fn deploy(
    options: &Act,
    address: Option<&str>,
    follow: bool,
    plan: Option<&Plan<'_>>,
) -> anyhow::Result<ExitCode> {
    let (stack, machine) = open(&options.place)?;
    let server = Server::new(&stack, &machine, address)?;
    let mut terminal = Terminal::new(options.yes, &machine);
    let result = match plan {
        Some(plan) if !follow => job::deploy_in_terminal(
            &stack,
            &machine,
            &mut terminal,
            plan.version,
            |number, person| {
                if let Some(number) = number {
                    let page = workspace_command::deployment_page(&stack, number)
                        .map_or_else(String::new, |page| format!(" in the panel: {page}"));
                    // A closed terminal must not stop a deployment.
                    drop(print(&format!("This is deployment {number}{page}\n")));
                }
                server.deploy(plan, person)
            },
        ),
        _ => server.follow(&mut terminal),
    };
    deployed(result)
}

fn deployed(result: Result<(), DeployError>) -> anyhow::Result<ExitCode> {
    match result {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(
            error @ (DeployError::Failed(_)
            | DeployError::Lost
            | DeployError::WithKey
            | DeployError::AfterSending { .. }),
        ) => {
            eprintln!("\norcargo: {error}");
            Ok(ExitCode::from(1))
        }
        Err(error) => Err(error.into()),
    }
}

fn watch(place: &Place, once: bool, test: bool) -> anyhow::Result<ExitCode> {
    let (stack, machine) = open(place)?;
    let launch = launcher(false)?;
    let back_up = || job::scheduled_backup(&stack, &machine, &launch);
    let mut watcher = Watcher::new(&stack, &machine)?.backing_up(&back_up);
    if let Ok(data) = store::data_folder_here() {
        watcher = watcher.names_in(data);
    }
    if test {
        let mut all_sent = true;
        for result in watcher.test()? {
            print(&format!("{result}\n"))?;
            all_sent &= result.sent();
        }
        if !all_sent {
            return Ok(ExitCode::FAILURE);
        }
        print("Sent the test alert. Check the configured destinations.\n")?;
        return Ok(ExitCode::SUCCESS);
    }
    let _lock = lock::hold(
        &stack,
        &watch::lock_file(&stack),
        "another orcargo watches this environment already",
    )?;
    let every = stack.settings.watch.as_ref().map(|watch| watch.every);
    if let (Some(every), false) = (every, once) {
        print(&format!(
            "Watching {} {}, every {every}.\n",
            stack.name, stack.environment
        ))?;
    }
    loop {
        for line in watcher.look() {
            // A log that is gone must not stop the alerts.
            drop(writeln!(std::io::stdout(), "{line}"));
        }
        match every {
            Some(every) if !once => machine.wait(every.0),
            _ => return Ok(ExitCode::SUCCESS),
        }
    }
}

/// The settings file of a folder, or the file itself.
fn settings_file(path: &Path) -> PathBuf {
    if path.is_dir() {
        path.join(config::FILE_NAME)
    } else {
        path.to_owned()
    }
}

/// Splits `shop:production`. A folder whose name has a colon itself is taken as it is.
fn with_environment(asked: &Path) -> (&Path, Option<&str>) {
    let parts = asked.to_str().and_then(|text| text.rsplit_once(':'));
    match parts {
        Some((path, env)) if !asked.exists() => (Path::new(path), Some(env)),
        _ => (asked, None),
    }
}

/// What `web` shows.
enum Shown {
    /// The folders that were named, or the one here.
    Folders(Vec<(Stack, Local)>),
    /// The stacks of the list.
    List(Vec<stacks::Listed>),
}

fn web(
    stacks: &[PathBuf],
    env: Option<&str>,
    port: u16,
    browser: bool,
) -> anyhow::Result<ExitCode> {
    let place = |file| Place {
        env: env.map(ToOwned::to_owned),
        file,
    };
    let shown = if stacks.is_empty() {
        here_or_listed(&place(None))?
    } else {
        let folders = stacks
            .iter()
            .map(|asked| {
                let (path, own) = with_environment(asked);
                let mut place = place(Some(settings_file(path)));
                place.env = own.map(ToOwned::to_owned).or(place.env);
                open(&place).with_context(|| format!("cannot use {}", asked.display()))
            })
            .collect::<Result<_, _>>()?;
        Shown::Folders(folders)
    };
    let home = std::env::home_dir().context("this user has no home folder for the key")?;
    let folder = home.join(".config/orcargo");
    let file = folder.join("web.key");
    let (listener, port) = listen(port)?;
    // Made once the port is ours, so a second start that fails leaves the key of the first.
    let key = http::Key::fresh(&file)?;
    let panel = match shown {
        Shown::Folders(stacks) => {
            for (stack, _) in &stacks {
                print(&format!("{} {}\n", stack.name, stack.environment))?;
            }
            Panel::new(stacks, launcher(false)?)
        }
        Shown::List(list) => {
            print(&stacks::terminal_text(&list, terminal_width()))?;
            let machine = |stack: &Stack| Local::new(stack.folder.clone());
            Panel::listed(list, &machine, launcher(true)?)
                .with_addresses(addresses(store::data_folder_here()?))
        }
    };
    if browser {
        show_in_browser(&folder, &key.link(port))?;
    }
    // A log may be read by others, so the key goes to a terminal only.
    if std::io::stdout().is_terminal() {
        print(&format!(
            "\nOpen this link; until Orcargo stops, http://127.0.0.1:{port} is then enough in the same browser:\n\n  {}\n\n\
             It answers on this machine only. Who has the link can start and stop these stacks.\n\
             Ctrl-C stops the page; a change that runs goes on. The next start makes a new key.\n",
            key.link(port)
        ))?;
    } else {
        print(&format!(
            "http://127.0.0.1:{port}, on this machine only. The key is in {}.\n",
            file.display()
        ))?;
    }
    http::serve(listener, panel, key).context("the page stopped")?;
    Ok(ExitCode::SUCCESS)
}

fn listen(port: u16) -> anyhow::Result<(std::net::TcpListener, u16)> {
    let listener =
        http::listen(port).with_context(|| format!("cannot use port {port} on 127.0.0.1"))?;
    let port = listener
        .local_addr()
        .context("cannot read the port")?
        .port();
    Ok((listener, port))
}

/// The names of the stacks of the list, as a page asks for them.
fn addresses(data: PathBuf) -> Box<dyn AddressBook> {
    Box::new(Addresses::new(data, this_machine(), |stack: &Stack| {
        Local::new(stack.folder.clone())
    }))
}

/// `orcargo serve`.
fn serve_all(port: u16) -> anyhow::Result<ExitCode> {
    let data = store::data_folder_here()?;
    let (listener, port, from) = if let Some(listener) = inherited::listener()? {
        let port = listener
            .local_addr()
            .context("cannot read the port")?
            .port();
        (listener, port, serve::Port::System)
    } else {
        let (listener, port) = listen(port)?;
        (listener, port, serve::Port::Own)
    };
    serve_panel(data, listener, port, from, PanelEntrance::Shared)
}

enum PanelEntrance<'a> {
    Shared,
    Workspace(Option<PathBuf>),
    Reset(ResetRequest<'a>),
}

fn serve_panel(
    data: PathBuf,
    listener: std::net::TcpListener,
    port: u16,
    from: serve::Port,
    entrance: PanelEntrance<'_>,
) -> anyhow::Result<ExitCode> {
    // One panel for a data folder, held until this program ends. Taken before the database is
    // opened, so that a second one, maybe newer, changes nothing in it.
    Store::make_folder(&data)?;
    let alone = Arc::new(lock::panel(&data, port)?);
    Store::create(&data)?;
    // What a panic says may hold a value of a setting, so only its place is written.
    std::panic::set_hook(Box::new(|panic| {
        let place = panic
            .location()
            .map(ToString::to_string)
            .unwrap_or_default();
        eprintln!("orcargo: a part broke off at {place}");
    }));
    let accounts =
        Arc::new(Accounts::open(&data, port, clock()).context("the panel cannot start")?);
    let launch = launcher(true)?;
    let workspace = !matches!(entrance, PanelEntrance::Shared);
    let settings = match entrance {
        PanelEntrance::Workspace(settings) => {
            workspace_command::entrance(&data, port, &accounts)?;
            settings
        }
        PanelEntrance::Reset(request) => {
            let mut store =
                Store::existing(&data)?.context("the workspace panel has no database")?;
            print("Keep this terminal open while you choose a new password. Ctrl-C stops the panel.\n")?;
            request.issue(&mut store, port)?;
            data.parent()
                .and_then(Path::parent)
                .and_then(|root| config::find(root).ok())
        }
        PanelEntrance::Shared => {
            // In one write: what reads only the first line, and goes away, must not end the panel.
            print(&format!(
                "http://127.0.0.1:{port}, on this machine only, for the stacks of `orcargo stacks`.\n{}",
                greeting(&accounts)?
            ))?;
            None
        }
    };
    let machine = |stack: &Stack| Local::new(stack.folder.clone());
    let folder = data.clone();
    let gateway: serve::Gateway = Box::new(move |wake, tell, log| {
        let mut projects = Projects::new(machine);
        let host = this_machine();
        gateway::follow(
            &folder,
            &host,
            &mut projects,
            wake,
            tell,
            serve::REREAD,
            log,
        );
    });
    let options = serve::Options {
        gateway: (!workspace).then_some(gateway),
        addresses: (!workspace).then(|| addresses(data.clone())),
        data,
        reread: serve::REREAD,
        launch,
        accounts: Some(accounts.clone()),
        apps_every: serve::APPS_EVERY,
        port: from,
        stopping: Box::new({
            let alone = alone.clone();
            move || {
                if let Err(error) = alone.retire() {
                    eprintln!("orcargo: {error}");
                }
            }
        }),
    };
    let result = if workspace {
        serve::run_workspace(listener, accounts, options, settings, machine)
    } else {
        serve::run(listener, accounts, options, machine)
    };
    result.context("the panel stopped")?;
    Ok(ExitCode::SUCCESS)
}

// People: the start of `serve`, and what is done about them in the terminal.

/// The machine where nothing is about one stack. It runs what names the user of the terminal, so its
/// folder must be one that is there.
fn this_machine() -> Local {
    Local::new(PathBuf::from("/"))
}

fn clock() -> impl Fn() -> u64 + Send + Sync {
    let machine = this_machine();
    move || machine.now()
}

/// While nobody has an account, the start shows the link that makes the first one, to a terminal
/// only: a log may be read by others.
fn greeting(accounts: &Accounts) -> anyhow::Result<String> {
    if accounts.has_people()? {
        return Ok(String::new());
    }
    if !std::io::stdout().is_terminal() {
        return Ok(
            "Nobody has an account yet. Make the first one with `orcargo setup-link` in a terminal.\n"
                .to_owned(),
        );
    }
    let by = Asker::at_terminal(&this_machine());
    let link = accounts.first_link(by.as_ref())?;
    Ok(link.map_or_else(String::new, |link| first_owner_text(link.expose())))
}

fn first_owner_text(link: &str) -> String {
    format!(
        "Open this link to make the first account, the owner's. It works once, for 30 minutes:\n\n  {link}\n\n"
    )
}

/// A link lets its holder in, so it is shown in a terminal and nowhere else. Looked at before
/// anything changes.
fn only_to_a_terminal() -> anyhow::Result<()> {
    if !std::io::stdout().is_terminal() {
        bail!(
            "this shows a link that lets its holder in, so it is shown in a terminal only; \
             over SSH, use `ssh -t`. Nothing was changed"
        );
    }
    Ok(())
}

/// The open store of the panel that runs on this data folder, and the port it listens on.
fn store_of_panel(data: &Path) -> anyhow::Result<(Store, u16)> {
    let stopped = || {
        format!(
            "no panel runs on the data folder {}, so no link is made. Run this as the user that runs \
             the panel, with the same ORCARGO_DATA (`sudo orcargo ...` for a service installed as \
             root), or start `orcargo serve`",
            data.display()
        )
    };
    let store = Store::existing(data)?.with_context(stopped)?;
    let port = lock::panel_port(data)?.with_context(stopped)?;
    Ok((store, port))
}

/// `orcargo setup-link`.
fn setup_link() -> anyhow::Result<ExitCode> {
    only_to_a_terminal()?;
    let data = store::data_folder_here()?;
    let machine = this_machine();
    let (mut store, port) = store_of_panel(&data)?;
    let link = store::setup_link(
        &mut store,
        port,
        |_| true,
        Asker::at_terminal(&machine).as_ref(),
        Moment(machine.now()),
    )?;
    print(&first_owner_text(link.expose()))?;
    Ok(ExitCode::SUCCESS)
}

/// `orcargo reset-password`. With `take_back`, everybody else is shut out; `Some(true)` does not
/// ask first.
fn reset_password(name: &str, take_back: Option<bool>) -> anyhow::Result<ExitCode> {
    only_to_a_terminal()?;
    let name = Name::parse(name)?;
    let workspace =
        if std::env::var_os(store::FOLDER_VARIABLE).is_some_and(|value| !value.is_empty()) {
            None
        } else {
            workspace_command::recovery_folder(&std::env::current_dir()?)?
        };
    let machine = this_machine();
    let mut terminal = Terminal::new(take_back == Some(true), &machine);
    if let Some(data) = &workspace {
        if !data.join(store::DATABASE).is_file() {
            bail!("the workspace panel has no database in {}", data.display());
        }
        print(&format!("Workspace panel data: {}\n", data.display()))?;
    }
    if take_back.is_some()
        && !terminal.agrees(&format!(
            "Only {name} will get in, as an owner; everybody else needs a new link."
        ))
    {
        print("Nothing was changed.\n")?;
        return Ok(ExitCode::from(2));
    }
    let request = ResetRequest {
        name: &name,
        take_back: take_back.is_some(),
        by: terminal.asker.as_ref(),
    };
    if let Some(data) = workspace {
        if let Some(port) = lock::panel_port(&data)? {
            let mut store =
                Store::existing(&data)?.context("the workspace panel has no database")?;
            request.issue(&mut store, port)?;
        } else {
            let (listener, port) = workspace_command::workspace_listener(&data, &machine)?;
            return serve_panel(
                data,
                listener,
                port,
                serve::Port::Own,
                PanelEntrance::Reset(request),
            );
        }
    } else {
        let (mut store, port) = store_of_panel(&store::data_folder_here()?)?;
        request.issue(&mut store, port)?;
    }
    Ok(ExitCode::SUCCESS)
}

struct ResetRequest<'a> {
    name: &'a Name,
    take_back: bool,
    by: Option<&'a Asker>,
}

impl ResetRequest<'_> {
    fn issue(self, store: &mut Store, port: u16) -> anyhow::Result<()> {
        let Self {
            name,
            take_back,
            by,
        } = self;
        let act = if take_back {
            store::take_back_panel
        } else {
            store::reset_password
        };
        let reset =
            act(store, name, port, |_| true, by, Moment(clock()())).map_err(
                |error| match error {
                    store::LinkError::Access(AccessError::NotFound) => {
                        anyhow::anyhow!("nobody has the name `{name}`")
                    }
                    error => error.into(),
                },
            )?;
        let ended = if take_back {
            "Everybody is shut out: passwords, authenticator apps, sessions, keys and links are ended."
            .to_owned()
        } else {
            format!("The password, authenticator app, sessions and keys of {name} are ended now.")
        };
        print(&format!(
        "{ended}\nOpen this link to choose a new password. It works once, for 30 minutes:\n\n  {}\n\n",
        reset.link.expose()
    ))?;
        if reset.no_owner_can_sign_in {
            print(
            "Until this link is used, no owner can sign in. If it gets lost, run this command again.\n",
        )?;
        }
        if !reset.other_owners.is_empty() {
            print(&format!(
                "These owners can still sign in: {}. When one of them is not to be trusted, shut \
             everybody else out with `orcargo reset-password {name} --shut-out-others`.\n",
                reset.other_owners.join(", ")
            ))?;
        }
        Ok(())
    }
}

/// What the page shows when no folder is named: the stack of the settings file here, and when there
/// is none, the stacks of the list.
fn here_or_listed(place: &Place) -> anyhow::Result<Shown> {
    let here = std::env::current_dir().context("cannot read the current folder")?;
    let Err(missing @ ConfigError::NotFound(_)) = config::find(&here) else {
        return Ok(Shown::Folders(vec![open(place)?]));
    };
    let Some(store) = Store::existing(&store::data_folder_here()?)? else {
        return Err(missing.into());
    };
    let list = stacks::listed(&store)?;
    if list.is_empty() {
        return Err(missing.into());
    }
    Ok(Shown::List(list))
}

fn make_from_compose(
    folder: &Path,
    machine: &Local,
    name: String,
    file: &Path,
    yes: bool,
    now: Moment,
) -> anyhow::Result<stacks::Listed> {
    let name = apps::Name::parse(name)?;
    let document = if file == Path::new("-") {
        let mut document = String::new();
        std::io::stdin()
            .lock()
            .take(compose_app::MAX_BYTES + 1)
            .read_to_string(&mut document)
            .context("cannot read the pasted Compose document")?;
        document
    } else {
        machine
            .read(file)
            .context("cannot read the Compose document")?
    };
    let preview = compose_app::Preview::parse(&document)?;
    print("Host access declared by this Compose document\n")?;
    if preview.effects().is_empty() {
        print("  None found.\n")?;
    } else {
        print(preview.effects())?;
    }
    let mut terminal = Terminal::new(yes, machine);
    if !terminal.agrees("Create the app from this Compose document?") {
        bail!("app creation was declined");
    }
    preview.verify(machine)?;
    let mut store = Store::create(folder)?;
    let by = terminal.asker();
    Ok(apps::make(
        &mut store,
        machine,
        name,
        apps::Source {
            compose: preview.document(),
            env: "",
        },
        by.as_ref(),
        now,
    )?)
}

/// `orcargo stacks`: the list and the ways to change it.
fn list_stacks(action: Option<ListAction>, json: bool) -> anyhow::Result<ExitCode> {
    let folder = store::data_folder_here()?;
    // Who changes the list and when, for the activity of the panel.
    let machine = Local::new(".".into());
    let now = Moment(machine.now());
    match action {
        Some(ListAction::Add { stack }) => {
            let (path, environment) = with_environment(&stack);
            let mut store = Store::create(&folder)?;
            let by = Asker::at_terminal(&machine);
            let added = stacks::add(
                &mut store,
                &settings_file(path),
                environment,
                by.as_ref(),
                now,
            )
            .with_context(|| format!("cannot add {}", stack.display()))?;
            print(&format!(
                "Added number {}: {} {}, in {}.\n",
                added.number,
                added.name,
                added.environment,
                added.folder.display()
            ))?;
        }
        Some(ListAction::Compose { name, file, yes }) => {
            let app = make_from_compose(&folder, &machine, name, &file, yes, now)?;
            print(&format!(
                "Created app {} in {}.\n",
                app.number,
                app.folder.display()
            ))?;
        }
        Some(ListAction::Remove { stack }) => {
            let Some(mut store) = Store::existing(&folder)? else {
                return Err(stacks::ListError::Unknown(stack).into());
            };
            let by = Asker::at_terminal(&machine);
            let removed = stacks::remove(&mut store, &stack, by.as_ref(), now)?;
            print(&format!(
                "Removed number {} from the list: {} {}. Nothing of the stack was touched: its \
                 containers, files and data in {} are as they were.\n",
                removed.number,
                removed.name,
                removed.environment,
                removed.folder.display()
            ))?;
        }
        None => {
            // Looking makes no data folder.
            let list = match Store::existing(&folder)? {
                Some(store) => stacks::listed(&store)?,
                None => Vec::new(),
            };
            if json {
                print(&(stacks::json(&list)? + "\n"))?;
            } else {
                print(&stacks::terminal_text(&list, terminal_width()))?;
            }
            let broken = list.iter().any(|listed| listed.stack.is_none());
            return Ok(ExitCode::from(u8::from(broken)));
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Starts this program again for every order, in a process group of its own: Ctrl-C and a closed terminal
/// stop the page, not the change.
fn launcher(listed: bool) -> anyhow::Result<Launch> {
    // Asked now: after an upgrade the path leads to the new program.
    let program = std::env::current_exe().context("cannot find this program")?;
    Ok(Box::new(move |stack, number, order, file| {
        let mut child = machine::program(&program)
            .arg("job")
            .arg(number.to_string())
            .arg(order)
            .arg("--env")
            .arg(&stack.environment)
            .arg("--file")
            .arg(&stack.file)
            .args(listed.then_some("--listed"))
            .stdin(Stdio::null())
            .stdout(file)
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        // Somebody must ask for its end, or the system keeps a trace of it. The file tells how it went.
        std::thread::spawn(move || drop(child.wait()));
        Ok(())
    }))
}

/// The other side of [`launcher`]. The file that it holds is its output.
fn carry_out(place: &Place, number: u64, order: &str, listed: bool) -> anyhow::Result<ExitCode> {
    let file = std::fs::File::from(std::io::stdout().as_fd().try_clone_to_owned()?);
    // Read again here, so checked again.
    let trusted = || -> anyhow::Result<()> {
        if listed {
            trust::settings_file(&settings_path(place)?)?;
        }
        Ok(())
    };
    let ready = trusted()
        .and_then(|()| open(place))
        .and_then(|ready| Ok((ready, serde_json::from_str(order)?)));
    match ready {
        Ok(((stack, machine), order)) => job::work(&stack, &machine, number, &order, &file)?,
        Err(error) => {
            let now = Local::new(PathBuf::new()).now();
            job::fail(&file, now, &said_once(&error))?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Opens the link in a browser. Everyone on a machine can read the arguments of a program, so the
/// browser gets a file that only its owner can read, and the file leads to the link.
fn show_in_browser(folder: &Path, link: &str) -> anyhow::Result<()> {
    let page = folder.join("open.html");
    let write = || {
        // Made new each time, so its rights are certain.
        if page.exists() {
            std::fs::remove_file(&page)?;
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&page)?;
        writeln!(
            file,
            "<meta http-equiv=\"refresh\" content=\"0;url={link}\">"
        )
    };
    write().with_context(|| format!("cannot write {}", page.display()))?;
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let status = machine::program(program)
        .arg(&page)
        .status()
        .with_context(|| format!("cannot run `{program}`"))?;
    if !status.success() {
        bail!("`{program}` could not open a browser; start again without --open");
    }
    Ok(())
}

fn print(text: &str) -> anyhow::Result<()> {
    std::io::stdout()
        .write_all(text.as_bytes())
        .context("cannot write the result")
}

fn look(
    options: &Look,
    command: impl FnOnce(&Stack, &Local) -> Report,
) -> anyhow::Result<ExitCode> {
    let (stack, machine) = open(&options.place)?;
    show(&command(&stack, &machine), options.json)
}

/// `orcargo check`.
fn check_one(options: &Look) -> anyhow::Result<ExitCode> {
    let (mut stack, machine) = open(&options.place)?;
    // The list knows a stack by the folder without a link in it, and so does the gateway.
    if let Ok(folder) = stack.folder.canonicalize() {
        stack.folder = folder;
    }
    // Without a data folder the names cannot be compared, and the findings say so.
    let data = store::data_folder_here().ok();
    let report = check::run_with_names(&stack, &machine, data.as_deref());
    show(&report, options.json)
}

fn show(report: &Report, json: bool) -> anyhow::Result<ExitCode> {
    if json {
        print(&(serde_json::to_string_pretty(report)? + "\n"))?;
    } else {
        print(&as_shown(report))?;
    }
    Ok(ExitCode::from(u8::from(report.outcome == Outcome::Fail)))
}

/// The report as this program writes it here: a table in a terminal, plain lines into a pipe.
fn as_shown(report: &Report) -> String {
    if std::io::stdout().is_terminal() {
        report.terminal_text(in_color(), terminal_width())
    } else {
        report.text()
    }
}

/// The columns of the terminal that the output goes to; nothing when it is no terminal, or one that
/// does not say.
fn terminal_width() -> Option<usize> {
    let size = rustix::termios::tcgetwinsize(std::io::stdout()).ok()?;
    Some(usize::from(size.ws_col)).filter(|width| *width > 0)
}

/// Whether the output is a terminal that shows colours and nobody asked for none.
fn in_color() -> bool {
    std::io::stdout().is_terminal()
        && std::env::var_os("NO_COLOR").is_none()
        && std::env::var_os("TERM").is_some_and(|term| term != "dumb")
}

/// `orcargo history`.
fn show_history(options: &Look) -> anyhow::Result<ExitCode> {
    let (stack, machine) = open(&options.place)?;
    let history = History::read(&stack, &machine)?;
    if options.json {
        print(&(serde_json::to_string_pretty(&history)? + "\n"))?;
    } else if std::io::stdout().is_terminal() {
        print(&history.terminal_text(
            &stack.name,
            &stack.environment,
            in_color(),
            terminal_width(),
        ))?;
    } else {
        print(&history.text())?;
    }
    Ok(ExitCode::SUCCESS)
}

/// `orcargo history --server`.
fn show_timeline(options: &Look) -> anyhow::Result<ExitCode> {
    let (stack, machine) = open(&options.place)?;
    let timeline = Timeline::read(&stack, &machine)?;
    if options.json {
        print(&(serde_json::to_string_pretty(&timeline)? + "\n"))?;
    } else {
        print(&timeline.text(&stack, in_color()))?;
    }
    Ok(ExitCode::from(timeline.exit_code()))
}

fn start(folder: &Path, compose_file: Option<&str>) -> anyhow::Result<ExitCode> {
    let folder = folder
        .canonicalize()
        .with_context(|| format!("cannot use {}", folder.display()))?;
    let written = init::run_with_file(&folder, compose_file, &Local::new(folder.clone()))?;
    print(&written.text())?;
    Ok(ExitCode::SUCCESS)
}

/// Looks at the settings file alone: no Docker, and no env file.
fn review_settings(options: &Look, schema: bool) -> anyhow::Result<ExitCode> {
    if schema {
        print(config::SCHEMA)?;
        return Ok(ExitCode::SUCCESS);
    }
    let path = settings_path(&options.place)?;
    let machine = Local::new(PathBuf::new());
    let text = machine
        .read(&path)
        .with_context(|| format!("cannot read {}", path.display()))?;
    let report = review::run(&path, &text, options.place.env.as_deref())?;
    show(&report, options.json)
}

/// `orcargo disk`: Docker is asked now, which can take a while on a full machine.
fn show_disk(json: bool) -> anyhow::Result<ExitCode> {
    // Looking makes no data folder; without a list no image is marked for a stack.
    let list = match Store::existing(&store::data_folder_here()?)? {
        Some(store) => stacks::listed(&store)?,
        None => Vec::new(),
    };
    let machines: Vec<_> = list
        .iter()
        .map(|listed| {
            listed
                .stack
                .as_ref()
                .map(|stack| Local::new(stack.folder.clone()))
        })
        .collect();
    let stacks: Vec<_> = list
        .iter()
        .zip(&machines)
        .map(|(listed, machine)| disk::Of {
            number: listed.number,
            name: &listed.name,
            environment: &listed.environment,
            stack: listed
                .stack
                .as_ref()
                .zip(machine.as_ref())
                .map(|(stack, machine)| (stack, machine as &dyn machine::Machine)),
        })
        .collect();
    let usage = disk::look(&this_machine(), &stacks);
    if json {
        print(&(usage.json()? + "\n"))?;
    } else {
        print(&usage.terminal_text(terminal_width()))?;
        if list.is_empty() {
            print("No stack is in the list here, so no image is marked as needed by one.\n")?;
        }
    }
    Ok(ExitCode::from(if usage.knows_docker() { 0 } else { 2 }))
}

fn show_status(options: &Look) -> anyhow::Result<ExitCode> {
    look(options, |stack, machine| {
        let data = store::data_folder_here().ok();
        status::run_with_names(stack, machine, data.as_deref())
    })
}

/// `orcargo backup`: makes one now, and says what became of older archives of a catalogue app.
fn backup_now(place: &Place) -> anyhow::Result<ExitCode> {
    let (stack, machine) = open(place)?;
    let by = Asker::at_terminal(&machine);
    match backup::run(&stack, &machine, by.clone()) {
        Ok(made) => {
            print(&format!(
                "Backup made at {}.\n",
                orcargo::time::utc(made.time)
            ))?;
            for line in &made.tidied {
                print(&format!("{line}\n"))?;
            }
            match copies::after(&stack, &machine, by) {
                None => {}
                Some(Ok(sent)) => print(&copies_command::told(&sent))?,
                Some(Err(error)) => {
                    eprintln!("orcargo: the backup is good, but it was not copied: {error}");
                    return Ok(ExitCode::from(1));
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(error @ (BackupError::Failed | BackupError::Unverified)) => {
            eprintln!("orcargo: {error}");
            Ok(ExitCode::from(1))
        }
        Err(error) => Err(error.into()),
    }
}

/// `orcargo export`: what the stack declares.
fn export(place: &Place) -> anyhow::Result<ExitCode> {
    let (stack, machine) = open(place)?;
    let manifest = orcargo::manifest::Manifest::export(&stack, &machine)?;
    print(&(serde_json::to_string_pretty(&manifest)? + "\n"))?;
    Ok(ExitCode::SUCCESS)
}

/// `orcargo plan`: how it differs from what was exported.
fn plan(baseline: &Path, place: &Place) -> anyhow::Result<ExitCode> {
    let (stack, machine) = open(place)?;
    let baseline = orcargo::manifest::Manifest::read(baseline, &machine)?;
    let current = orcargo::manifest::Manifest::export(&stack, &machine)?;
    print(&(serde_json::to_string_pretty(&current.plan(&baseline))? + "\n"))?;
    Ok(ExitCode::SUCCESS)
}

fn run(command: Command) -> anyhow::Result<ExitCode> {
    match command {
        Command::Setup => workspace_command::run(true),
        Command::Init {
            folder,
            compose_file,
        } => start(&folder, compose_file.as_deref()),
        Command::Config { options, schema } => review_settings(&options, schema),
        Command::Check(options) => check_one(&options),
        Command::Status(options) => show_status(&options),
        Command::History {
            options,
            server: true,
        } => show_timeline(&options),
        Command::History {
            options,
            server: false,
        } => show_history(&options),
        Command::Logs(options) => options.run(),
        Command::Disk { json } => show_disk(json),
        Command::Export(place) => export(&place),
        Command::Plan { baseline, place } => plan(&baseline, &place),
        Command::Backup(place) => backup_now(&place),
        Command::Backups(options) => restore_command::list(&options),
        Command::Copies { action } => copies_command::run(action),
        Command::Restore(options) => options.run(),
        Command::Hold(options) => options.run(),
        Command::RestoreDrill(options) => options.run(),
        Command::Update {
            version,
            sent,
            emergency,
            options,
        } => change_to(
            &options,
            sent,
            &emergency,
            |stack, machine, terminal, release| {
                update::update_to(stack, machine, terminal, &version, release)
            },
        ),
        Command::Versions(options) => restore_command::versions(&options),
        Command::Rollback {
            to,
            database,
            without_backup,
            options,
        } => roll_back(&options, to.as_ref(), database, without_backup),
        Command::Install {
            version,
            sent,
            emergency,
            options,
        } => change_to(
            &options,
            sent,
            &emergency,
            |stack, machine, terminal, release| {
                update::install_of(stack, machine, terminal, &version, release)
            },
        ),
        Command::Create(options) => options.run(),
        Command::Build(options) => options.run(),
        Command::Follow(options) => options.run(),
        Command::Webhook(options) => options.run(),
        Command::Tunnel(options) => options.run(),
        Command::TunnelEndpoint(options) => options.run(),
        Command::Deploy(options) => options.run(),
        Command::DeployKey(options) => options.run(),
        Command::DeployKeyAnswer(options) => options.run(),
        Command::Watch { place, once, test } => watch(&place, once, test),
        Command::Preview { command } => command.run(),
        Command::Web {
            stacks,
            env,
            open,
            port,
        } => web(&stacks, env.as_deref(), port, open),
        Command::Serve { port } => serve_all(port),
        Command::SetupLink => setup_link(),
        Command::ResetPassword {
            name,
            shut_out_others,
            yes,
        } => reset_password(&name, shut_out_others.then_some(yes)),
        Command::Service { action } => service_command::run(action),
        Command::Gateway { action } => gateway_command::run(action),
        Command::Panel { action } => panel_command::run(action),
        Command::Stacks { action, json } => list_stacks(action, json),
        Command::Job {
            number,
            order,
            listed,
            place,
        } => carry_out(&place, number, &order, listed),
    }
}

/// An error and what caused it, on one line. Many messages end with their cause already, which is
/// then not written again.
fn said_once(error: &anyhow::Error) -> String {
    error
        .chain()
        .map(ToString::to_string)
        .fold(String::new(), |said, cause| match said.as_str() {
            "" => cause,
            _ if said.ends_with(&cause) => said,
            _ => said + ": " + &cause,
        })
}

/// The command line, whose help fits `width` columns. Without a width no line of it is wrapped, so a
/// pipe or a file gets the same text whatever the terminal beside it is.
fn command_line(width: Option<usize>) -> clap::Command {
    // Zero is clap's word for no limit.
    let mut command = Cli::command().term_width(width.unwrap_or(0));
    let Some(width) = width else {
        return command;
    };
    command.build();
    fit_usage(command, width)
}

/// clap wraps all of its help but the line that says how a command is used.
fn fit_usage(mut command: clap::Command, width: usize) -> clap::Command {
    const HEAD: &str = "Usage: ";
    let usage = command.render_usage().to_string();
    if usage.chars().count() > width {
        let rest = usage.trim_start_matches(HEAD);
        let lines = report::wrap(rest, width.saturating_sub(HEAD.len()));
        let indent = " ".repeat(HEAD.len());
        command = command.override_usage(lines.join(&format!("\n{indent}")));
    }
    command.mut_subcommands(|sub| fit_usage(sub, width))
}

fn main() -> ExitCode {
    let matches = command_line(terminal_width()).get_matches();
    Cli::from_arg_matches(&matches)
        .unwrap_or_else(|error| error.exit())
        .command
        .map_or_else(|| workspace_command::run(false), run)
        .unwrap_or_else(|error| {
            eprintln!("orcargo: {}", said_once(&error));
            ExitCode::from(2)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stack_can_name_its_environment() {
        let split = |text| with_environment(Path::new(text));
        assert_eq!(split("shop:dev"), (Path::new("shop"), Some("dev")));
        assert_eq!(split("a:b/shop:dev"), (Path::new("a:b/shop"), Some("dev")));
        assert_eq!(split("shop"), (Path::new("shop"), None));
        let folder = std::env::temp_dir().join(format!("orcargo:{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(with_environment(&folder), (folder.as_path(), None));
        std::fs::remove_dir(&folder).unwrap();
    }

    #[test]
    fn no_line_of_the_help_is_wider_than_the_terminal() {
        fn look(command: &mut clap::Command) {
            for help in [command.render_help(), command.render_long_help()] {
                for line in help.to_string().lines() {
                    assert!(line.chars().count() <= 80, "{}: {line}", command.get_name());
                }
            }
            command.get_subcommands_mut().for_each(look);
        }
        let mut command = command_line(Some(80));
        command.build();
        look(&mut command);
    }

    #[test]
    fn a_change_in_the_terminal_is_written_with_the_name_of_its_user() {
        assert!(Asker::at_terminal(&this_machine()).is_some());
    }
}
