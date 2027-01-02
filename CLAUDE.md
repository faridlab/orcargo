# Orcargo

A command that checks, shows and updates Docker Compose stacks. Read `docs/design.md` before changing what it does, `docs/panel.md` before changing who may do what, and `docs/addresses.md` before changing how a stack gets a name.

## Rules

- **This repository is public.** No product names, addresses, clients or real settings in code, tests, docs or commits.
- The workspace setup, stack list and panel commands use the store. Looking at and changing a stack work without it.
- A program is started with `machine::program`, which keeps the passphrase from it.
- Never print the value of a setting. A message of another program goes through `probe::message_of`.
- `check`, `status`, `logs`, `history` and `config` change nothing in a stack; `watch` and `serve` only start a backup that is due by a schedule, and `serve` sends copies to the storage of the panel and starts a build of a new commit where an owner wants that. `follow` writes only that choice, and `webhook` only its address and secret. `service` changes only its own files of systemd or launchd, which hold a mark. `gateway` changes only the container, volume and network that carry its mark, and which networks its container is in. `init` only adds `orcargo.yaml`. `hold` only writes into the history. `backups` and `versions` only read. `copies` adds copies in the storage and, with `fetch`, files in the backup folder that were not there. `create` makes a new app, and `build` changes only its own builder and images named `orcargo-code/…`, and with `--data`, `--before` or `--health` the files of an app from code and where its data is (`src/update/entries.rs`). `panel restore` writes a data folder only where there is no panel. Only `src/update.rs` (with `src/update/`) and `src/act.rs` (start, stop, restart) change one, and `src/deploy.rs` sends files and starts it on a server; read "Rules the updater keeps" in
  the design first, and rehearse a change to it on a throwaway stack. `backup` runs the stack's
  backup command under the same lock and records it in the history. After a finished update of an
  app from code, `src/versions.rs` removes the images of its older versions. After a verified backup or a finished update of a
  catalogue app, `src/retention.rs` removes older archives of Orcargo's own script when an owner chose a number to keep:
  read its rules before changing which archive may go. A managed app is made in a
  fresh private folder. Its variables change its private dotenv file under the stack lock.
  Removal takes a final backup under the lock and removes the exact containers verified for that
  app; an app without a backup command is removed only when the owner says in the request that
  there is no backup. Then the unused networks that Compose made for that app alone go
  (`compose::project_networks`). Its files and volumes stay.
- Something that could not be checked is `Unknown`, never `Ok`.
- A secret never goes into the arguments of a program; `Machine::feed` gives it as input.
- Everything that touches the machine goes through the `Machine` trait, so tests need no Docker.
- The `--json` output is an interface: raise `format` when a field changes its meaning or goes away.
- The page is `webapp/src/orcargo/`; the rest of `webapp/` is a copy of our React base. Rust reads the built files in
  `webapp/page/`, which are committed: run `scripts/page.sh` after a change and commit both.
- `web` and `serve` listen on `127.0.0.1` only, and every answer except the page itself needs a key or a session. A new address goes into the table in `src/http/rules.rs`, and into the table of expectations in `src/accounts/tests/every.rs`. A new order from the page goes into
  `Order` in `src/job.rs`; it never takes a free command, and names only what belongs to the stack. See "The web page" in the design.
- Text of another program in an answer of the API has the type `ProgramText` (`src/text.rs`), so a viewer does not get it.
- Run `scripts/gate.sh` before merging (needs `cargo-deny`, Node and `pnpm`; `CARGO` may name a wrapper).
- `main` needs two results: `gate (ubuntu-latest)` of GitHub, and `gate (macos, local)`, which `scripts/local-gate.sh` sends
  for a pushed commit after every check passed on a Mac. Read a change of somebody else before running it there.
- A release needs `rustup component add llvm-tools` on the computer that runs `scripts/release.sh`.
- A release: raise the version in `Cargo.toml`, add its section to `CHANGELOG.md`, merge, and ask the owner. Then push the tag:
  GitHub builds a draft (`.github/workflows/release.yml`). The owner publishes it, and its `orcargo.rb` goes into the Homebrew tap.

## Where things are

For people: `README.md` (short) and `docs/guide/`. A new setting goes into the table in `docs/guide/settings.md`; a test holds it to the schema.

| File | What |
|---|---|
| `src/config.rs` | `orcargo.yaml`, and its rules |
| `schema/orcargo.schema.json` | The same for editors; a test keeps it the same as `src/config.rs` |
| `src/init.rs`, `src/review.rs` | `init` and `config` |
| `src/store/` | The data folder and its SQLite file: schema steps, the list of stacks, the key of sealed secrets; people, sign-in, links, keys and the activity |
| `src/panel_backup.rs`, `src/panel_command.rs`, `src/store/copy.rs`, `tests/panel_backup.rs` | `panel backup` and `panel restore`: the sealed file with the data folder of a panel, its command line, and one moment of the database. A new thing in the data folder must go into it or be named as left out |
| `src/people/` | The rules about people without files or a clock: names, passwords, roles, waiting times, authenticator codes, tokens |
| `src/secret.rs` | Sealing and opening a stored secret |
| `src/stacks.rs`, `src/trust.rs` | The list of stacks as it is shown; whether a settings file may be believed |
| `src/settings.rs` | The env file: comparing, and hiding values |
| `src/compose.rs` | Reading what Docker Compose answers |
| `src/probe.rs` | Questions both commands ask |
| `src/check.rs`, `src/status.rs` | The commands that look |
| `src/why.rs` | Why a service is not well, from Docker state, health checks and logs |
| `src/disk.rs`, `tests/disk.rs` | `disk`: what uses the disk of the machine, and the last look that the panel keeps. It only reads |
| `src/update.rs` | `install`, `update` and `rollback` |
| `src/restore_points.rs`, `src/update/to_backup.rs`, `src/restore_command.rs` | `backups` and `restore`: which backups are there and which may go back, putting one back, their command line |
| `src/versions.rs`, `src/update/to_version.rs` | `versions` and `rollback --to`: which versions an app from code or an image can go back to, and going there. `versions.rs` also removes the images of older versions after an update: read its rules before changing which one may go |
| `webapp/src/orcargo/EarlierVersions.tsx` | The same from the page: its card and window. The order is `BackTo` in `src/job.rs` |
| `src/interrupt.rs`, `tests/interrupt.rs` | Ctrl-C while a stack is being changed: it is noted, and the change says how things stand before it ends |
| `src/deploy.rs` | `deploy`: the same from a laptop, over SSH |
| `src/files.rs`, `tests/releasing.rs` | The files of a release on the server: they arrive apart, change all at once under the lock, and come back; the test runs the program itself on both sides |
| `src/release.rs`, `src/release/`, `tests/reviewing.rs` | The review of a release before it is sent: `source.rs` reads its Compose file, `look.rs` holds the script that only reads on the server, and the id stands for everything seen |
| `src/history.rs` | What was updated, as events in a file |
| `src/rules.rs`, `src/hold.rs`, `src/hold_command.rs` | Which releases an environment takes, and a hold on them. `rules.rs` decides and touches nothing; the server judges by the settings in force before a release (`config::in_force`) |
| `src/deploy_key.rs`, `src/deploy_key_command.rs` | A key of SSH that may only look at one environment and change its version. `Request` is everything it can ask for; no text of it may reach a shell |
| `src/timeline.rs`, `tests/timeline.rs` | `history --server`: the history of the server and the deployments from here as one, and the ways to recover |
| `src/logs.rs`, `src/logs_command.rs`, `tests/logs.rs` | `logs`: reading, joining, searching and following what the services write; its command line |
| `src/command_list.rs` | Makes `webapp/src/orcargo/panel/commands.json`, the list of the screen Commands, from the command line. After a change to a command: `ORCARGO_WRITE_COMMANDS=1 cargo test command_list`, then `scripts/page.sh` |
| `scripts/pictures.mjs` | Makes `docs/images/` from the built page and invented data. Run it after a change of a screen that is in a picture, and before a release |
| `src/schedule.rs` | When a backup is due, made, failed or missed. It decides; `src/watch.rs` follows it and `job::scheduled_backup` starts one |
| `src/restore_drill.rs`, `src/restore_drill/own.rs` | `restore-drill`: the newest backup in a copy beside the stack. `own.rs` decides what of a service the copy may have; it never takes over a volume, a port or a network |
| `src/copies.rs`, `src/copies_command.rs` | `copies`: the backups in S3 storage, with restic in a helper container. It never removes a copy, and only `init` makes a repository |
| `src/panel_copies.rs` | The storage of a panel: `serve` sends a backup of the panel there every day, and the backups of catalogue apps without a storage of their own |
| `src/accounts/copies.rs`, `src/store/copies.rs`, `webapp/src/orcargo/panel/Copies.tsx` | The same storage from the page: its addresses, who may set it, its card in Settings |
| `src/backup.rs`, `src/retention.rs` | A backup on demand; how many archives a catalogue app keeps, and which older ones go |
| `src/source.rs` | What of a folder goes into a build: never what `.gitignore` names, `.git` or an env file |
| `src/github.rs`, `src/github/`, `src/store/github.rs`, `src/accounts/github.rs` | GitHub App registration, sealed connections, repository lists and short-lived credentials |
| `src/git.rs` | Code from a Git server: which addresses are allowed, the key of an app or its token, the container that fetches. A secret goes only into its input |
| `src/follow.rs` | `follow`: new commits of a Git server go live by themselves. It decides from the choice and the history; `serve` asks at the end of each look, and `job::build_of_commit` starts the build. From the page: `src/accounts/git.rs` and `webapp/src/orcargo/panel/Follow.tsx` |
| `src/webhook.rs`, `src/webhook/`, `src/webhook_command.rs` | `webhook`: the address where a Git server says "look now". `signature.rs` decides and touches nothing; `door.rs` is the socket that only the gateway reaches, and wakes the thread of the app in `serve`. Nothing in a message is used. From the page: `src/accounts/webhook.rs` and `webapp/src/orcargo/panel/Webhook.tsx` |
| `src/uploads.rs`, `src/unzip.rs`, `src/http/upload.rs` | A zip file with code from the browser: where it waits and whose it is, unpacking it as if a stranger made it, and the only address that takes a large body |
| `src/accounts/git.rs`, `webapp/src/orcargo/panel/Git.tsx` | The same from the page: the addresses, and the fields of a Git server. No answer holds a token or a private key |
| `src/accounts/code.rs`, `webapp/src/orcargo/panel/Code.tsx` | An app or a new version from that file: the addresses and the windows |
| `src/build.rs`, `src/build_command.rs` | `create` and `build`: the builder with its limits, one build at a time, the files of an app from code; their command line |
| `src/build_source.rs` | What a version was made from, in a label of its image: the commit and its title, or the name of the zip file. Texts of strangers, so it says what they may hold |
| `src/railpack.rs` | The pinned planner and frontend for code without a Dockerfile, and which plans Orcargo accepts |
| `src/code_file.rs` | `orcargo.app.yaml`: the settings supplied with the code, validation, and the runtime answers put in the image label |
| `src/code_app.rs`, `src/update/entries.rs`, `scripts/demo-code.sh` | What an app from code says about itself (data folder, command before a start, health page) and the files made from that; changing it, with the data that moves into the volume; the rehearsal with a real Docker. A change of a text in these files makes the apps that exist look changed by hand: read them back in the old form too |
| `src/accounts/entries.rs`, `webapp/src/orcargo/panel/Entries.tsx` | The same three answers from the page: the addresses, the fields and the window |
| `src/version.rs` | The version in the env file |
| `src/watch.rs`, `src/telegram.rs` | `watch`: what is a problem, what was told; sending it |
| `src/notice.rs`, `src/changes.rs`, `src/destinations.rs` | The words of alerts, the history and job cursors, and loading destinations from settings |
| `src/alert_webhook.rs`, `src/mail.rs`, `tests/telling.rs` | Address rules and sending signed webhooks and email with curl on standard input; the loopback webhook test |
| `src/alerts.rs`, `src/store/alerts.rs`, `src/accounts/alerts.rs` | Destinations for the panel and its apps: validation, the sealed row and the addresses |
| `src/http/mod.rs`, `server.rs`, `socket.rs` | The server: listening, "who is this?", how many at once, how large and how slow |
| `src/http/entry.rs`, `rules.rs`, `key.rs` | The one way in: the name, the origin, who asks, and who may call what |
| `src/http/api.rs`, `assets.rs` | The routes under `/api/v1/`; the files of the page |
| `src/panel.rs` | What the page asks and orders |
| `src/addresses.rs` | The names of stacks as the page asks for them; `src/gateway/` decides and applies |
| `src/accounts/`, `tests/accounts.rs` | The accounts of `serve`: who asks, the addresses about people, activity. `docs/api.md` shows its shapes, held by a test |
| `src/serve.rs` | `serve`: reading the list again, and one thread that watches each stack |
| `src/gateway/` | Names for stacks. `plan.rs` and `caddy.rs` decide and touch nothing; `docker.rs`, `mod.rs` (one `apply`), `commands.rs`, `follow.rs` (in `serve`), `status.rs`, `way.rs` (leaving a network before an `up`), `leads.rs` (whether a public name leads here) |
| `src/gateway_command.rs`, `src/store/gateway.rs` | `gateway`: its command line; the added addresses and who holds each name |
| `src/inherited.rs` | The socket that the system hands `serve` |
| `src/service/`, `src/service_command.rs` | `service`: the files of systemd and launchd, and its command line |
| `src/asker.rs`, `src/text.rs` | Who asks, and their role; text of programs that a viewer does not get |
| `src/job.rs` | A change from the page: its own program, and the file it writes |
| `src/act.rs`, `src/lock.rs` | Start, stop, restart; one change at a time |
| `tests/reports.rs`, `tests/updates.rs`, `tests/watching.rs`, `tests/deploying.rs`, `tests/panel.rs`, `tests/starting.rs`, `tests/settings_file.rs`, `tests/http.rs`, `tests/serve.rs`, `tests/service.rs`, `tests/inherited.rs`, `tests/gateway.rs` | The commands against a pretend machine |
| `tests/stacks.rs`, `tests/without_store.rs` | The program itself on real folders: the list, and updating without the data folder |

<!-- rust-rules:start (one identical copy in every Rust repo; full text: metaphora docs/handbook/rust-rules.md) -->
## Rust rules (NS01 to NS12)

Every Rust change in this repo follows the twelve Rust rules. The full text, with the reason and
the check for each rule, is the metaphora handbook page
[`docs/handbook/rust-rules.md`](https://github.com/faridlab/metaphora/blob/main/docs/handbook/rust-rules.md).
Cite the code (for example `NS04`) in reviews and commits.

- **NS01 Types carry the meaning:** newtypes and enums for ids, money and states; parse input once, at the boundary.
- **NS02 Never panic on input:** no `unwrap`, `expect`, indexing or unchecked arithmetic on request, file, env, row or message data; return a typed error.
- **NS03 Errors are typed, never swallowed:** `thiserror` in libraries, `anyhow` only in binaries; no `let _ =`, `.ok()` or `unwrap_or_default()` that hides a failure.
- **NS04 Ownership is designed, not appeased:** never add `clone`, `to_vec`, `to_owned`, `Rc`/`Arc`, `RefCell`/`Cell`, `Box`, indices, a split, a lifetime or `unsafe` only to make it compile. `Arc` for state shared across tasks is design, not appeasement.
- **NS05 Unsafe stays in one place:** `#![forbid(unsafe_code)]` by default; any exception lives in one module with `// SAFETY:` on every block.
- **NS06 Pure core, effects at the edge:** domain logic does no database, network, clock or env access; the edge passes those in.
- **NS07 Structure:** one concept per module, private or `pub(crate)` by default, dependencies point inward, generated code and hand code (`*.ext.rs`) kept apart.
- **NS08 Comments and naming:** domain names, comments say why, every public item documented, no session jargon.
- **NS09 Reuse before writing:** search std, current dependencies and the framework first; promote shared code upstream, never copy it.
- **NS10 Dependencies:** each new crate justified, unused default features off, `cargo deny` clean.
- **NS11 Proof, tests, speed:** a fix starts with a test that fails on the old code; a speed claim comes with a measurement.
- **NS12 The CI gate:** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings -W clippy::pedantic`, `cargo test` and `cargo deny check` all pass; every `#[allow]` says why. Adopted repo by repo: until this repo runs it, reviewers enforce it by hand.
<!-- rust-rules:end -->
