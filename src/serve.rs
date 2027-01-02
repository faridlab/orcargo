//! `orcargo serve`: the page and the alerts for every stack of the list, in one program.
//!
//! The list is read again while it runs. Every watched stack has a thread of its own, so one that
//! hangs, breaks or panics stops nothing else. Every thread sleeps until there is something to do.

use std::io::{self, Write as _};
use std::net::TcpListener;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::accounts::Accounts;
use crate::act;
use crate::addresses::AddressBook;
use crate::asker::Asker;
use crate::config::Stack;
use crate::copies;
use crate::follow;
use crate::http::{self, Identity};
use crate::job;
use crate::lock;
use crate::machine::Machine;
use crate::panel::{Launch, Panel, Site};
use crate::panel_copies;
use crate::stacks::{self, Listed};
use crate::store::{Number, Store, StoreError};
use crate::text::ProgramText;
use crate::watch::{self, Watcher};
use crate::webhook;
use crate::webhook::door::{Door, Wake as Knock};

/// How often the list and its settings files are read again.
pub const REREAD: Duration = Duration::from_secs(5);
/// The time between two looks at an app made in the panel.
pub const APPS_EVERY: Duration = watch::EVERY;
/// How long a stack that cannot be watched waits for the next try.
const RETRY: Duration = Duration::from_secs(30);
/// How long the alerts may take to finish what they do when the program is told to stop. A message
/// that was not sent waits in its file for the next start.
const LAST: Duration = Duration::from_secs(3);
/// The least time between two questions to the Git server of an app. Messages that come sooner are answered together.
const APART: Duration = Duration::from_secs(10);

/// What `serve` needs besides its socket and the answer to "who is this?".
pub struct Options {
    /// The data folder that holds the list.
    pub data: PathBuf,
    /// How often the list is read again.
    pub reread: Duration,
    /// How a change is started.
    pub launch: Launch,
    /// The accounts, when people sign in here.
    pub accounts: Option<Arc<Accounts>>,
    /// Who opened the port.
    pub port: Port,
    /// What runs when it is told to stop, before its port closes.
    pub stopping: Box<dyn FnOnce() + Send>,
    /// Keeps the gateway up to date, on a thread of its own.
    pub gateway: Option<Gateway>,
    /// The names of the stacks, as the page asks for them.
    pub addresses: Option<Box<dyn AddressBook>>,
    /// The time between two looks at an app made in the panel; [`APPS_EVERY`] outside of tests.
    pub apps_every: Duration,
}

/// How the apps made in the panel are watched: their settings files do not say it.
#[derive(Clone)]
struct Apps {
    /// The time between two looks.
    every: Duration,
    /// Where the panel keeps its destinations.
    accounts: Option<Arc<Accounts>>,
}

impl Apps {
    /// The destinations used by the panel and its apps.
    fn destinations(&self) -> Result<crate::destinations::Destinations, String> {
        self.accounts.as_ref().map_or_else(
            || Ok(crate::destinations::Destinations::default()),
            |accounts| accounts.alert_destinations(),
        )
    }
}

/// What the thread of the gateway wakes up for, besides the time.
#[derive(Debug, PartialEq, Eq)]
pub enum Wake {
    /// Docker said that a container or a network came or went.
    Happened,
    /// The program that says so has ended.
    Ended,
    /// `serve` stops.
    Stop,
}

/// Runs until it is woken with [`Wake::Stop`]. It gets what wakes it, how to wake itself, and where
/// to write what it did.
pub type Gateway =
    Box<dyn FnOnce(&mpsc::Receiver<Wake>, &mpsc::Sender<Wake>, &mut dyn FnMut(&str)) + Send>;

/// Who opened the port that is served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Port {
    /// The system did, and keeps it while this program is down.
    System,
    /// This program did. While it was down, another one could have held the port and received what a
    /// browser sent.
    Own,
}

/// Serves the page on a socket that already listens, and watches the stacks, until the program gets
/// `SIGTERM` or `SIGINT`. A change that runs is a program of its own and goes on.
///
/// # Errors
/// When the server cannot start.
pub fn run<M>(
    listener: TcpListener,
    identity: impl Identity,
    options: Options,
    machine: impl Fn(&Stack) -> M + Send + 'static,
) -> io::Result<()>
where
    M: Machine + Send + Sync + 'static,
{
    run_panel(listener, identity, options, machine, true, None)
}

/// Serves the local workspace panel without starting alert listeners.
///
/// # Errors
/// When the panel cannot start.
pub fn run_workspace<M>(
    listener: TcpListener,
    identity: impl Identity,
    options: Options,
    settings: Option<PathBuf>,
    machine: impl Fn(&Stack) -> M + Send + 'static,
) -> io::Result<()>
where
    M: Machine + Send + Sync + 'static,
{
    run_panel(listener, identity, options, machine, false, settings)
}

fn run_panel<M>(
    listener: TcpListener,
    identity: impl Identity,
    options: Options,
    machine: impl Fn(&Stack) -> M + Send + 'static,
    watch: bool,
    settings: Option<PathBuf>,
) -> io::Result<()>
where
    M: Machine + Send + Sync + 'static,
{
    let Options {
        data,
        reread,
        launch,
        accounts,
        port,
        stopping,
        gateway,
        addresses,
        apps_every,
    } = options;
    let apps = Apps {
        every: apps_every,
        accounts: accounts.clone(),
    };
    // Before the first request is answered: another program could have held the port while this one
    // was down, and received the sessions that browsers sent.
    if let Some(accounts) = &accounts {
        accounts
            .start(port == Port::Own)
            .map_err(io::Error::other)?;
    }
    let panel = Panel::listed(Vec::new(), &machine, launch)
        .names_in(data.clone())
        .workspace(settings);
    // A workspace panel watches nothing, so its apps do not count as watched there.
    let panel = if watch {
        let apps = apps.clone();
        // What cannot be read counts as nobody.
        panel.telling(Box::new(move || {
            apps.destinations().is_ok_and(|to| to.any())
        }))
    } else {
        panel
    };
    let panel = Arc::new(match addresses {
        Some(addresses) => panel.with_addresses(addresses),
        None => panel,
    });
    let (stop, stopped) = mpsc::channel::<()>();
    let supervisor = {
        let panel = panel.clone();
        std::thread::Builder::new()
            .name("alerts".to_owned())
            .spawn(move || {
                let apps = watch.then_some(apps);
                supervise(&data, &panel, &machine, reread, apps.as_ref(), &stopped);
            })?
    };
    let gateway = gateway
        .map(|follow| {
            let (tell, wake) = mpsc::channel();
            let own = tell.clone();
            std::thread::Builder::new()
                .name("gateway".to_owned())
                .spawn(move || follow(&wake, &own, &mut |line| log(&format!("gateway: {line}"))))
                .map(|thread| (tell, thread))
        })
        .transpose()?;
    let result = http::serve_until_signal(listener, panel, identity, accounts, stopping);
    drop(stop);
    if let Some((tell, thread)) = gateway {
        // It has ended already when nobody listens.
        drop(tell.send(Wake::Stop));
        // It stops the program it follows; a command of Docker that hangs is not waited for.
        finish(&thread);
    }
    // It ends every watcher before it ends itself. Its panic was written by the hook.
    drop(supervisor.join());
    result
}

/// Waits a little for a thread that was told to end.
fn finish(thread: &JoinHandle<()>) {
    let until = Instant::now() + LAST;
    while !thread.is_finished() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What the thread of a stack wakes up for, besides the time.
#[derive(Debug)]
enum Signal {
    /// A Git server says that there is something new.
    Commits,
    /// The stack is gone or changed, or `serve` stops.
    Stop,
}

/// The thread that watches one stack.
struct Watching<M> {
    site: Arc<Site<M>>,
    tell: mpsc::Sender<Signal>,
    thread: JoinHandle<()>,
}

impl<M> Watching<M> {
    fn end(&self) {
        // It has ended already when nobody listens.
        drop(self.tell.send(Signal::Stop));
    }
}

/// The door for the messages of Git servers, on a thread of its own.
struct Doorkeeper {
    door: Arc<Door>,
    /// Dropped to end it.
    stop: tokio::sync::oneshot::Sender<()>,
    thread: JoinHandle<()>,
    /// The apps whose webhook could not be read, which is said once.
    said: Vec<Number>,
}

impl Doorkeeper {
    fn new<M: Machine + Send + Sync + 'static>(data: &Path, machine: M) -> Option<Self> {
        let door = Arc::new(Door::default());
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let (theirs, data) = (door.clone(), data.to_owned());
        std::thread::Builder::new()
            .name("webhooks".to_owned())
            .spawn(move || {
                // Without it new commits are found by the look of every minute.
                if let Err(error) = theirs.serve(&data, move || machine.now(), stopped) {
                    log(&format!("no webhook is taken: {error}"));
                }
            })
            .map(|thread| Self {
                door,
                stop,
                thread,
                said: Vec::new(),
            })
            .inspect_err(|error| log(&format!("no webhook is taken: {error}")))
            .ok()
    }

    /// Opens the webhooks of the apps that are watched now, and closes every other.
    fn keep<M: Machine + 'static>(&mut self, watchers: &[Watching<M>]) {
        let mut open = Vec::new();
        for one in watchers.iter().filter(|one| one.site.managed) {
            let Ok(ready) = &one.site.ready else { continue };
            match webhook::of(&ready.stack, &ready.machine) {
                Ok(found) => {
                    self.said.retain(|number| *number != one.site.number);
                    let tell = one.tell.clone();
                    // Nobody listens when the app is gone meanwhile.
                    let wake: Knock = Box::new(move || drop(tell.send(Signal::Commits)));
                    open.extend(found.map(|found| (found, wake)));
                }
                Err(error) if !self.said.contains(&one.site.number) => {
                    log(&format!("{} {}: {error}", one.site.number, one.site.name));
                    self.said.push(one.site.number);
                }
                Err(_) => {}
            }
        }
        self.door.set(open);
    }

    fn end(self) {
        drop(self.stop);
        finish(&self.thread);
    }
}

/// Reads the list again and again, and keeps one watcher for every stack that wants one.
fn supervise<M>(
    data: &Path,
    panel: &Arc<Panel<M>>,
    machine: &dyn Fn(&Stack) -> M,
    reread: Duration,
    apps: Option<&Apps>,
    stopped: &mpsc::Receiver<()>,
) where
    M: Machine + Send + Sync + 'static,
{
    let mut watchers: Vec<Watching<M>> = Vec::new();
    let copier = apps.and_then(|apps| {
        let own = panel_copies::own(data);
        let machine = machine(&own);
        let (panel, apps) = (panel.clone(), apps.clone());
        let (stop, stopped) = mpsc::channel();
        std::thread::Builder::new()
            .name("copies".to_owned())
            .spawn(move || copy_until(&own, &machine, &panel, &apps, &stopped))
            .map(|thread| (stop, thread))
            .inspect_err(|error| log(&format!("no copies are sent: {error}")))
            .ok()
    });
    let mut doorkeeper = apps
        .is_some()
        .then(|| Doorkeeper::new(data, machine(&panel_copies::own(data))))
        .flatten();
    let mut said = None;
    loop {
        match read(data) {
            Ok(list) => {
                panel.update(list, machine);
                said = None;
            }
            // What was known stays; said once.
            Err(error) => {
                let error = error.to_string();
                if said.as_ref() != Some(&error) {
                    log(&format!("cannot read the list of stacks: {error}"));
                    said = Some(error);
                }
            }
        }
        // Without it this panel watches nothing.
        if let Some(apps) = apps {
            keep(&mut watchers, &panel.sites(), data, apps, &panel.launch());
        }
        if let Some(doorkeeper) = &mut doorkeeper {
            doorkeeper.keep(&watchers);
        }
        if !matches!(stopped.recv_timeout(reread), Err(RecvTimeoutError::Timeout)) {
            break;
        }
    }
    if let Some(doorkeeper) = doorkeeper {
        doorkeeper.end();
    }
    for watching in &watchers {
        watching.end();
    }
    let copier = copier.map(|(stop, thread)| {
        drop(stop);
        thread
    });
    let until = Instant::now() + LAST;
    while watchers.iter().any(|one| !one.thread.is_finished()) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some(thread) = copier {
        finish(&thread);
    }
}

/// Sends the backup of the panel and what its apps are behind with, until told to stop. A panic ends one try only.
fn copy_until<M: Machine + Sync>(
    own: &Stack,
    machine: &M,
    panel: &Panel<M>,
    apps: &Apps,
    stopped: &mpsc::Receiver<()>,
) {
    let mut watcher = Watcher::of_app(own, machine);
    loop {
        let tried = catch_unwind(AssertUnwindSafe(|| {
            send_copies(own, machine, panel);
            if let Ok(destinations) = apps.destinations() {
                watcher.tell_through(destinations);
            }
            let finding = panel_copies::finding(own, machine);
            for line in watcher.look_only_at(finding.as_ref()) {
                log(&format!("panel: {line}"));
            }
        }));
        if tried.is_err() {
            log("panel: sending the copies broke off");
        }
        if !matches!(
            stopped.recv_timeout(apps.every),
            Err(RecvTimeoutError::Timeout)
        ) {
            return;
        }
    }
}

fn send_copies<M: Machine + Sync>(own: &Stack, machine: &M, panel: &Panel<M>) {
    if panel_copies::due(own, machine) {
        match panel_copies::send(own, machine, Some(Asker::Schedule)) {
            Ok(_) => log("panel: a backup of the panel was sent to the storage"),
            Err(error) => log(&format!("panel: {error}")),
        }
    }
    for site in panel.sites() {
        let Some(ready) = site.ready.as_ref().ok().filter(|_| site.managed) else {
            continue;
        };
        if !copies::behind(&ready.stack, &ready.machine)
            || act::removed(&ready.stack, &ready.machine)
        {
            continue;
        }
        let sent = copies::send(&ready.stack, &ready.machine, Some(Asker::Schedule));
        let line = match sent {
            Ok(_) => "its backups were sent to the storage".to_owned(),
            Err(error) => error.to_string(),
        };
        log(&format!("{} {}: {line}", site.number, site.name));
    }
}

fn read(data: &Path) -> Result<Vec<Listed>, StoreError> {
    match Store::existing(data)? {
        Some(store) => stacks::listed(&store),
        None => Ok(Vec::new()),
    }
}

/// Ends the watchers of stacks that are gone or changed, and starts those that are missing.
fn keep<M>(
    watchers: &mut Vec<Watching<M>>,
    sites: &[Arc<Site<M>>],
    data: &Path,
    apps: &Apps,
    launch: &Arc<Launch>,
) where
    M: Machine + Send + Sync + 'static,
{
    for watching in watchers.iter() {
        if !sites.iter().any(|site| Arc::ptr_eq(site, &watching.site)) {
            watching.end();
        }
    }
    // One that still runs keeps its place: it holds the lock of its stack until it ends.
    watchers.retain(|watching| !watching.thread.is_finished());
    for site in sites {
        let wanted = site.ready.as_ref().is_ok_and(|ready| {
            ready.stack.settings.watch.is_some()
                || (site.managed && !act::removed(&ready.stack, &ready.machine))
        });
        if !wanted || watchers.iter().any(|one| one.site.number == site.number) {
            continue;
        }
        let (tell, told) = mpsc::channel();
        let theirs = site.clone();
        let data = data.to_owned();
        let apps = apps.clone();
        let launch = launch.clone();
        let thread = std::thread::Builder::new()
            .name(format!("watch {}", site.number))
            .spawn(move || watch_one(&theirs, &told, &data, &apps, &launch));
        match thread {
            Ok(thread) => watchers.push(Watching {
                site: site.clone(),
                tell,
                thread,
            }),
            Err(error) => note(site, Some(&format!("cannot start watching: {error}"))),
        }
    }
}

/// Watches a stack until told to stop. What goes wrong is tried again later.
fn watch_one<M: Machine>(
    site: &Site<M>,
    told: &mpsc::Receiver<Signal>,
    data: &Path,
    apps: &Apps,
    launch: &Launch,
) {
    loop {
        // A panic ends this try only. The hook writes where it was.
        let why = catch_unwind(AssertUnwindSafe(|| {
            look_until(site, told, data, apps, launch)
        }))
        .unwrap_or_else(|_| Some("watching broke off".to_owned()));
        let Some(why) = why else { return };
        note(site, Some(&why));
        // The next try asks for new commits by itself.
        if rest(told, RETRY, RETRY, || {}) {
            return;
        }
    }
}

/// Waits this long, and calls `look` meanwhile when a Git server said that there is something new: `apart` after the
/// last time at the earliest, and once for all that was said until then. Whether it was told to stop.
fn rest(
    told: &mpsc::Receiver<Signal>,
    time: Duration,
    apart: Duration,
    mut look: impl FnMut(),
) -> bool {
    let start = Instant::now();
    let until = start + time;
    let mut next = start + apart;
    let mut wanted = false;
    loop {
        let now = Instant::now();
        if now >= until {
            return false;
        }
        if wanted && now >= next {
            wanted = false;
            look();
            next = Instant::now() + apart;
            continue;
        }
        let wake = if wanted { until.min(next) } else { until };
        match told.recv_timeout(wake.saturating_duration_since(now)) {
            Ok(Signal::Commits) => wanted = true,
            Ok(Signal::Stop) | Err(RecvTimeoutError::Disconnected) => return true,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// Looks again and again. Gives nothing when told to stop, else why it cannot watch.
fn look_until<M: Machine>(
    site: &Site<M>,
    told: &mpsc::Receiver<Signal>,
    data: &Path,
    apps: &Apps,
    launch: &Launch,
) -> Option<String> {
    let ready = site.ready.as_ref().ok()?;
    // A stack with a `watch` part keeps its own chat. An app made in the panel has none, and the
    // chat of the panel is asked for before every look, so a change of it counts at the next one.
    let (every, watcher, of_panel) = match &ready.stack.settings.watch {
        Some(own) => match Watcher::new(&ready.stack, &ready.machine) {
            Ok(watcher) => (own.every.0, watcher, false),
            Err(error) => return Some(error.to_string()),
        },
        None if site.managed => (
            apps.every,
            Watcher::of_app(&ready.stack, &ready.machine),
            true,
        ),
        None => return None,
    };
    let back_up = || job::scheduled_backup(&ready.stack, &ready.machine, launch);
    let new_commits = || match &apps.accounts {
        Some(accounts) => follow::look_with(&ready.stack, &ready.machine, launch, |source| {
            accounts
                .renew_github(
                    &ready.stack,
                    source,
                    &ready.machine,
                    crate::github::Need::Look,
                )
                .map_err(|error| error.to_string())
        }),
        None => follow::look(&ready.stack, &ready.machine, launch),
    };
    let mut watcher = watcher.names_in(data.to_owned()).backing_up(&back_up);
    if site.managed {
        watcher = watcher.following(&new_commits);
    }
    let _lock = match lock::hold(
        &ready.stack,
        &watch::lock_file(&ready.stack),
        "another orcargo watches this environment already",
    ) {
        Ok(lock) => lock,
        Err(error) => return Some(error.to_string()),
    };
    note(site, None);
    let mut said = None;
    loop {
        if of_panel {
            // Its containers are gone on purpose, which is no problem to tell.
            if act::removed(&ready.stack, &ready.machine) {
                return None;
            }
            match apps.destinations() {
                Ok(destinations) => {
                    watcher.tell_through(destinations);
                    said = None;
                }
                // Who was told before stays; said once.
                Err(why) => {
                    if said.as_ref() != Some(&why) {
                        log(&format!(
                            "{} {} {}: cannot read whom to tell: {why}",
                            site.number, site.name, site.environment
                        ));
                        said = Some(why);
                    }
                }
            }
        }
        let write = |lines: Vec<String>| {
            for line in lines {
                log(&format!(
                    "{} {} {}: {line}",
                    site.number, site.name, site.environment
                ));
            }
        };
        write(watcher.look());
        if rest(told, every, APART, || write(watcher.look_for_commits())) {
            return None;
        }
    }
}

/// Keeps why a stack is not watched, for the page, and says it once.
fn note<M>(site: &Site<M>, why: Option<&str>) {
    let why = why.map(ProgramText::from);
    let mut trouble = site.trouble.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(why) = why.as_ref().filter(|why| trouble.as_ref() != Some(why)) {
        let Number(number) = site.number;
        log(&format!(
            "{number} {} {}: not watched: {why}",
            site.name, site.environment
        ));
    }
    *trouble = why;
}

/// A log that is gone must not stop the alerts.
fn log(line: &str) {
    drop(writeln!(std::io::stdout(), "{line}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_answered_together_and_not_too_soon() {
        let (tell, told) = mpsc::channel();
        for _ in 0..50 {
            tell.send(Signal::Commits).unwrap();
        }
        let start = Instant::now();
        let mut looks = Vec::new();
        let more = tell.clone();
        let stopped = rest(
            &told,
            Duration::from_millis(700),
            Duration::from_millis(200),
            || {
                if looks.is_empty() {
                    // Said while the Git server was being asked, so it may know more by now.
                    more.send(Signal::Commits).unwrap();
                }
                looks.push(start.elapsed());
            },
        );
        assert!(!stopped);
        assert_eq!(looks.len(), 2, "{looks:?}");
        assert!(looks[0] >= Duration::from_millis(200));
        assert!(looks[1] >= looks[0] + Duration::from_millis(200));
    }

    #[test]
    fn being_told_to_stop_ends_the_wait() {
        let (tell, told) = mpsc::channel();
        let long = Duration::from_mins(5);
        tell.send(Signal::Commits).unwrap();
        tell.send(Signal::Stop).unwrap();
        assert!(rest(&told, long, long, || unreachable!("too soon")));
        drop(tell);
        assert!(rest(&told, long, long, || {}));
    }
}
