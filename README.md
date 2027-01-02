# Orcargo

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo/orcargo-logo-horizontal-dark.svg">
  <img src="assets/logo/orcargo-logo-horizontal-light.svg" alt="Orcargo" height="64">
</picture>

One small program that sits beside a Docker Compose stack, on a server or a laptop. It tells you whether the machine is
ready, how the stack is doing, and brings it safely to another version.

| Command | What it does | Changes anything? |
|---|---|---|
| `orcargo` | Set up or open the panel of the project you are in | Its own panel folder; `orcargo.yaml` if you agree |
| `orcargo setup` | Set up this panel, or add another environment to it | Its own panel folder; `orcargo.yaml` if you agree |
| `orcargo init` | Write a first `orcargo.yaml` from the Compose files of a folder | Adds that one file |
| `orcargo config` | Is the settings file itself right? Needs no Docker and no env file | No |
| `orcargo check` | Is this machine ready? Docker, memory, disk, ports, the Compose file, and settings still missing | No |
| `orcargo status` | How is the stack now? Every service, the disk, the application, the last backup, the certificate, the last update, and whether releases are held | No |
| `orcargo history` | Which version ran when, and how each update ended | No |
| `orcargo logs` | What the services write, in one order and with secrets hidden: search it, follow it, or read it since the last update, here or on a server | No |
| `orcargo disk` | What uses the disk of this machine: Docker's totals, and the images that no container uses, with those a stack still needs | No |
| `orcargo backup` | Make a backup now with your own command, and check that a new one is reported | Runs that command |
| `orcargo backups` | Which backups are there, of which version, and which can be put back now | No |
| `orcargo restore <name>` | Put the data back to one of them, with a backup first; the version stays | Yes |
| `orcargo hold "<why>"` | Hold releases: no new version changes the stack until `orcargo hold --end` | A line in the history |
| `orcargo copies init`, `send`, `list`, `fetch` | Every good backup also in S3 storage, sealed with a passphrase, and getting one back | Adds copies there; `fetch` writes over nothing |
| `orcargo restore-drill` | Prove that the newest backup can be put back: restore it into a copy beside the stack, and look at it | A copy in Docker, removed after |
| `orcargo update <version>` | Check, back up, migrate, start, and wait until the new version is healthy | Yes |
| `orcargo create <name> <folder>` | An app of the panel from the code in a folder, or on a Git server with `--git <address>`: build with a Dockerfile or Railpack within memory and time limits, then start it. `--data`, `--before` and `--health` make its new versions safe | A new app |
| `orcargo build <app> <folder>` | Build a new version of such an app; `orcargo update` starts it, and goes back by itself when it fails | A new image; with a new `--data` the app is started again |
| `orcargo follow <app> [on\|off]` | Whether new commits of an app from a Git server go live by themselves, and switching that | Only the choice |
| `orcargo webhook <app> [on\|off]` | The address where the Git server says that there is a new commit, so that it goes live within seconds. It needs a public gateway | Only the address and its secret |
| `orcargo versions` | The last versions of an app from code or from an image, and which it can go back to now | No |
| `orcargo rollback` | Go back to the version before the last update, or with `--to <version>` to one that `versions` lists | Yes |
| `orcargo install <version>` | The first start on a new server | Yes |
| `orcargo deploy <version>` | From a laptop: send the files of a version, and update or install on the server | Yes |
| `orcargo deploy-key <name> <file.pub>` | On the server: print the line that lets an SSH key only look at one environment and change its version, for a CI | No |
| `orcargo watch` | Look every minute, and tell a Telegram chat, a webhook or email addresses when a problem starts, when it is over, and when a change ends; make the backups of a schedule | Sends messages, and runs your backup command when a time is set |
| `orcargo stacks` | The stacks of this machine: list, add and remove them, or make an app from a Compose file | The list; a new app gets its own folder |
| `orcargo serve` | The panel for every stack of the machine, with accounts, apps and alerts | Yes, when somebody orders it |
| `orcargo setup-link`, `reset-password` | A one-time link for the first account, or for a new password | The accounts of the panel |
| `orcargo panel backup <folder>`, `panel restore <file>` | One sealed file with the accounts, the list, the key and the files of the apps, and putting it back | A new file; a restore only where no panel is |
| `orcargo panel copies init`, `send`, `list`, `fetch`, `stop` | A backup of the panel every day in S3 storage, with the backups of its catalogue apps, and getting one back on a new machine | Adds copies there; `fetch` writes over nothing |
| `orcargo service` | Make `orcargo serve` start with the machine, with systemd or launchd | The service only |
| `orcargo gateway` | Names such as `http://shop.localhost` or `https://shop.example.com` for your stacks, through one Caddy container | The gateway and its networks |
| `orcargo tunnel` | Open a private database port of a server on your laptop, over SSH | No |
| `orcargo preview` | Run the image of a GitHub pull request by itself | Its own containers |
| `orcargo export`, `plan` | Write down what a stack declares, and compare it later | No |
| `orcargo web` | A page in your browser: see, start, stop, update and go back, and read logs | Yes, when you click |

```text
shop  production

  ok    shop-app-1   1.4.0  running  healthy   Up 3 days (healthy)
  ?     shop-jobs-1  1.4.0  running  no check  Up 3 days
  ok    shop-db-1    18     running  healthy   Up 3 weeks (healthy)

  ok    disk         41% used, 59.2 GB free
  ok    address      https://shop.example.com/up answers 200
  FAIL  backup       30 hours ago; it may be at most 26 hours old
  ok    certificate  valid for 61 days more

1 to fix, 1 not checked.
```

A `?` means Orcargo could not tell. It never shows that as good.

![The page of a stack: its services, the machine, and the buttons to update, stop and restart](docs/images/page.png)

`orcargo serve` shows every stack of a machine to people who sign in, each with a role:

![The list of stacks of a panel: the stacks that need fixing first, then those where everything is good, and the menu that says how the work stands](docs/images/panel.png)

| | |
|---|---|
| [![The review of a release: the server, the version, each image with its digest, and what changes in the declarations](docs/images/release.png)](docs/guide/servers.md#what-a-review-tells)<br>**Before a release:** what it changes on the server | [![The window for scheduled backups: every day at two times, and what happens then](docs/images/backups.png)](docs/apps.md#backups-at-fixed-times)<br>**Backups** by themselves, at times you set |
| [![The window that puts the data of a stack back: what is lost, that a backup comes first, and the name to type](docs/images/restore.png)](docs/guide/updates.md#back-to-a-backup-of-your-choice)<br>**Data back** to a backup you choose, with a backup first | [![The log of a service, showing only the lines with the word payment](docs/images/logs.png)](docs/guide/browser.md)<br>**Logs,** followed and searched |
| [![The activity: scheduled backups, updates by a person and by a deploy key, and one update that was taken back](docs/images/activity.png)](docs/guide/serve.md#the-panel-in-the-browser)<br>**Activity:** who did what, and how it ended | [![What uses the disk: how full it is, and what images, containers, volumes and the build cache hold](docs/images/disk.png)](docs/guide/good-to-know.md#what-uses-the-disk)<br>**Disk:** what fills it |
| [![The window for a new app from code: a zip file or a Git server, the data folder, and the command before a start](docs/images/code.png)](docs/apps.md#start-from-code-in-a-folder)<br>**Your code,** from a zip file or a Git server, built and started | [![The list of commands, filled in for one environment and ready to copy](docs/images/commands.png)](docs/guide/serve.md#the-panel-in-the-browser)<br>**Commands,** filled in and ready to copy |
| [![A build on the page: get the code, build, update, wait until healthy, and the new version runs](docs/images/build.png)](docs/apps.md#apps-without-a-dockerfile)<br>**A build,** step by step, also without a Dockerfile | [![The page of an app whose first version did not start: why, and the button to send new code](docs/images/refused.png)](docs/apps.md#start-from-code-in-a-folder)<br>**When it fails:** why, and what to do next |
| [![The card of the code of an app: its Git server, and that new commits go live by themselves](docs/images/commits.png)](docs/apps.md#start-from-code-in-a-folder)<br>**New commits** go live by themselves, with a webhook at once | [![The window that goes back to an earlier version, with the choice about the data](docs/images/versions.png)](docs/apps.md#back-to-an-earlier-version)<br>**Back** to one of the last five versions, without a build |
| [![The window for a new app from code, with the repositories of a GitHub account to choose from](docs/images/github.png)](docs/apps.md#connect-github)<br>**GitHub:** choose a repository, also a private one | [![Two services that need fixing: one whose health check fails, and one that ran out of memory, each with the last lines it wrote](docs/images/why.png)](docs/guide/browser.md)<br>**Why** a service is not well, with its last lines |
| [![The card of the alerts in Settings: a Telegram chat and a webhook are told, email is not set](docs/images/alerts.png)](docs/guide/alerts.md)<br>**Alerts** in a chat, to a webhook or by email | |

The names and numbers in these pictures are invented. It works [on a phone](docs/guide/serve.md#on-a-phone) too.

**It is young.** `update` and `rollback` were rehearsed on a copy of a production stack, failures included, but not yet on a real
server. Rehearse with your own stack first.

## Try it

Run `orcargo` in a project folder to set up or open its local panel.
See the [workspace setup guide](docs/guide/workspace.md).

[examples/demo](examples/demo/README.md) is a small stack to try an update on, one that works, one that never becomes healthy and one whose migration
fails, in about five minutes.

## Install

On Linux or a Mac, with Homebrew:

```sh
brew install faridlab/tap/orcargo
```

On a server, the script compares the checksum of the program and puts it in `/usr/local/bin`, or in `~/.local/bin` when you may not
write there. `ORCARGO_VERSION=0.22.0` before `sh` takes that version.

```sh
curl -fsSL https://raw.githubusercontent.com/faridlab/orcargo/main/scripts/install.sh | sh
```

GitHub builds every file of a release from its tag. With the GitHub command you can check that:
`gh attestation verify <file> --repo faridlab/orcargo`. Only 0.9.0 was built on a maintainer's Mac from its tag, so it has checksums
but no such proof. The Linux program runs on any Linux of its processor.

For an existing binary, see [Check and apply an Orcargo upgrade](docs/guide/upgrading.md).

To build it yourself, with [Rust](https://rustup.rs) 1.99 or newer:

```sh
cargo install --git https://github.com/faridlab/orcargo
```

Building also needs a C compiler, for the SQLite that goes into the program.

It needs `docker` with the Compose plugin, `sh`, `df`, and `curl` for a health address. It runs on Linux and macOS.

What `orcargo serve` costs while it waits:

| | Memory | Of one processor core |
|---|---|---|
| No watched stack (started by systemd; 6 minutes on 64-bit ARM Linux in a container) | 3.9 MB | 0.013% |
| Two watched stacks | 4.6 to 6.7 MB | 0.06%; 0.85% with the `docker` commands it starts |

## Start

```sh
cd your-stack
orcargo init      # writes orcargo.yaml from the Compose files of this folder
orcargo check     # is this machine ready?
orcargo status    # how is the stack?
orcargo web --open
```

`init` changes nothing in your stack. To update with Orcargo, fill in [your steps](docs/guide/updates.md): how to back up, how to
migrate, how to start.

**The commands in `orcargo.yaml` run as you.** Treat that file with the same care as a script.

## Read more

| Page | What is in it |
|---|---|
| [The settings file](docs/guide/settings.md) | `init`, `config`, completion in your editor, and every setting |
| [Apps from the panel](docs/apps.md) | An app from an image, a Compose file or the catalogue: its updates, variables, backups and removal |
| [Updates, and going back](docs/guide/updates.md) | The steps, what happens after a failure, and what your backup must get right |
| [From a laptop to the server](docs/guide/servers.md) | `deploy`, and the first start on a new server |
| [Alerts](docs/guide/alerts.md) | `watch` with Telegram, a webhook or email, as a service of the system |
| [The list of stacks](docs/guide/stacks.md) | `stacks`, the data folder, what to back up |
| [In a browser](docs/guide/browser.md) | What the page can do, its key, and using it on a server |
| [Names for stacks](docs/guide/addresses.md) | `http://shop.localhost`, and `https://shop.example.com` on a server: the gateway, certificates, taken ports, networks, and moving from a proxy of your own |
| [One program for all stacks](docs/guide/serve.md) | `serve`: the alerts and the panel for every stack of the list |
| [People and keys](docs/guide/people.md) | Accounts, roles, keys for programs, and what to do when locked out |
| [GitHub pull request previews](docs/guide/previews.md) | Verify an attested image and run it as an isolated preview |
| [Restore drills](docs/guide/restore-drills.md) | Prove that a backup can be put back, without touching the stack |
| [Copies in S3](docs/guide/copies.md) | Every good backup on another machine too, sealed, and back again |
| [A private database](docs/guide/tunnel.md) | `tunnel`: reach a database on a server that publishes no port |
| [Compare a stack](docs/guide/manifest.md) | `export` and `plan` |
| [From alerts to hotfixes](docs/guide/incident-response.md) | What may happen by itself after a log alert, and what a person approves |
| [Good to know](docs/guide/good-to-know.md) | Exit codes, what is hidden in messages, override files, and what uses the disk |
| [Design](docs/design.md) | How it is meant to work, and why |

## Help

[CONTRIBUTING.md](CONTRIBUTING.md) says how to start, and the [roadmap](docs/roadmap.md) what is planned. A security problem goes
[here](SECURITY.md), not into an issue.

## Licence

[Apache 2.0](LICENSE); versions up to 0.3.0 were MIT. The licences of what the web page uses are in [webapp/page/licenses.md](webapp/page/licenses.md). The local development toolbox this repository held before is at the tag `old-toolbox`.
