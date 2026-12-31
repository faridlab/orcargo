//! `orcargo webhook`: the address where a Git server says that an app has new commits.

use std::io::IsTerminal as _;
use std::process::ExitCode;

use anyhow::bail;
use clap::{Args, ValueEnum};
use orcargo::config::Stack;
use orcargo::follow::{self, Following};
use orcargo::machine::Local;
use orcargo::stacks::{self, ListError};
use orcargo::store::{self, Store};
use orcargo::update::Person as _;
use orcargo::webhook::{self, Sign, Webhook};
use orcargo::{gateway, lock};

use crate::build_command::usable;
use crate::panel_command::asked;
use crate::Terminal;

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Switch {
    /// Make the address and a secret, or show the address that is there
    On,
    /// Take both away. New commits are still found by the look of every minute
    Off,
}

#[derive(Args)]
pub(crate) struct Options {
    /// The app, by its name or its number in `orcargo stacks`
    app: String,
    /// Switch it on or off. Without this it only says how it is
    #[arg(value_enum)]
    switch: Option<Switch>,
    /// Make another secret and show it. The one before does not count any more
    #[arg(long, conflicts_with = "token")]
    new_secret: bool,
    /// Ask for the signing token that the Git server made, as GitLab does, instead of making a secret
    #[arg(long)]
    token: bool,
}

impl Options {
    pub(crate) fn run(&self) -> anyhow::Result<ExitCode> {
        if self.switch != Some(Switch::On) && (self.new_secret || self.token) {
            bail!("say `on` with it: orcargo webhook {} on", self.app);
        }
        let data = store::data_folder_here()?;
        let store = Store::existing(&data)?.ok_or_else(|| ListError::Unknown(self.app.clone()))?;
        let app = stacks::find(&store, &self.app)?;
        drop(store);
        let stack = usable(&app)?;
        let machine = Local::new(stack.folder.clone());
        let mut terminal = Terminal::new(true, &machine);
        let now = webhook::of(stack, &machine)?;
        let (webhook, is_new) = match self.switch {
            Some(Switch::Off) => {
                webhook::take_away(stack, &machine)?;
                (None, false)
            }
            Some(Switch::On) if now.is_none() || self.new_secret || self.token => {
                (Some(self.set(stack, &machine)?), !self.token)
            }
            _ => (now, false),
        };
        let Some(webhook) = webhook else {
            terminal.show(&format!("{}: it has no webhook.", app.name));
            return Ok(ExitCode::SUCCESS);
        };
        terminal.show(&format!(
            "{}: a signed message at its webhook makes `orcargo serve` ask the Git server at once.",
            app.name
        ));
        let ways = gateway::webhook_ways(stack, &machine, &data, &webhook.id)?;
        for address in &ways.addresses {
            terminal.show(&format!("  Address: {address}"));
        }
        if is_new {
            terminal.show(&format!(
                "  Secret:  {}\nThe secret is shown this once. Give both to the Git server, for pushes only; `application/json` or a form, \
                 both will do.",
                String::from_utf8_lossy(webhook.secret.expose())
            ));
        }
        let mut missing = ways.missing;
        match follow::state(stack, &machine)? {
            Following::On | Following::NotYet => {}
            Following::Off => missing.push(format!(
                "new commits that go live by themselves: `orcargo follow {} on`",
                app.number
            )),
            other => missing.push(other.sentence()),
        }
        if lock::panel_port(&data)?.is_none() {
            missing.push("`orcargo serve`, which does not run".to_owned());
        }
        if !missing.is_empty() {
            terminal.show("Still missing before a message does anything:");
        }
        for one in missing {
            terminal.show(&format!("  - {one}"));
        }
        Ok(ExitCode::SUCCESS)
    }

    fn set(&self, stack: &Stack, machine: &Local) -> anyhow::Result<Webhook> {
        let sign = if self.token {
            let otherwise = "run this in a terminal";
            Sign::Token(asked(
                "Signing token (it does not show): ",
                ("token", otherwise),
            )?)
        } else if std::io::stdout().is_terminal() {
            Sign::New
        } else {
            bail!(
                "this shows a secret, so it is shown in a terminal only; over SSH, use `ssh -t`. Nothing was changed"
            );
        };
        Ok(webhook::set(stack, machine, &sign)?)
    }
}
