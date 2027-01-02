# Design: Orcargo, a small hosting panel with a safe update

- **Status:** Accepted on 2026-12-25. Stages 0 to 4 and `deploy` are built. What comes next: [roadmap.md](roadmap.md).
- **This repository is public.** Keep product names, addresses, clients and real settings out of it, this page included.

## In one sentence

Orcargo is one program that turns a server or a laptop with Docker into a small hosting panel: it puts apps online from an
image, a Compose file, a ready-made app or a Git repository, and gives every one of them an update that is checked, backed
up, written down and honest about failure.

Today it checks, runs and updates stacks that already exist. The [roadmap](roadmap.md) leads to the rest.

## Decided by the owner

| Decision | Meaning |
|---|---|
| The repository is emptied and gets this new purpose | The 2021 toolbox (MariaDB, MongoDB, admin tools) goes; its history stays |
| It is a hosting panel, like Gocker | Decided on 2026-12-25. It will build images, connect to Git and offer ready-made apps. The safe update stays, for every app |
| It may set up and configure Caddy | One container for the machine. Orcargo writes its configuration and never carries traffic itself |
| It connects with Metaphor, and other people can use it for free | It must run without Metaphor and know nothing about our products |
| It watches production servers | Health, disk, memory, backups, certificates |
| It also helps on a laptop | Preparing a deployment, and daily development |
| The web page is built on `backbone-webapp` | The same React base as our other admin apps. The full copy in `webapp/` stays; the panel uses its colours, cards and chips, and has a small sign-in, menu, lists and forms of its own, as those of the base belong to another kind of server |
| The name is Orcargo | Decided on 2026-12-25; it was Mobydock, and nothing of the old name is supported: nobody used it in production. "Moby Dock" is the whale of Docker, and a search for it finds only that. Orca and cargo: the logo is never a whale like Docker's |
| The licence is Apache 2.0 | It was MIT until 0.3.0. It also covers patents, as companies ask for |
| The first alerts go to Telegram | Email comes second |

## Why build it

Updating a real store on one server showed the gap. It takes about eleven commands typed by hand, in an order that
matters, and the store is down from the first to the last. Going back is by hand too. `metaphor deploy` pushes images and
rolls out over SSH, but it does not do stop, back up, migrate, start.

## What it is not

- **Not a proxy of its own.** It will set up one Caddy container for the machine and write its configuration. Visitors never
  pass through Orcargo.
- **Not a backup format.** It runs the backup and restore commands of an app; later it also decides when, and proves that they work.
- **Not a second Docker.** An app is a Compose file, an env file and `orcargo.yaml` in a folder. They work without the panel.
- **Not a cluster.** One Orcargo looks after one machine. A panel may later show several; each keeps its own rules.
- **Not for strangers.** Apps of one panel can reach each other. Do not run apps of people who must not.

It becomes a hosting panel, as Coolify, Dokploy and Gocker (<https://github.com/boracomet/gocker>) are. We take ideas from
their documentation, never code. We read them; we did not run them.

## The commands

| Command | What it does | Changes anything? | Stage |
|---|---|---|---|
| `orcargo init` | Writes a first `orcargo.yaml` from the Compose files of a folder | Adds that file | |
| `orcargo config` | Is the settings file itself right? `--schema` describes it for editors | No | |
| `orcargo check` | Is this machine and its settings ready? Tools, disk, memory, ports, missing settings, a valid Compose file | No | 1 |
| `orcargo status` | Version, state and health of every service, disk, last backup | No | 1 |
| `orcargo update <version>` | Runs the update steps in order and stops at the first failure | Yes | 2 |
| `orcargo rollback` | Goes back to the previous version; with `--to`, to one of the last five of an app from code or an image | Yes | 2 |
| `orcargo follow <app> [on\|off]` | Whether `serve` builds and starts new commits of the app's Git server | Only the choice | |
| `orcargo webhook <app> [on\|off]` | The address where a Git server says "look now", and its secret | Only these two | |
| `orcargo versions` | Lists those five, with the source and the moment of the newest backup with the data of each when known | No | |
| `orcargo install <version>` | The first start on a new server | Yes | 2 |
| `orcargo deploy <version>` | From a laptop: sends the files of a version, and installs or updates on the server | Yes | 2 |
| `orcargo deploy-key` | Prints the line for `authorized_keys` that binds an SSH key to one environment: it may look, and change the version | No | |
| `orcargo history` | Which version ran when, and how each update ended. `--server` asks the server of an environment, adds the deployments from here and says how to recover | No | 2 |
| `orcargo logs` | What the services write, merged by time, with the values of the env file hidden: search with lines around a match, from a time or the last update on, followed through an update. `--server` reads them on the server, which hides them before they leave it | No | |
| `orcargo disk` | What uses the disk of the machine: Docker's totals and the images no container uses. It removes nothing | No | |
| `orcargo export`, `orcargo plan` | Export the declared stack inventory and compare it with a saved snapshot | No | |
| `orcargo hold` | Lets no release change the stack until the hold ends, or shows whether one is in force. `--server` does it from a laptop | A line in the history | |
| `orcargo backup` | Runs the backup command under the update lock and records the result | Writes a backup | 5 |
| `orcargo backups` | Lists the backups that are there, with their version and why one cannot be put back | No | |
| `orcargo restore <name>` | Puts the data back to one of them; the version stays | Yes | |
| `orcargo copies` | Sends the backups to S3 storage after each good one, lists the copies and fetches them | Adds copies in the storage; `fetch` adds files to the backup folder | |
| `orcargo restore-drill` | Puts the newest backup back in a copy beside the stack, looks at it and removes the copy | A copy in Docker, removed after | |
| `orcargo panel backup`, `panel restore` | Puts the data folder of a panel into one sealed file, and brings it back | A new file; the data folder, only where no panel is | |
| `orcargo panel copies` | Gives the panel its storage; `serve` then sends a backup of the panel every day, and the backups of the catalogue apps | Adds copies in the storage; keeps the file with the storage in the data folder | |
| `orcargo watch` | Runs the checks on a schedule and sends an alert when something changes | Sends messages | 3 |
| `orcargo stacks` | The list of stacks of this machine | The list only | |
| `orcargo gateway` | Names for stacks, through one Caddy container; see [addresses](addresses.md) | The gateway and its networks | |
| `orcargo web` | The same in a browser, with start, stop, restart, logs, update and rollback | Yes | 4 |

Every reading command also has `--json`, and exits with code 1 when something must be fixed. The web page and Metaphor
use those same answers, so there is one source of truth. `orcargo logs --json` gives one object for each line, and code 0 also when
no line fits.

In a terminal, `status`, `check`, `config`, `history`, `stacks`, `disk` and `--help` fit its width: a long name of
a stack or a container is shortened in the middle, and what does not fit goes on under itself; words are never left out. A table that has no room
for columns puts each row's details under its first name. A pipe or a file gets plain lines that no width changes, as
programs read them. A terminal that does not say its width is not fitted to. What a change says while it runs is not
wrapped.

The README shows an example. Orcargo always says what it could **not** check: "unknown" is never shown as "healthy".

## The settings file

One `orcargo.yaml` beside the Compose file; the [guide](guide/settings.md) lists what it holds today. The tool is generic, so everything
about a product lives there, per environment: a laptop and a server are rarely checked the same way.

The update steps come in three parts, because what may happen after a failure depends on the part.

`metaphor.deploy.yaml` stays. It says how an image gets from the laptop to the registry and the server. `orcargo.yaml`
says how the server checks and updates itself. The web page can never edit it.

`orcargo init` asks Docker Compose about each file and takes only the names of services from the answer, so no value of a
setting can reach the settings file. What a Compose file cannot tell is left as commented examples with `<...>` in place
of a command: nothing that init writes runs a command. It never writes over an `orcargo.yaml`.

`orcargo config` reads the settings file and nothing else, so it works in an editor's task or a repository's checks. A
mistake in the file is a finding (exit code 1); a file that cannot be read is exit code 2. The schema in `schema/` is
written by hand, and a test fails when it and the types know different settings.

## How an update works

1. Run `check`. Stop if something must be fixed.
2. Write down the current version.
3. Run `before_migrate`: fetch the new images, stop the app, back up.
4. Write down the exact time, then run `migrate`. A restore goes back to this moment: until here only the old version
   wrote to the database.
5. Run `after_migrate`: start the new version.
6. Wait until it is healthy, then record the result, and whether something showed that the version works.

What happens on a failure depends on **where** it fails:

| Fails at | Database | Orcargo does |
|---|---|---|
| Check or image download | Unchanged | Nothing was stopped; the old version still runs |
| Stop or backup | Unchanged | Starts the old version again by itself |
| An image is not the reviewed one | Unchanged | Starts the old version again by itself |
| Migration | May be partly changed | Keeps the app stopped, shows the error and the choices |
| No proof of health is possible, and the change needs one | Unchanged | Nothing was stopped; the old version still runs |
| Start or health check | Changed | Shows the choices; does not go back by itself |
| Ctrl-C | Depends on the place | The same as for a failure at that place |
| Orcargo itself is killed | Depends | `status` says so; run the update again, or go back |

**Running is not working.** A container that stays up for ten seconds says little about the application. Proof is the answer of
`health.url` or `health.command`, or a `healthcheck` of a service that runs the new version; a healthy database is not. Without any,
the history says "not verified", never "worked". `deploy` goes to a server where nobody watches, so it is refused in the review
and once more on the server, before anything changes, unless `health.required` is `false`. Going back is never held up by it: an old version
that only runs is better than none.

**Going back changes the code, not the data.** After a migration, the old code may not work with the new tables. Putting
the database back as well loses every order placed since the backup. So Orcargo explains this and asks; it never decides
it alone.

**A restore first makes a backup of what it is about to lose,** with `backup.command`, after the question and before anything is written
in the history as a change. Without a verified backup nothing changes, and the person must say `--without-backup` to go on. It is made again when
an earlier try did not finish, because people may have used the stack since. What is written between that backup and the first restore step
is in neither; where that matters, the backup command stops the application.

This does not remove the downtime. Where old and new code must not use the same database at once, the application still
stops during an update. What improves is that no step is forgotten and a failure has a clear next step.

## From a laptop

`deploy` only brings files and starts the Orcargo on the server; every rule about updates stays in one place, there.

- **The work does not hang on the connection.** It runs in its own session and writes a log; the laptop only reads that log.
- **Files come from a git tag,** so what runs has a name, and secrets that git ignores cannot go along by accident.
- **The env file goes over once,** as input of `ssh`, never as an argument, and only when the server has none.
- **A first start is asked for by name** (`--first`), and refuses a machine with a container or volume of the stack: a
  guess that is wrong could run on a live database.
- **What will run is reviewed first,** and an agreement holds for that review only (`src/release.rs`). The id is a SHA-256 over what was
  seen, without the time and the sentences. It is made again before the question and after the yes. It needs no age limit,
  because its content is read again each time. `--yes` alone has no earlier review to hold on to.
- **One script reads everything on the server,** with `sh` and `docker` only, and writes no file. The server has the sign-in of the
  registry and the settings. The names of the images are asked from a Compose file that holds only these, so no other value of a
  setting leaves the server. `docker compose config --images <service>` would also name the images of what the service depends on.
- **Not known is said and never guessed,** and stops nothing by itself. What makes a deployment impossible is a failure: a review with one is
  refused by the panel, `--approve` and `--yes`, where nobody could judge it.
- **Digests of a registry are compared with `RepoDigests`,** the digest of the index, and never with the identifier Docker gives an image.
- **The digests are enforced on the server** (`update` and `install` have a hidden `--expect <service>=<digest>`), after
  `before_migrate` and before `migrate`: a difference is then a failure before the database could change. The remaining gap: a later step
  that fetches by name can bring another image, and an older Orcargo does not compare. Both are found after the deployment, not prevented.
- **The steps, the backup and the services come from the git tag,** not from the working copy.
- **A release changes the server as a whole or not at all** (`src/files.rs`). It arrives in a folder of its own,
  `.orcargo/<environment>/deploy/<id>/`, and each part ends with a mark, so a cut connection or a `git archive` that failed
  halfway is noticed. The program of the server then does the rest, with the hidden `--release <id>`:
  1. It reads the settings of the release where they arrived. What it cannot read never gets into its place.
  2. It takes the lock of a change, keeps every file it will touch, and writes down that a switch is open (`switch.json`).
  3. It puts the files into their places, and removes those that only the release before was sent with (`sent.json`).
  4. It checks and begins. Only the start in the history makes the switch count: until then a failure puts the old files back, and
     after a crash the next change does so before anything else.
- **A key for a CI may change the version and send nothing** (`src/deploy_key.rs`). A release brings its own steps and its own Compose file, so
  whoever may send one can run any command on the server; a list of allowed commands would only look safe. With `restrict` and `command=` OpenSSH
  starts Orcargo for every request of such a key. The text of the request is split into words and compared with four known forms, and
  no shell reads any of it. The path of the settings file, the environment and the name of the key stand in `authorized_keys`, not in the request.
  - The steps, the rules, a hold, the backup and the lock are those of `orcargo update` on the server. There is no `--override`, and the proof
    of health is required as for a deployment.
  - `deploy --version-only` sends a SHA-256 over `orcargo.yaml` and the Compose file of the release. When the server has others, nothing begins.
    Other files are not compared.
  - It cannot be reviewed first: the review runs a script on the server, and gives Docker Compose there a file from the laptop. With such a file a
    thief could read the settings.
- **Going back uses the files of the version it goes to.** The start in the history names the folder with the kept files
  (`.orcargo/<environment>/kept/<id>/`). Restoring the database runs with the newer files, which made the backup; then the files change
  back, their settings are read, containers of services that only the newer files have are removed (never volumes), and the old
  version starts. After several tries that did not finish, the kept files are from before
  the first. An update that was not sent by `deploy` has no files to go back to, as before.
- **The env file is never replaced, kept or removed** by a release, and a release may not bring files in `.orcargo/`.
- **The new files are in their places while the check runs,** because the paths in a Compose file count from its folder. The lock is
  held meanwhile; only a command that someone starts by hand at that moment would see them.
- **An Orcargo that cannot do this gets no files.** The review says so, and `--program` sends one that can. It gets its place only when
  its first change began.
- **Whether a deployment still runs is asked by its number,** which is in the command of its process. The number of a process
  alone can belong to another program after a restart.
- **One stack, one server.** Several servers, DNS and firewalls stay out.

## Building an app

`orcargo create` and `orcargo build` use the Dockerfile in the copied code when present. `orcargo.app.yaml` can give a path and stage.
Without a Dockerfile, Railpack builds Node.js, Python, Go and static sites.
[Apps](apps.md#start-from-code-in-a-folder) says how it is used; here is why it is so.

- **The builder is our own container of BuildKit, with a limit on its memory.** `docker build --memory` was tried with a step that takes 900 MB
  and a limit of 256 MB. Docker 27.5 said nothing and let it have all. Docker 29.10 held the limit, but for each step by itself, and steps run
  side by side. A builder with a limit stopped it on both, while another container went on.
- **Railpack already detects the runtime and prepares build steps.** Orcargo pins both images by digest so a tag change cannot replace them.
  Planning runs in the same limited builder as the build, so there is nothing to install on the server. The plan stays outside the code copy.
- **Railpack drops Docker’s build labels.** Orcargo builds to a temporary tag and commits the labels, the chosen port and any start override.
  It verifies them before publishing the version tag. Its package cache is shared across versions of the same app only.
- **The price is a privileged container.** BuildKit needs that to make containers. So it is stopped after every build. After a kill of
  Orcargo itself it stays up until the next build ends.
- **A build that takes too long is ended by stopping the builder.** Ending only the program that asked would let the build go on inside.
- **A step can hide that it was killed.** When it ignores that a program in it ended, the build goes on. So the limit protects the
  machine; it does not prove that a build had enough.
- **A build changes nothing that runs,** so it does not take the lock of the stack, and an update can run beside it. The result is an image
  with a tag that is the version, and the ordinary `install`, `update` and `rollback` do the rest.
- **A build ordered on the page includes permission to start the version.** After the image is ready, the job checks that it is still wanted
  and runs the machine check before it starts. It asks again when the last change is unsettled, since the earlier version would not come back by itself.
- **The images have names that no registry has** (`orcargo-code/<random>`), with `pull_policy: never`. Orcargo only ever writes a tag under that name,
  so a build cannot replace an image of somebody else.
- **The code is copied before the wait for another build,** so the version is the code of the moment it was asked for. The copy is private and
  removed after.
- **The owner’s answers stand in the app’s settings file,** in one line of comment, and the rest of that file and the Compose file are made from
  it. So the answers and the files cannot differ. Before a change Orcargo makes the files again and compares: one that somebody changed by hand is
  not written over.
- **The code’s runtime answers travel with the version** in the image label. Every build writes it, even when the code gives no answers.
  Install and update use the version’s before command and health page in preference to the owner’s answers for those keys. Status and recovery
  use the image named in the env file. When the code supplies a start command, the version tag becomes available after Docker has applied it.
- **The source travels with the image in its own label.** Orcargo writes the commit and title, the name of the uploaded zip file, or an empty
  object. It reads the labels of the available versions together when listing them. A label it cannot read gives an unknown source.
- **A new data folder is moved while the old container still stands.** The volume is filled and backed up first, and only then the container
  is made anew. Until that moment every failure leads back to the container with the data in it. A file (`data-moving.json`) says from the first
  step to the last that this goes on: after a crash two places can hold data, so no start and no update runs before the move is settled.
- **The health page is asked from a container in the network of the app,** as the image of the app may hold no program that can ask. It uses the
  address that the gateway uses, so an app that listens on `127.0.0.1` only is not called healthy.
- **A zip file goes to an address of its own, and is built by a second request.** Every other address takes a little JSON, and that limit
  stays. This one lets in owners only, takes one file at a time, writes it to the disk as it comes and never holds it in memory. The
  second request names the file that was kept, so a name that is refused does not cost sending the file again. A file belongs to who sent
  it, a newer one takes its place, and a start of the panel removes what waits. The password is asked for by the second request, which is
  the one that runs something.
- **A zip file is unpacked as if a stranger made it.** The size is counted while it is unpacked, because what the file says about itself can
  be a lie. Folders count like files, because one short name can stand for hundreds. The files in its list are counted before the list is
  read. A name that leads outside is refused, and links are made last, so no file is written through one. A `.gitignore` is read here and
  not in the builder with its limit, so it may be no link and not be long.
- **A version from the browser is started too,** after a question. In a terminal the next command does that; on the page there would only be one
  more button.
- **Code from a Git server is fetched in a container that gets no folder of the machine.** Git and SSH read what a stranger sends, and
  neither has to be on the machine. The code comes out as a zip file and is unpacked like any other.
- **The key or the token goes in as the input of that container.** So it is no argument and no variable, which others on the machine or
  `docker inspect` could show. Git gives the token only to the server that was named, also when that one points elsewhere. The key or token
  stands in one private file of the app, `git.secret`; a backup of the panel holds it, sealed. The container runs without a log of
  Docker, which would keep a copy of a new key and of the code. An address with a token in it is refused, because addresses are shown.
- **Each GitHub connection has its own private GitHub App.** A panel registers it directly with GitHub. A panel can connect
  several accounts, and each account can give its App access to selected repositories. An App shared by all panels would
  give one key a much wider reach.
- **The App's client ID and private key are sealed together in the panel database.** The seal is bound to the connection number.
  Only the panel and a terminal build can open it. Builds and the Git container get a read token for one repository from
  `git.secret`. GitHub issues it for one hour, which limits what a copy can do. Orcargo renews it before looking for commits
  or ordering a build. Build jobs never need the panel's vault key or passphrase.
- **SSH uses a deploy key for each app.** A key of a person mostly opens all of their repositories and may write.
- **A person agrees to the key of an SSH server once.** To trust it unseen would let somebody in between choose the code that runs here. For
  `https` the certificate says who it is; `http` is refused. The page sends back the fingerprint that the person saw, and the server is
  asked again: another key then means no app and no change.
- **Env files are left out by name and not by content.** A search for secrets would miss some and look like a promise.

## Watching production

Orcargo alerts when a service stops, restarts repeatedly or becomes unhealthy; when the disk is nearly full; when the
last backup is too old; and when a certificate is about to expire. It sends one message when a problem starts and one when
it ends, not one every minute.

A problem counts when two looks in a row see it, and is over in the same way. During an update it is silent. What cannot
be sent waits in a file, so an outage of the network hides nothing; after a crash a message can come twice, never not at all.
The chat, signed webhook and email each have a waiting flag. A destination that fails stops for that look.
Their settings go to `curl` on standard input.

The watcher reads finished changes using a byte cursor in the history and a job-number cursor for failed builds.
It saves the cursors with the waiting lines before it sends. A change line stands in for the problem line
about that event, so a bad update or a later recovery is told once.

**New commits go live through the same way as any other version.** `serve` asks with `git ls-remote` in a container like the one that fetches, at the end
of a look, so that a slow server holds up no alert. A new commit becomes a build of its own program, as one from the page. The commit is written into
`git.commit` before it is built, and by every other fetch too: one that does not work is tried once, not every minute. The choice stands in
`follow.json` with its moment. Whether a person went back since then comes from the history, so it counts wherever they did it. It is read again under
the lock before the new version starts, because a person can go back while it is built. Nobody is asked before the update: whoever switched it on agreed.

**A webhook only says "look now".** Nothing in the message is believed or read: not the commit, the branch or the repository. It wakes the thread of
its app, which asks the Git server as it does every minute, at least ten seconds after the last time; messages in between count as one. So an old
message that is sent again, or a stolen one, can cause a question and nothing else, and a lost one costs a minute. The signature is checked over the
whole body, which is not kept, and a wrong one gets `401`. The messages arrive at a socket of their own (`src/webhook/door.rs`) and not at the port of the
panel: the page and the API are not behind it. See [the gateway](addresses.md#safety).

**What watches a stack also makes its scheduled backups,** because the same program can then tell when one failed or never began. A backup
is a program of its own, as an order of the page is, so it goes on when the panel stops. Each moment of the schedule starts at most one:
the moment is written into `watch.json`, and any backup since then in the history counts. One that is more than an hour late is told and not made
up for, as it can stop an application in the middle of the day. None begins while the last change of the version is not settled, because a
backup command may write over the only good backup. Nothing runs the schedule when nobody watches, so `status` fails then.

A server cannot report its own death. An outside check, such as Uptime Kuma on another machine, is still needed.

Testing that a backup really restores is worth more than checking its age. `orcargo restore-drill` does it, with steps that each product
supplies, because restoring is different for each one. **Orcargo makes the copy, and not the owner's script,** as a mistake there would restore
over the live data:

- The copy is built from a list of what is safe to take over. A new setting of Compose is left out until somebody decided about it.
- Every volume is a new one, and nothing of its definition is taken over: a fixed name or a driver can lead to the real data. A service that
  may write to the machine is refused.
- Its network leads nowhere. A database can send its log to an archive, and a copy must not write into that.
- `COMPOSE_PROJECT_NAME` and `COMPOSE_FILE` make `docker compose` in the steps mean the copy, so the script of the real restore is what is
  tried. A script that names the real containers cannot be held back; the guide says so.
- The name of the project is written down before anything is made, so the next drill removes what a broken one left.

**A copy of the backups goes to S3 with restic,** in a helper container, as Orcargo has no backup format of its own. The rules:

- **Orcargo only adds.** It has no order that removes a copy, so the key on the server needs no right to delete one, and who breaks into the
  server cannot take the copies along.
- **Sending is not a part of the backup.** It has a lock of its own and begins when the lock of a change is free, so a slow line holds up no
  update. A copy that fails is told, and the backup stays a good one.
- **A copy counts when restic ends well and names it.** `status` judges by the history and does not ask the storage.
- **A repository is made only by `init`,** never by sending, or a mistake in the address would quietly begin an empty one.
- **What is fetched arrives apart** and is moved to its place whole. What is there already stays.
- **The image is fixed by its digest,** because it gets the key, the passphrase and every backup.
- **A panel has one storage,** and `serve` sends a backup of the panel there once a day. A catalogue app without a storage of its own uses it
  too. One that failed is tried again each hour, and a problem goes to the destinations of the panel.
- **One passphrase opens everything there.** The backup of the panel is sealed with the passphrase of the storage, so a person has one to keep.
  It is written into the data folder just before it is sent, and removed after.
- **The storage is a private file and not a row in the database:** Docker reads it as a file, and `orcargo copies` in a terminal, which opens
  no secrets of the panel, needs it too. A backup of the panel takes it along, so a panel that is brought back sends again.

## On a laptop

- `orcargo status --env dev`: which services run and which are unhealthy.
- `orcargo check --env production`: compares the production settings file with its example before a deployment, and names
  missing settings without printing any value.
- A practice update on a local copy of the production stack, with the same command the server uses.

Starting and stopping development stacks stays with `metaphor docker`. A second command for it would only confuse.

## How it connects with Metaphor

- `metaphor orcargo <command>` passes the command to the `orcargo` program, from the workspace root or any
  folder in it. It is in `metaphor-cli` after 0.18.0. `metaphor` itself exits 1 for every failure; a script that needs
  the exit codes calls `orcargo`.
- `metaphor deploy push` builds and pushes images; `orcargo deploy` starts them. A release can run one after the other.
- Without Metaphor, people download one file and run it.

## How it is built

- **Rust, one program,** like the other Metaphor tools, following the workspace's Rust rules (NS01 to NS12).
- **It calls the `docker` command** instead of the Docker API. This follows the user's Docker context, and what it runs can
  be copied and run by hand. Both commands answered in under half a second on a development stack.
- **Files for what an app needs, one database for what the panel owns.** The update history and the jobs are plain files beside the
  stack. The list of stacks, and later people and keys, are one SQLite file; see "The data folder" below.
- **SQLite is built in,** so the program stays one file. For Linux, a release compiles it with clang against the headers of the musl
  that comes with Rust.
- **Servers:** Linux on x86-64 and ARM, as one file without other dependencies. The tests pass on ARM Linux in a
  container; a real server has not been tried.

### The data folder

- **An update never needs it.** A test runs an update and a rollback without the folder and with a broken one.
- **The first-run panel has a workspace data folder.** Bare `orcargo` registers the environment the person selected in
  `.orcargo/panel/` and opens the panel there. The shared panel started with `orcargo serve` uses its own configured data folder.
- **Its owner only** (0700, files 0600). One that others can read is refused, not mended quietly.
- **Steps of the schema** are inside the program, each in one transaction. A database of a newer program is refused and left as it is.
- **Several programs may have it open:** WAL, a wait for whoever writes, and every write in one `BEGIN IMMEDIATE` transaction that can
  read and refuse.
- **A stack is added in the terminal,** and its number is given once. Its settings file and every folder above must belong to the
  user or root and be writable by nobody else, checked each time it is read, without exception for shared folders, as `sshd` does.
- **Stored secrets are sealed** with XChaCha20-Poly1305, a new nonce each time, bound to their table, column and row. The key is a
  file in the folder, or comes from `ORCARGO_SECRET` with Argon2id. A sealed known value tells a wrong key before anything is written.
  This protects a copy of the database, not a machine: who can act as the owner of the folder can read the key file.
- **A backup of the folder is one file, always sealed.** It holds the key next to what the key opens, so it is never written in plain:
  a passphrase becomes its key with Argon2id, at a higher cost than for signing in, as somebody with the file can guess without limit.
- **It is one moment of the database,** read in one transaction while others write. It includes the GitHub connections and their
  sealed credentials. It is opened again before it is called made. Going back to 0.20.0 needs a panel backup from before the
  upgrade because the database schema changed.
- **A restore writes over nothing** and only where there is no database, which is written last. Sessions and links do not come back:
  one that was ended after the backup would work again. Accounts and keys do, and the command says so.
- **The archives of apps are left out,** as they may be very large and are files that any program can copy. The command names them.

### People

The rules are in [`panel.md`](panel.md). Those that need no database are in `src/people/`; `src/store/` applies them, and takes the time
from whoever calls it.

- **One change, one transaction** that reads the session and the role of the one who asks again. The methods take the number of a
  session, so a key for programs cannot call them.
- **No password is computed inside a transaction:** the try is counted and written, the password is computed, then the answer is
  written. A gate lets two be computed at once and four wait.
- **Nothing a stranger sends grows the database or removes a count:** wrong tries are counted in a fixed number of buckets, and the
  activity has a limit for each kind.
- **Only one-way hashes are kept** of passwords (Argon2id, with its cost beside it) and of codes, tokens and keys (SHA-256). The
  secret of an authenticator app is sealed, as below.

### Why the commands do not use `backbone-framework`

[`backbone-framework`](https://github.com/faridlab/backbone-framework) is for backend services: an HTTP server, entities,
PostgreSQL, sign-in, queues. It is public and on crates.io, so nothing prevents using it. But the commands run, print and
stop; they have no server, entities or database, and Orcargo must keep working while the database it watches is down.
Its smallest useful crate, `backbone-health`, answers "is this service itself healthy?", which is not the question here.

Stage 3 needed none of it: `watch` is a loop without a server of its own, and systemd keeps its log and starts it again.
Stage 4 needed none either: `web` answers this machine only, with one key, which the standard library does in one small
file. Accounts, or answering a network, would change that; then look again, crate by crate:

| Crate | Possible use | Watch out |
|---|---|---|
| `backbone-health` | Orcargo's own health address | None known |
| `backbone-observability` | Logs of `web` | Turn off the metrics and tracing it does not need |
| `backbone-rate-limit` | Slows down guessing at sign-in | Use its in-memory store, not Redis |
| `backbone-auth` | Accounts, once the page is reachable from a network | Check that it works without PostgreSQL |
| `backbone-core`, `backbone-orm` | Not planned | They bring PostgreSQL and entities |

### Rules the updater keeps

- **An event is written before its action.** A crash or lost connection can then never hide that something was going on.
- **"The database may have changed" sticks.** After a failed migration, a second attempt that fails early must not start
  the old version by itself, and still remembers the last version that worked and the moment to go back to.
- **Going back by itself after the database may have changed is for a stack that asks for it** (`rollback.automatic`), as an app that Orcargo builds
  from code does: there the backup and the steps that put it back are Orcargo's own. The failed update ends in the history first, then the way
  back begins as a change of its own, so a crash in between leaves something that `rollback` can finish. It never follows an attempt that was
  left open: the backup is from before that one, and people may have used the stack since.
- **Going back to a version of choice is for an app that was made in the panel from code or an image.** Only what ran well is offered, and only
  while the last change is settled. A person says each time whether the data stays or goes back; with a choice missing, nothing happens. When the
  version does not work on the data of now, the one before starts again: no step touched its data. After data was put back, only a
  person decides. The history names the backup, so a plain `rollback` goes on with the same one after a failure.
- **Only images that Orcargo built for this very app are removed,** by name, after an update that ended well: those that ran before the last five
  versions, and those that never ran and were built before all that stay. While fewer than five ran, all stay. `docker image rm` runs without force, so
  Docker keeps one that a container uses.
- **The version lives in the env file only.** A variable of the same name in the shell would win over the file, so
  Orcargo refuses to start then.
- **A backup is put back only under the version that made it.** Its version comes from the history; what is not certain is refused. The list is
  read again after the question and the safety backup, and the chosen one must still be there with the same time.
- **A restore that did not end well sticks too,** until a restore or a change of the version succeeds. No new version is taken meanwhile, and
  a backup made after it is not offered, as it may hold half of the data.
- **A new backup gets a second of its own.** Times and file names hold seconds, so Orcargo waits until the second of the newest backup is
  over. Otherwise a script that finds its file already there would let an old backup pass for the new one.
- **A step has no time limit.** Stopping a slow migration halfway does more harm than waiting.
- **The machine of the stack decides which release it takes,** by the settings that are in force there before a release puts its files down, and
  by those of the release as well. A release can so make a rule stricter for itself, never looser. Settings in force that cannot be read refuse
  every release. The review on the laptop says the same earlier, and is not what holds.
- **A hold and the rules stop only what brings a version:** `update`, `install`, and with them `deploy`. Going back, a restart and a backup are
  never refused by them. They are asked before the question and once more after it, as somebody can hold releases in between.
- **What is let through is written down,** with the reason and what spoke against it, in the same event that starts the change. A reason that
  was not needed is not.
- **They are no wall against who has a shell there.** Whoever can write the folder can change its settings. They stop mistakes, and leave a trace.

## Safety rules

1. It never prints a secret, also not in errors, logs or JSON. The [guide](guide/good-to-know.md) says exactly what is hidden.
2. It never deletes a volume, and has no "clean everything" command. The only data it removes are older backup archives that its own script
   made for a catalogue app, and only after an owner chose how many stay.
3. The repository is public: no product names, addresses, clients or real settings in code, tests or examples.
4. The web page listens on `127.0.0.1` only and wants a key; an SSH tunnel reaches it. Access to Docker is in practice full
   control of the server, so the page can order only what "Rules the page keeps" allows.
5. One update at a time: a lock stops two people from updating the same stack together.

## Stages

| Stage | Contents | Finished when |
|---|---|---|
| 0 | Tag the old content, empty the repository in a normal commit, set up the Rust project | The old files can still be read at the tag |
| 1 | `check`, `status`, `--json` | Both work on two real development stacks, and a stopped or unhealthy service is reported |
| 2 | `update`, `rollback`, `history` | On a local copy of a production stack, an update works, and a forced failure in each row of the table above ends as described |
| 3 | `watch` and alerts | A stopped service and an old backup each send one message, and one more when fixed |
| 4 | Web page | Every button does its work on a real throwaway stack, failures included, on phone and desktop |

Stage 1 comes first because an update relies on its checks. What comes after stage 4 is in the [roadmap](roadmap.md).

## The web page

The first page only showed what `status` prints. That was not worth a program that keeps running, so it became the place for daily
work: one page for the stacks of a machine, where a person sees a problem and does something about it.

| A person wants to | The page | Proven by |
|---|---|---|
| see what is wrong | Services, machine, application; what is old or was not checked never looks good | `App.test.tsx`, `tests/panel.rs` |
| find out why | The log of a service: followed or paused, filtered, copied, up to 2000 lines | `a_log_is_in_order_and_without_secrets` |
| get it working | Start, stop, restart; nothing starts while an update is unfinished | `nothing_starts_by_hand_while_an_update_is_unfinished` |
| bring a new version | The same code as `orcargo update`, line by line, with its question | `an_update_asks_first_and_only_the_right_answer_counts` |
| get out of a failed update | Go back, and choose what happens to the database | A walk on a throwaway stack |

### Rules the page keeps

- **A key, not a password.** Whoever can use Docker controls the machine, and other accounts of a machine can reach `127.0.0.1`.
  The key is 32 random bytes, new at every start, in a file only its owner reads. It travels in a header, never in a cookie: browsers share cookies
  between all ports of `localhost`, and send them along when another website asks.
- **The key reaches the browser after a `#`,** which browsers do not send to a server; the page then takes it out of the address.
- **Only the name `127.0.0.1`.** Another website can point its own name at that address, so a request for any other name is
  refused. So is `localhost`: it can also mean `::1`, where another program may listen and would get the key.
- **At most 32 requests at a time,** so that a program that only opens connections cannot take what a running update needs. At
  most 24 of them may be callers without the key. When one more comes, the one of those that waited longest is closed: who has
  the key still gets in.
- **One request for each connection,** at most 16 KiB with its headers, sent within five seconds. Only a zip file with code may be larger and
  slower, after its headers proved who sends it. An answer that nobody reads is
  given up.
- **One way in.** One place decides from the headers who asks, and one table says who may call which address. An address that
  is not in the table is refused, and the body of who is not let in is never read.
- **A change comes as JSON and from our own page.** `POST`, `PUT`, `PATCH` and `DELETE` need `Content-Type: application/json`
  (`application/zip` for the one address that takes a file, which is a type that a form of another website cannot send either),
  and an `Origin`, when there is one, must be `http://` and the `Host`. No answer allows another website anything (no CORS).
- **No free command.** The page sends one of a few orders. A name must belong to the stack, a version must look like one, and the
  steps come from `orcargo.yaml`. An owner with a fresh password can set the command before a start for an app from code. The code they send
  can also supply that command in `orcargo.app.yaml`. It runs in the app’s own image, where that owner’s code runs anyway.
- **The page has no updater of its own.** `update` and `rollback` run the same code as in a terminal, under the same lock.
- **A question belongs to one change.** An answer names both, so a late click cannot answer the next question.
- **An old answer never looks good,** and no button works on top of one. After a change the stack is looked at again first.
- **Two pages cause one look.** A look runs Docker and the commands of the stack, so an answer is shared for five seconds,
  unless a change began or ended meanwhile.

### How a change runs

Every order of the page is a program of its own, `orcargo job`, which `web` starts in its own process group. So Ctrl-C, a closed
terminal or a crash ends the page and not a migration.

- **One file for each change,** `.orcargo/<environment>/jobs/<number>.jsonl`, readable by its owner only: the start with its time,
  every line shown, every question, and the end. `web` writes the start before the program exists, so nothing happens unseen.
- **The program holds its file locked while it lives,** from the moment the file is made. A file without an end that nobody holds is a
  change that was interrupted. This needs no process numbers, which a system uses again.
- **An answer is a file too,** made only once, so two pages cannot answer the same question differently. A page that starts later can
  still answer.
- **Start and restart keep the stack lock while waiting.** They use the Docker state of the selected services for up to `health.wait`.
  When a service has no health check, it must run for ten seconds without restarting.
- **The page only reads the files.** Two pages, or a page after a restart, show the same.
- The last 50 deployments and the last 50 other changes are kept, with at most 50,000 lines each. The history of versions stays a file
  of its own, because an `update` in a terminal has no such file.
- **A deployment from a terminal writes the same file,** so the page can follow it. Its questions are answered in the terminal only: it
  never reads an answer file, and the page is refused. When the file cannot be written, the terminal says so once and goes on.

### One history of deployments from two places

The server writes down what it did, and this machine what it sent. `src/timeline.rs` reads both.

- **A number joins them, never the time.** A deployment gives its number to the server, which writes it into its history. Clocks differ,
  and one version may be tried twice, so without the same number both records are shown.
- **The server says how it ended.** A connection that was lost here proves nothing about the work there.
- **"Running" needs the lock.** A record without an end is running only while the lock of the stack is held, else it was interrupted;
  when the lock cannot be looked at, it is unknown.
- **The last attempt and the version that works are two facts.** An update can fail while the version before serves everybody.
- **The ways to recover come from what is written down,** and only those that the command would accept. Nothing runs by itself; a choice
  says from which moment data would be lost.
- **A restore drill writes its start and its end into the history.** No record means only that: a drill may be older than the records.

A backup that is ordered on the page runs the same way: the order has no fields, so the command is the one of
`orcargo.yaml`. After a backup or an update of a catalogue app that was made and verified, the older archives
go when an owner chose a number to keep; [apps](apps.md#keep-only-the-newest-backups) says what never goes.
A build is written down the same way. The order names a version, and the code is the zip file that was sent before it.

### One program for every stack

`orcargo serve` is the same server with the stacks of the list, and the alerts.

- **The list is read again every five seconds,** and every settings file with it, with the check of who may write it. A stack keeps
  its number. One that cannot be used stays on the page with why.
- **One thread watches one stack** and sleeps between two looks. One that hangs holds only itself; one that panics is tried again
  half a minute later. What a panic says is not written, as it may hold a value of a setting.
- **The page asks about one stack at most eight times at once,** so a stack whose programs hang cannot take every place.
  With accounts it is four, and two of one person. Only what runs programs of the stack counts. The page asks those one
  after the other from one tab: how it is and what it uses in one row, a log or a check beside them, so it never waits for them.
- **One thing answers "who is this?"** (`http::Identity`): `web` with its key, `serve` with its accounts (`src/accounts/`): a
  bearer that starts with `orc_` is a key, anything else a session. Each request opens its own connection to the database, which
  costs about a tenth of a millisecond.
- **The entry decides once who may call an address** (`src/http/rules.rs`), also that whoever must set up an authenticator app
  does nothing else. What is about one person, the store checks again inside its transaction.
- **A connection is not work.** Up to 256 may wait to be read; the oldest makes room, and taking them never waits. A place of
  the 32 is taken when a request is all here and it is known who asks, and held until its answer is written.
- **What strangers ask takes none of those places,** and at most eight run at once, apart for `hello`, signing in and links, so
  that strangers who make the panel compute passwords do not take the places of who is signed in. `hello` needs no place and no
  database once there are people. A request with a link that waits or a known browser is looked up first (one read) and then
  treated as of somebody signed in.
- **One person holds at most 8 places, their keys at most 4 of them.**
- **One panel for one data folder.** `serve` holds `serve.lock` and writes its port in it, which the terminal commands read.
- **A finished change is read from its file once;** the activity keeps its summary as long as the file keeps size and time.
- **It can take its port from the system** (`LISTEN_PID`, `LISTEN_FDS`), only a socket that listens on `127.0.0.1`. Which of the
  two opened the port is a value of its own (`serve::Port`), because sessions must end when the program opened it itself.
- **`problems` reads what the watching program wrote down** and asks Docker nothing. It says `on`, `behind`, `paused` (a change
  runs), `off` (nobody watches, so nothing is known) or `unset`. Only what is watched has problems in it.
- **An app made in the panel is watched because it is one,** not because of a `watch` part in its generated files: those
  files stay as the app's source made them, and an app made before this rule is watched too. Its destinations are kept in one sealed row of the
  database. An owner sets them on the page, and the thread that watches reads them before every look. With no destination the
  app is watched all the same and `problems` says `"told": false`. A stack that was added in the terminal uses only the
  `watch` part of its own file.
- **`SIGTERM` and `SIGINT` end it.** A change is a program of its own in its own process group and goes on. A message that was not
  sent waits in its file.
- **Text of programs has a type of its own** (`ProgramText`). One place decides for an answer whether it is written or replaced by
  "The details are for operators.", which is what a viewer gets.
- **A change writes down who asked,** in the first line of its job file and in the history; an answer, who gave it. A key for
  programs answers only the questions of its own changes.

`serve` also keeps the gateway up to date, on a thread of its own: it follows `docker events` and applies what changed
([addresses](addresses.md)). With nothing new it asks Docker once a minute, with four commands (`ps`, `inspect`,
`network inspect`, and one inside the gateway), and Compose once in five minutes for each stack that has a name. A gateway
that is down or a stack that is slow holds up nothing else. On a public gateway it also asks DNS, once a minute, about each
name that waits for a certificate, on a thread of its own.

### Starting with the machine

`orcargo service` writes the files of systemd or launchd, marked as its own, and touches no other.

- **What a service runs can only be replaced by who runs it, or root** (`trust::kept`, the rule for settings files, followed
  through every link). Else another user of the machine would get that user's rights, root's included.
- **A socket unit holds the port,** and the service restarts without a last try: systemd closes the socket of a service that it
  gave up on. Five seconds between two starts keep a broken one cheap.
- **`KillMode=process`** (launchd: `AbandonProcessGroup`) leaves a running change alone.
- **No sandboxing settings.** The commands of a settings file run from the panel and must do what they do in a terminal: write
  anywhere their user may, use `/tmp` together with Docker, and use `sudo`.
- **The taking over of the socket is the `listenfd` crate,** which holds the unsafe code that turns a file number into a socket.

### How the page is built

- The server is in `src/http/`: `axum` for the routes, on `hyper`, on one thread of `tokio`. What runs Docker runs on threads of
  its own, so a slow Docker holds up no other request. The addresses are under `/api/v1/`. There is no TLS code.
- The built files are committed in `webapp/page/` and go inside the program, so a server needs one file and building it needs
  no Node.
- **`webapp/` is a copy of `backbone-webapp`,** decided by the owner on 2026-12-25. That base is private, so the copy came
  without its history, and without product names and the parts made for one product. Check the same when taking over a newer base.
- **One page, two doors.** It asks `hello` first: the page of `web` wants its key, the panel of `serve` a person
  (`webapp/src/orcargo/Root.tsx`). One view of a stack serves both; for a viewer it offers nothing that changes something and
  asks for no text of programs.
- **The panel keeps two things in the browser,** the session and the token that says this browser signed in before. The code of
  a link is taken out of the address at once and held in memory only. Where the person is stands after `#/`, so a reload stays
  there.
- **The server decides, the page follows.** A button that a role may not use is not shown, but the server refuses it all the
  same. The page asks who it is every 15 seconds and after every refusal; `401` goes back to sign-in, and an act that needs the
  password again is sent once more after it was given.
- **It asks for little.** At most five requests are on the way at a time, nothing is asked while the tab is hidden, and a
  `429` is waited out as told. A `503` keeps the session; signing in and a link are tried again by themselves for 15 seconds.
- **The page has the look of the base, and two things of its own,** decided by the owner on 2026-12-27. The colours, card
  and chips come from the base. Orcargo adds one accent colour, a deep sea blue-green (`--oc-accent` in
  `webapp/src/orcargo/brand.css`), for the main button, the place in the menu, the focus ring and the part of a line that
  is done. It is never a state: good, warning, failed and running keep their own colours, and each has a shape and a word as
  well. And the page brings its own font, Inter, as one file with Latin letters only (`webapp/page/app.woff2`); other scripts
  fall back to the font of the system. The program serves that file itself, and the rule for the browser allows fonts from the
  page's own address only (`font-src 'self'`), so the page still asks nothing of the internet.
- **The logo** is drawn into the page (`webapp/src/orcargo/Logo.tsx`) from the files in `assets/logo/`, one drawing for a light
  page and one for a dark. The icon of the tab is written inside `index.html`, as the rule for the browser allows no picture
  from an address (`img-src data:`). When the logo changes, change these two and build the page again.
- **One motif, a line with marks:** the menu, the stages of a change and the activity are drawn with it. A stage is shown only
  when the output of the change or the history says it; the page never guesses how far a change is.
- **The menu asks once more:** the panel reads the activity every 30 seconds on every screen, to say in the menu whether a
  change runs. The base expects the
  sign-in and list endpoints of a backbone service; nothing of that is in the built files.

## Risks

| Risk | Answer |
|---|---|
| The tool delays the products that need it | Stage 4 can wait; written update steps keep working without Orcargo |
| A bug in the updater harms a real server | Practise every failure on a local copy first; a backup always comes before a migration |
| The panel grows faster than its safety | Every new way to change an app goes through the file of the change, the lock and the history |
