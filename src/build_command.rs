//! `orcargo create` and `orcargo build`: an app from the code in a folder or on a Git server, and a further version
//! of it.

use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{bail, Context as _};
use clap::{Args, ValueEnum};
use orcargo::apps::Name;
use orcargo::code_app::{Entries, EntryError};
use orcargo::config::Stack;
use orcargo::follow;
use orcargo::git::{self, Access, Address, Branch, Key, Source};
use orcargo::machine::{Local, Machine as _};
use orcargo::people::Moment;
use orcargo::stacks::{self, ListError, Listed};
use orcargo::store::{self, Store};
use orcargo::units::Bytes;
use orcargo::update::Person as _;
use orcargo::version::Version;
use orcargo::{build, job, lock, source, update};

use crate::panel_command::asked;
use crate::{changed, Terminal};

#[derive(Args)]
struct Code {
    /// The folder with the code; the current one when it is not given
    #[arg(conflicts_with = "git")]
    folder: Option<PathBuf>,
    /// Take the code from this Git server from now on, such as `git@host:team/app.git` or `https://host/team/app.git`
    #[arg(long, value_name = "ADDRESS")]
    git: Option<String>,
    /// The branch there; the main one of the repository when it is not given
    #[arg(long, value_name = "NAME", requires = "git")]
    branch: Option<Branch>,
    /// Ask for a token that may read the code, for an address with `https`
    #[arg(long, requires = "git")]
    token: bool,
    /// The most memory the build may use, such as 2GB; half of the machine when it is not given
    #[arg(long, value_name = "SIZE")]
    memory: Option<Bytes>,
    /// The folder in the container where the app keeps its data, such as `/data`: a volume that stays, with a backup
    /// before every new version
    #[arg(long, value_name = "FOLDER")]
    data: Option<String>,
    /// A command that runs in the new version before it starts, such as `./migrate`; `''` for none
    #[arg(long, value_name = "COMMAND")]
    before: Option<String>,
    /// The page that answers while the app works, as its port and path, such as `3000/health`; `''` for none
    #[arg(long, value_name = "PORT/PATH")]
    health: Option<String>,
}

/// What a person agreed to before anything of an app changes.
struct Agreed {
    address: Address,
    branch: Option<Branch>,
    access: Access,
    /// Whether the public half of a key has to be added to the repository.
    new_key: bool,
}

#[derive(Args)]
pub(crate) struct Create {
    /// The name of the new app
    name: String,
    /// New commits of the Git server do not go live by themselves
    #[arg(long, requires = "git")]
    no_follow: bool,
    #[command(flatten)]
    code: Code,
}

#[derive(Clone, Copy, ValueEnum)]
enum Switch {
    /// Each new commit is built and started, also after somebody went back to an earlier version
    On,
    /// Only a person starts a new version
    Off,
}

#[derive(Args)]
pub(crate) struct Follow {
    /// The app, by its name or its number in `orcargo stacks`
    app: String,
    /// Switch it on or off. Without this it only says how it is
    #[arg(value_enum)]
    switch: Option<Switch>,
}

impl Follow {
    pub(crate) fn run(&self) -> anyhow::Result<ExitCode> {
        let data = store::data_folder_here()?;
        let store = Store::existing(&data)?.ok_or_else(|| ListError::Unknown(self.app.clone()))?;
        let app = stacks::find(&store, &self.app)?;
        drop(store);
        let stack = usable(&app)?;
        let machine = Local::new(stack.folder.clone());
        let mut terminal = Terminal::new(true, &machine);
        if let Some(switch) = self.switch {
            if !build::is_from_code(stack, &machine)? {
                return Err(build::BuildError::NotCode(stack.name.clone()).into());
            }
            follow::set(stack, &machine, matches!(switch, Switch::On))?;
        }
        let state = follow::state(stack, &machine)?;
        terminal.show(&format!("{}: {}.", app.name, state.sentence()));
        if state != follow::Following::Off {
            terminal.show("`orcargo serve` asks the Git server once a minute while it runs.");
        }
        Ok(ExitCode::SUCCESS)
    }
}

/// The settings of an app that can be read.
pub(crate) fn usable(app: &Listed) -> anyhow::Result<&Stack> {
    app.stack.as_ref().with_context(|| {
        let why = app.state.sentence().unwrap_or("it cannot be read");
        format!("cannot use {}: {why}", app.name)
    })
}

#[derive(Args)]
pub(crate) struct Build {
    /// The app, by its name or its number in `orcargo stacks`
    app: String,
    /// Agree that files of the app outside a new data folder are lost
    #[arg(long, requires = "data")]
    yes: bool,
    #[command(flatten)]
    code: Code,
}

impl Create {
    pub(crate) fn run(self) -> anyhow::Result<ExitCode> {
        let name = Name::parse(self.name)?;
        let data = store::data_folder_here()?;
        let machine = Local::new(".".into());
        let agreed = self.code.agree(&machine, None)?;
        if agreed.is_none() {
            source::check(self.code.folder())?;
        }
        let entries = self.code.entries(Entries::default())?;
        let version = version(&machine)?;
        let mut terminal = Terminal::new(true, &machine);
        let mut store = Store::create(&data)?;
        let by = terminal.asker();
        let now = Moment(machine.now());
        let app = build::make(
            &mut store,
            &machine,
            name,
            &version,
            &entries,
            by.as_ref(),
            now,
            |_| Ok(()),
        )?;
        drop(store);
        terminal.show(&format!(
            "App {} is number {} on the list, in {}.",
            app.name,
            app.number,
            app.folder.display()
        ));
        let follows = agreed.is_some() && !self.no_follow;
        let code = self
            .code
            .build(&data, &app, &version, agreed, &mut terminal);
        if follows {
            // After the build kept the address. Also when it failed: the app is there, and a person starts the first one.
            let set = usable(&app)
                .and_then(|stack| Ok(follow::set(stack, &Local::new(stack.folder.clone()), true)?));
            match set {
                Ok(()) => terminal.show(&format!(
                    "New commits go live by themselves while `orcargo serve` runs. To switch that off: orcargo follow {} off",
                    app.number
                )),
                // Why there is no app comes first.
                Err(error) if code.is_ok() => return Err(error),
                Err(_) => {}
            }
        }
        code
    }
}

impl Build {
    pub(crate) fn run(&self) -> anyhow::Result<ExitCode> {
        let data = store::data_folder_here()?;
        let machine = Local::new(".".into());
        let store = Store::existing(&data)?.ok_or_else(|| ListError::Unknown(self.app.clone()))?;
        let mut app = stacks::find(&store, &self.app)?;
        drop(store);
        let agreed = self.code.agree(&machine, app.stack.as_ref())?;
        let mut terminal = Terminal::new(true, &machine);
        if let Some(stack) = &app.stack {
            if let Some(stack) = self
                .code
                .tell(stack, &mut Terminal::new(self.yes, &machine))?
            {
                app.stack = Some(stack);
            }
        }
        if agreed.is_none() && self.code.folder.is_none() {
            let stack = usable(&app)?;
            if let Some(source) = Source::of(stack, &machine)? {
                git::renew_for_terminal(&data, stack, &source, &machine)?;
            }
        }
        self.code
            .build(&data, &app, &version(&machine)?, agreed, &mut terminal)
    }
}

fn version(machine: &Local) -> anyhow::Result<Version> {
    build::version_at(machine.now()).context("the clock of this machine gives no usable time")
}

impl Code {
    /// What the app says about itself after this command: an answer that is not given stays.
    fn entries(&self, now: Entries) -> Result<Entries, EntryError> {
        fn given<T: TryFrom<String, Error = EntryError>>(
            text: Option<&String>,
            now: Option<T>,
        ) -> Result<Option<T>, EntryError> {
            match text {
                None => Ok(now),
                Some(text) if text.is_empty() => Ok(None),
                Some(text) => text.clone().try_into().map(Some),
            }
        }
        Ok(Entries {
            // An empty folder is a mistake, as in a script whose variable is not set.
            data: match &self.data {
                Some(folder) => Some(folder.clone().try_into()?),
                None => now.data,
            },
            before: given(self.before.as_ref(), now.before)?,
            health: given(self.health.as_ref(), now.health)?,
        })
    }

    /// Keeps what this command says about the app. Answers with its new settings when something changed.
    fn tell(&self, stack: &Stack, terminal: &mut Terminal) -> anyhow::Result<Option<Stack>> {
        if self.data.is_none() && self.before.is_none() && self.health.is_none() {
            return Ok(None);
        }
        let machine = Local::new(stack.folder.clone());
        if !build::is_from_code(stack, &machine)? {
            return Err(build::BuildError::NotCode(stack.name.clone()).into());
        }
        let _lock = lock::change(stack)?;
        let entries = self.entries(update::entries(stack, &machine)?)?;
        let changed = update::set_entries(stack, &machine, terminal, &entries, None)?;
        if changed.is_some() {
            terminal.show("The app keeps these answers from now on.");
        }
        Ok(changed)
    }

    fn folder(&self) -> &Path {
        self.folder.as_deref().unwrap_or_else(|| Path::new("."))
    }

    /// Asks what a new address needs: is this the right server, and what lets the app read there. Nothing is written.
    fn agree(&self, machine: &Local, stack: Option<&Stack>) -> anyhow::Result<Option<Agreed>> {
        // Read here and not by the command line, which would repeat an address with a password in it.
        let Some(address) = self.git.clone().map(Address::try_from).transpose()? else {
            return Ok(None);
        };
        if self.token && address.needs_key() {
            return Err(git::GitError::NoToken.into());
        }
        if let Some(stack) = stack {
            if !build::is_from_code(stack, machine)? {
                return Err(build::BuildError::NotCode(stack.name.clone()).into());
            }
        }
        let mut new_key = false;
        let access = if let Some(server) = git::server_key(machine, &address)? {
            if !std::io::stdin().is_terminal() {
                bail!("nobody can say here whether the Git server is the right one; run this in a terminal");
            }
            let mut terminal = Terminal::new(false, machine);
            terminal.show(&format!(
                "The Git server of {address} shows this {} key:\n\n  {}\n\nCompare it with what its owner says. GitHub, GitLab and others publish theirs.",
                server.kind, server.fingerprint
            ));
            if !terminal.agrees("Is it the same?") {
                bail!("the server was not agreed to, so nothing was done");
            }
            let kept = match stack {
                Some(stack) => Key::kept(stack, machine, &address)?,
                None => None,
            };
            new_key = kept.is_none();
            let key = kept.map_or_else(|| git::new_key(machine), Ok)?;
            Access::Key(key, server)
        } else if self.token {
            let otherwise = "run this in a terminal";
            Access::Token(asked("Token (it does not show): ", ("token", otherwise))?)
        } else {
            Access::Open
        };
        Ok(Some(Agreed {
            address,
            branch: self.branch.clone(),
            access,
            new_key,
        }))
    }

    /// Where the code comes from this time; nothing when it is a folder.
    fn source(
        &self,
        stack: &Stack,
        machine: &Local,
        agreed: Option<Agreed>,
    ) -> anyhow::Result<Option<Source>> {
        let Some(agreed) = agreed else {
            return if self.folder.is_some() {
                Ok(None)
            } else {
                Ok(Source::of(stack, machine)?)
            };
        };
        let source = Source::keep(
            stack,
            machine,
            agreed.address,
            agreed.branch,
            &agreed.access,
        )?;
        Ok(Some(source))
    }

    /// Builds this version, and starts it when the app never ran.
    fn build(
        &self,
        data: &Path,
        app: &Listed,
        version: &Version,
        agreed: Option<Agreed>,
        terminal: &mut Terminal,
    ) -> anyhow::Result<ExitCode> {
        let stack = usable(app)?;
        let machine = Local::new(stack.folder.clone());
        let new_key = agreed.as_ref().is_some_and(|agreed| agreed.new_key);
        let source = self.source(stack, &machine, agreed)?;
        let again = if source.is_some() {
            format!("orcargo build {}", app.number)
        } else {
            format!("orcargo build {} <folder>", app.number)
        };
        if let Some(key) = source
            .as_ref()
            .filter(|_| new_key)
            .and_then(|source| source.public_key.as_ref())
        {
            terminal.show(&format!(
                "\nThis app has a key of its own. Add its public half to the repository as a deploy key that may only read:\n\n  {key}\n"
            ));
            if !Terminal::new(false, &machine).agrees("Is it there?") {
                terminal.show(&format!(
                    "Nothing was built. When the key is there: {again}"
                ));
                return Ok(ExitCode::from(1));
            }
        }
        let code = source
            .as_ref()
            .map_or_else(|| build::Code::Folder(self.folder()), build::Code::Git);
        if source.is_none() {
            source::check(self.folder())?;
        }
        let built = job::build_in_terminal(stack, &machine, terminal, version, |person| {
            build::run(stack, &machine, data, code, version, self.memory, person)
        });
        let again = format!("Try again with: {again}");
        if let Err(error) = built {
            eprintln!("\norcargo: {error}");
            terminal.show(&again);
            return Ok(ExitCode::from(1));
        }
        if build::ran(stack, &machine)? {
            terminal.show(&format!(
                "\nVersion {version} is built. Start it with:\n  orcargo update {version} --file {}",
                app.folder.join(&app.file).display()
            ));
            return Ok(ExitCode::SUCCESS);
        }
        let _lock = lock::change(stack)
            .with_context(|| format!("version {version} is built, but it was not started"))?;
        let started = update::install(stack, &machine, terminal, version);
        let failed = started.is_err();
        let code = changed(started);
        if failed {
            terminal.show(&again);
        }
        code
    }
}
