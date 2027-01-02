# Changelog

What changed for people who use Orcargo. Versions follow [semantic versioning](https://semver.org); before 1.0, a minor version may
break something, and says so here.

## [Unreleased]

## [0.22.0] - 2027-01-02

Get alerts on a webhook and by email as well as in Telegram, and a message when a change ends.

**Before you upgrade:**

- **A chat that gets alerts today also gets a message when an update, rollback, first start or restore ends,** and when a backup or a build fails.
  `watch.changes: false` in `orcargo.yaml` switches that off for one stack. For the apps made in the panel there is no switch yet.
- `orcargo watch --test` says for each destination whether the message was sent, and ends with exit code 1 when one was not.
- The database stays as it is, so 0.21.0 opens it again. Before you go back, take `watch.webhook`, `watch.email` and `watch.changes` out of
  `orcargo.yaml`, as 0.21.0 refuses them. When you set the chat in the panel with 0.21.0, its webhook and email are gone.
- No field of `--json` or the API went away. `GET alerts` has the new fields `webhook` and `email`.

**New:**

- [A webhook and email](https://github.com/faridlab/orcargo/blob/v0.22.0/docs/guide/alerts.md#signed-webhook-and-email) for the alerts of a stack, in `orcargo.yaml`, and for the apps made in the panel, in Settings. Use one,
  two or all three. When one cannot be reached, its messages wait and the others still arrive.
- Each request to the webhook is signed in the way of [Standard Webhooks](https://www.standardwebhooks.com), and the guide shows how to check it. Email goes to one to five addresses
  through your own mail server, with TLS.
- **A message when a change ends:** what it was, from which version to which, whether it worked, and whether a person, a key, a schedule or a new commit
  asked for it. It takes the place of the alert about the same failure, so you read it once.
- Webhook and email carry no output of programs, no values of settings and no names of people.

**Not in it yet:** alerts about errors in logs still go only to the chat and to the webhook under `watch.logs`. Email was tried with mail servers on a
test machine, not with each provider: send a test message after you set it.

## [0.21.0] - 2027-01-02

Choose the code of an app from a list of your GitHub repositories, and read why a service is not well.

**Before you upgrade:**

- **Make a backup of the panel first:** `orcargo panel backup <folder>`. This version adds a table to the database of the panel, and 0.20.0 does not
  open a database that 0.21.0 used. To go back you need [that backup](https://github.com/faridlab/orcargo/blob/v0.21.0/docs/guide/stacks.md#back-up-the-panel). Your apps
  and their data stay as they are.
- **Start** and **Restart** on the page take longer, as they wait until the service is healthy, at most `health.wait` (2 minutes when you set nothing). The stack
  is locked for that time. A change that used to end well although the service did not work now ends as failed.
- No field of `--json` or the API went away.

**New:**

- [Connect GitHub](https://github.com/faridlab/orcargo/blob/v0.21.0/docs/apps.md#connect-github) in Settings, and choose repositories from a list, private ones too. Each account or organization gets a GitHub
  App of your own that can only read. Orcargo makes a token for one repository that lasts an hour, and renews it for a build and for looking for new commits.
- `orcargo status` and the page say [why a service is not well](https://github.com/faridlab/orcargo/blob/v0.21.0/docs/guide/browser.md): how it ended, whether it ran out of memory, and how often Docker started it
  again, with what the last failed health check said and its last ten lines. Values of settings are hidden. A viewer and the chat of the alerts get the sentence only.
- `--json` has the same in the new field `why` of a service.
- **Start, Restart and Start all** on the page end when the service is healthy, or say why it is not. They stop waiting early when the service ended, its
  check fails, or it crashes again and again. A service without a health check must run for ten seconds.
- An update that fails because a service is not well names the reason.

**Not in it yet:** only github.com can be connected, not GitHub Enterprise. A new commit goes live within about a minute; to be faster, set the
webhook by hand. When the network stops answering in the middle of a build without a `Dockerfile`, it can take until the limit of 30 minutes before the
build gives up. Submodules and files in Git LFS are not fetched.

## [0.20.0] - 2027-01-01

It is easier to begin with your own code: Node.js, Python, Go and static sites need no `Dockerfile`, and the page leads you from the first build
to an app with an address.

**Before you upgrade:**

- On the page, **Build and start** and **Build and update** no longer ask a second time after the build. The version before still starts again
  by itself when the new one fails.
- No field of `--json` or the API went away, and the database did not change. Nothing has to be done for the apps you have.
- Going back to 0.19.0: your apps and their data stay, and the versions built with 0.20.0 still start. 0.19.0 does not read `orcargo.app.yaml`, so **a
  command before a start that stands only there, such as a migration, does not run**, and its health page is not asked. Before you go back, give
  both on the app's page with **Make new versions safe…**, or with `orcargo build --before` and `--health`. 0.19.0 cannot build code without a `Dockerfile`.

**New:**

- Build Node.js, Python, Go and static sites [without a Dockerfile](https://github.com/faridlab/orcargo/blob/v0.20.0/docs/apps.md#apps-without-a-dockerfile). Orcargo uses Railpack and shows what it found. A Dockerfile takes precedence.
- Keep the build, start and health settings of an app with its code in [`orcargo.app.yaml`](https://github.com/faridlab/orcargo/blob/v0.20.0/docs/apps.md#settings-that-travel-with-the-code).
  Each version carries its own answers. Where the code gives a health page or a command before a start, it wins over the owner's answer.
  The app's page shows which answers come from the code and which of yours they override.
- The page shows the stages of a build, with a simpler view while an app builds its first version. If a build or start fails, it shows the
  reason and a next step. When the app runs and has an address, the page links to it. The empty stack list offers a first step.
- **Build and start** and **Build and update** now start the version after the build and the machine check. Orcargo asks again only when
  the app worked before and its last change is unsettled.
- The page and `orcargo versions` show what each version was made from when known, with the commit and title for Git or the file name for a zip upload.

**Fixed:**

- The page of an app could call a change running for up to 30 seconds after it ended.

**Not in it yet:** versions built before 0.20.0 do not say what they were made from. An app without a `Dockerfile` needs internet access while it is
built, and runs as root in its container. When the network stops answering in the middle of such a build, it can take until the limit of 30 minutes
before the build gives up. Submodules and files in Git LFS are not fetched.

## [0.19.0] - 2027-01-01

The gateway keeps answering whatever your stacks are called, and a Git server can say that there is a new commit.

**Before you upgrade:**

- **If you use the gateway, make it anew once after the upgrade:** `orcargo gateway install`, or `orcargo gateway install --public` for a public one.
- No field of `--json` or the API went away, and the database did not change.
- Going back to 0.18.0: it takes the gateway out of its new network, and then no address answers. Run `orcargo gateway remove` and
  `orcargo gateway install` (with `--public` for a public one) with 0.18.0; `install` alone does not repair it. 0.18.0 then has its old fault again. After an owner
  set a webhook on the page, the screen **Activity** does not open in 0.18.0. Webhooks do nothing there. The apps keep running, and nothing is lost.

**Fixed:**

- The gateway stopped answering on every address once it joined the network of a stack whose name comes before `orcargo-gateway` in the alphabet,
  such as `blog_default`, and of every app that was made in the panel. **If you use the gateway, make it anew once:** `orcargo gateway install`, or
  `orcargo gateway install --public` for a public one. It asks first; the addresses do not answer for a few seconds, and the certificates stay.
  Until then `orcargo gateway status` and the alerts say when a gateway is cut off.

**New:**

- A webhook for an app from a Git server: `orcargo webhook <app> on` gives an address and a secret for GitHub, Gitea or Forgejo, and with `--token`
  takes the signing token of GitLab. A new commit then goes live without the wait of up to a minute. The message only makes Orcargo ask the Git server;
  the panel stays closed to the outside. It needs a public gateway on Linux, and one that is there has to be made anew once with
  `orcargo gateway install --public`. An owner also sets it on the page of the app, on the card **Code**, which says what is still missing.
  See [start from code in a folder](https://github.com/faridlab/orcargo/blob/v0.19.0/docs/apps.md#start-from-code-in-a-folder).

**Not in it yet:** an app still needs a `Dockerfile`, and submodules and files in Git LFS are not fetched. The webhook was tried with messages that we
signed ourselves, not with one from GitHub or GitLab. With SELinux, as on Fedora and RHEL, the system can forbid the gateway to pass messages on.

## [0.18.0] - 2026-12-31

New commits go live by themselves, and an app goes back to one of its last five versions without a build.

**Before you upgrade:**

- Nothing breaks. No field of `--json` or the API went away, and the database did not change. The apps you have stay as they are: their new commits
  wait for you until you switch it on.
- Going back to 0.17.0 after a new commit went live by itself: 0.17.0 does not show those updates in the history. After an owner switched this on
  or off on the page, the screen **Activity** does not open in 0.17.0 either. The apps keep running, nothing is lost, and 0.18.0 shows it all again.

**New:**

- An app from code or from an image goes back to one of its last five versions, without a build: `orcargo versions` lists them, and
  `orcargo rollback --to <version>` starts one. You say whether the data stays or goes back to the backup of that version. When it does not work on the
  data as it is, the version that ran before starts again by itself. The page of the app has it too, in the card **Earlier versions**.
  See [back to an earlier version](https://github.com/faridlab/orcargo/blob/v0.18.0/docs/apps.md#back-to-an-earlier-version).
- New commits go live by themselves: `orcargo serve` asks the Git server of an app once a minute, builds a new commit and updates to it. It is on for
  a new app from a Git server, unless you add `--no-follow` or take the tick away. For an app from before, `orcargo follow <app> on` or the card **Code**
  switches it on. Going back to an earlier version pauses it.
  See [start from code in a folder](https://github.com/faridlab/orcargo/blob/v0.18.0/docs/apps.md#start-from-code-in-a-folder).

**Not in it yet:** Orcargo asks the Git server; a server that tells Orcargo of a commit comes later. An app still needs a `Dockerfile`, and submodules
and files in Git LFS are not fetched. A commit that does not work is told after about four to six minutes. It was tried with Git servers of our
own, not with a private repository at GitHub or GitLab.

**Better:**

- `orcargo init` says when an env file named like the Compose file is there but not used.

**Changed:**

- After an update of an app from code that ended well, Orcargo removes the images it built for older versions. The version in use and the five before it stay.

**Fixed:**

- Looking whether a change runs could make it seem, for an instant, that one does.

## [0.17.0] - 2026-12-31

Your own code: Orcargo builds it, starts it, and goes back by itself when a new version fails.

**Before you upgrade:**

- Nothing breaks. No field of `--json` or the API went away, and the database did not change.
- Going back to 0.16.0 after you made an app from code: that app keeps running, but 0.16.0 cannot read its settings file, so it cannot look at the
  app or change it. The same holds for a stack of your own with `rollback.automatic`. After an owner set a Git server, the screen **Activity** does
  not open in 0.16.0 either. Nothing is lost, and 0.17.0 shows it all again.

**New:**

- `orcargo create blog .` makes an app from the code in a folder: it builds the `Dockerfile` there and starts the app. `orcargo build blog .` builds
  a new version, and `orcargo update` and `rollback` change to it and back. What `.gitignore` names and `.env` files are not in the build.
  See [start from code in a folder](https://github.com/faridlab/orcargo/blob/v0.17.0/docs/apps.md#start-from-code-in-a-folder).
- The same from a browser: an owner sends the code as a zip file, with **New app from code** on the page Stacks, or **New version from a zip
  file** on the page of the app. Orcargo builds it, shows the output, and starts it or updates to it.
- The code can come from a Git server: `orcargo create blog --git <address>`, and later `orcargo build blog` for the newest commit. With SSH the
  app gets a key of its own, which you add as a deploy key that may only read; with `https` a private repository needs a token.
- On the page too: **New app from code** takes a zip file or a Git server, and the page of the app builds the newest commit with one button.
- A new version from code is safe to try. Tell Orcargo where the app keeps its data, what runs before a start and which page says that it works:
  `orcargo create blog . --data /data --before './migrate' --health 3000/health`, or the same with `orcargo build`. It makes a backup before
  every new version, and when that version fails, the one before runs again by itself, with its data. On the page: **New app from code**, or
  **Make new versions safe** on the page of the app.
  See [start from code in a folder](https://github.com/faridlab/orcargo/blob/v0.17.0/docs/apps.md#start-from-code-in-a-folder).
- `rollback.automatic: true` does the same for your own stack: it goes back without a question when an update fails from the migration on. It is off unless you set it.
- A build has a limit on its memory, half of the machine unless you say otherwise, and on its time, 30 minutes. One runs at a time. It
  needs the buildx plugin of Docker, and runs in a privileged container that is stopped after it: build only code that you trust.

**Not in it yet:** an app needs a `Dockerfile`. New commits do not go live by themselves: you press the button or run the command. Submodules and files
in Git LFS are not fetched. Old images that Orcargo built stay until you remove them. It was tried with Git servers of our own, not with a private
repository at GitHub or GitLab.

**Better:**

- When an update fails and the version before runs again, the window of the change says so at once, and not only under **Technical details**.

**Fixed:**

- On a busy machine the last lines of a command could get lost when it ended, so an update could fail without its cause, and
  `orcargo logs --server` could show nothing. They are waited for now.

## [0.16.0] - 2026-12-30

One S3 storage for the whole panel, set up from the page.

**Before you upgrade:**

- Nothing breaks. No field of `--json` or the API went away, and the database did not change.
- A backup of a panel that has such a storage opens with 0.16.0 or newer only.
- Going back to 0.15.0 after an owner set, used or removed the storage on the page: the screen **Activity** does not open there. Nothing is lost,
  and 0.16.0 shows it again.

**New:**

- An owner gives the panel one S3 storage, under Settings. From then on `serve` sends a sealed backup of the panel itself every day, and the
  good backups of every catalogue app that has no storage of its own. Orcargo tries the storage before keeping it, shows when the last copy
  arrived, and sends one on request. The keys and the passphrase are never shown again.
  See [one storage for the whole panel](https://github.com/faridlab/orcargo/blob/v0.16.0/docs/guide/copies.md#one-storage-for-the-whole-panel).
- What failed is tried again each hour, and the chat of the panel is told.
- The same in a terminal: `orcargo panel copies init --env-file <file>`, `send`, `list` and `stop`. On a new machine,
  `orcargo panel copies fetch <folder> --env-file <file>` gets the panel back for `orcargo panel restore`.
- The API has `GET`, `POST` and `DELETE copies`, and `POST copies/send`.

**Not in it yet:** `serve` makes no backup of an app for this; set its backup times on its page. Orcargo does not check by itself what the
storage holds. It was tried with a storage server of our own, not with Amazon S3.

**Better:**

- A catalogue app that gets another storage sends its first copy there at once, not after its next backup.
- The size of a small copy is told in KB; it said "0 MB" before.

## [0.15.0] - 2026-12-30

Your backups on another machine, sealed.

**Before you upgrade:**

- Nothing breaks. Orcargo 0.14.0 and older refuse a settings file with `backup.copy`, so a server needs this version first. `deploy`
  brings it along with `--program <file>`.
- `history --json` has the new field `copies`; no field went away. The database of the data folder and the API did not change.

**New:**

- `orcargo copies` sends every good backup to S3 storage, sealed with a passphrase, and brings it back. It works for catalogue apps, and with
  `backup.copy` for your own stacks. `status` and the alerts say when a copy failed or is missing.
  See [copies of backups in S3](https://github.com/faridlab/orcargo/blob/v0.15.0/docs/guide/copies.md).
- Orcargo never removes a copy, so the key on the server needs no right to delete one. The storage grows until you tidy it from another
  computer; the guide says how.

**Not in it yet:** the backup of the panel itself is not sent, and the storage is set up in the terminal, not on the page. It was tried with
a storage server of our own, not with Amazon S3.

**Better:**

- The install script gives up a download where nothing arrives for 20 seconds, and says so. It waited without end before.

## [0.14.0] - 2026-12-30

A backup of the panel itself, and a drill for backups that Orcargo did not write.

**Before you upgrade:**

- Nothing breaks. Orcargo 0.13.0 and older refuse a settings file with `backup.drill`, so a server needs this version first. `deploy`
  brings it along with `--program <file>`.
- The database of the data folder, the API and the `--json` output lost nothing and did not change their shape.

**New:**

- `orcargo panel backup <folder>` puts the accounts, the list of stacks, the key and the files of the apps into one file, sealed with a
  passphrase. `orcargo panel restore <file>` brings the panel back on a machine that has none. The data of the apps is not in it; the
  command names the folders to copy. See [Back up the panel](https://github.com/faridlab/orcargo/blob/v0.14.0/docs/guide/stacks.md#back-up-the-panel).
- `orcargo restore-drill` now also works for a stack with its own backup command. With `backup.drill` you name the services to copy and the steps;
  Orcargo puts the newest backup into a copy with empty volumes, no ports and no way out, runs your checks and removes the copy.
  See [restore drills](https://github.com/faridlab/orcargo/blob/v0.14.0/docs/guide/restore-drills.md).
- After a drill that failed, `status` also says when a backup was last proven.
- `orcargo init --compose-file stack.yml` uses the named file for a single `default` environment.

## [0.13.0] - 2026-12-30

Back to a backup of your choice, while the version stays.

**Before you upgrade:**

- Nothing breaks. Orcargo 0.12.0 and older refuse a settings file with `backup.list_command` or `backup.restore`, so a server needs this
  version first. `deploy` brings it along with `--program <file>`.
- 0.12.0 and older do not see restores in the history of a stack, so they would let a new version through after one that did not finish.
- `history --json` has `restores`, and the API the new kind `restore`; no field went away. The database of the data folder did not change.

**New:**

- `orcargo backups` lists the backups that are there, with their version and why one cannot be put back now.
- `orcargo restore <name>` puts the data back to one of them. It asks for the name of the stack, backs up first, and waits until the version
  is healthy. Catalogue apps need no setting for it; your own stack needs `backup.list_command` and `backup.restore`.
  See [back to a backup of your choice](https://github.com/faridlab/orcargo/blob/v0.13.0/docs/guide/updates.md#back-to-a-backup-of-your-choice).
- In the panel, an owner does the same under **Put data back**.
- A restore that did not finish is a problem in `status` and in the alerts. Until it is settled, no new version is taken, no backup of a
  schedule begins, and no older backup is removed.

**Fixed:**

- A backup asked for in the same second as the one before it could be taken for a new one while the command had kept the old file. Before
  `orcargo rollback --database restore` that meant that what is newer was not backed up. Orcargo now waits for the next second.

## [0.12.0] - 2026-12-30

Backups at fixed times, by themselves.

**Before you upgrade:**

- Nothing breaks, and nothing makes backups by itself until you set a time.
- Orcargo 0.11.0 and older refuse a settings file with `backup.schedule`, so a server needs this version first. `deploy` brings it along with
  `--program <file>`.
- With your own unit for `orcargo watch`, add `KillMode=process`, or a restart of the unit ends a backup that runs. The unit of
  `orcargo service install` has it.
- `by` in `history --json` and in the API can have the new `kind` `schedule`; no field went away.
- The database of the data folder did not change, so 0.11.0 can still open it. But once an owner has set times in the panel, 0.11.0 cannot
  show the screen **Activity**, and makes none of those backups.

**New:**

- `backup.schedule` in `orcargo.yaml` makes backups by themselves, at times of the day in UTC. `orcargo serve` or `orcargo watch` runs them, and
  tells when one failed or was missed. `orcargo status` says when the next one is, and fails when nothing runs them.
  See [backups on a schedule](https://github.com/faridlab/orcargo/blob/v0.12.0/docs/guide/alerts.md#backups-on-a-schedule).
- In the panel, an owner sets such times for a catalogue app under **Scheduled backups**.

**Fixed:**

- Without a chat for the alerts, a message was written down as waiting for a moment. A crash in that moment could bring old news to a chat that
  was set later.

## [0.11.0] - 2026-12-29

An SSH key for a CI that can change the version, and nothing else.

**Before you upgrade:**

- Nothing breaks, and no setting changed.
- `orcargo deploy-key` and `deploy --version-only` need this version on the server too. `deploy` brings it along with `--program <file>`.
- `history --json` and `history --server --json` name the key of a deployment in `by`; no field went away.
- The database of the data folder did not change, so 0.10.0 can still open it.

**New:**

- `orcargo deploy-key <name> <file.pub>` prints the line that binds an SSH key to one environment of a server: it can look, and change the version, but opens
  no shell and sends no file. `orcargo deploy <version> --version-only` uses it, and so does `ssh <server> update <version>`.
  See [a key that may only change the version](https://github.com/faridlab/orcargo/blob/v0.11.0/docs/guide/servers.md#a-key-that-may-only-change-the-version).
- `orcargo init` names, in one line, the services whose Compose file has no `healthcheck`, by environment when there is more than one, and says
  why one helps.

## [0.10.0] - 2026-12-29

Rules for what may reach an environment, and a way to hold releases.

**Before you upgrade:**

- **Breaking:** a deployment from the panel asks for the password again when it was given more than 10 minutes ago, as a restore does.
- `release` in `orcargo.yaml` and `orcargo hold` need this version on the server too: an older one refuses a settings file with `release`,
  and does not see a hold.
  `deploy` brings it along with `--program <file>`.
- `status --json`, `history --json` and `history --server --json` have new fields and findings; none went away.
- The database of the data folder did not change, so 0.9.0 can still open it.

**New:**

- `release.versions` says which versions an environment takes, such as `*.*.*` without release candidates. The server decides, by the settings
  that are in force there, so a release cannot loosen the rule for itself.
  See [rules and holds](https://github.com/faridlab/orcargo/blob/v0.10.0/docs/guide/updates.md#which-releases-an-environment-takes).
- `orcargo hold "<why>"` lets no release change a stack until `orcargo hold --end`, on the server or from a laptop with `--server`. Going back,
  restarting and backups go on.
- For an emergency, `--override "<why>"` lets one release through, in the terminal; in the panel an owner writes the reason. Who, why and what
  spoke against it stay in the history.
- `orcargo status` says when a restore was last tried and whether it worked, and whether releases are held. The page of an environment says it too
  when releases are held.

## [0.9.0] - 2026-12-29

The logs of all services in one place, here or on a server, and more care with secrets and with servers that SSH does not know.

**Before you upgrade:**

- **Breaking:** `orcargo deploy` and `orcargo tunnel` no longer connect to a server whose key SSH does not know, unless a person says yes in the
  terminal, also when the SSH settings say `StrictHostKeyChecking no` or `accept-new`. A script needs the key in `known_hosts` first.
- In a terminal too, `deploy` forwards no agent, display or port, and shares no connection that is open already. Where a server asks for a
  password or a code each time, it asks more often; a key in an SSH agent avoids that.
- `orcargo logs --server` needs this version on the server too. `deploy` brings it along with `--program <file>`.
- The database of the data folder did not change, so 0.8.0 can still open it.

**New:**

- `orcargo logs` shows what all services write, in one order and with the values of the env file hidden. It searches (`--find`, `--around`), starts
  at a time or at the last update (`--since`), follows through an update (`--follow`), and reads on the server from a laptop (`--server`).
  See [reading the logs](https://github.com/faridlab/orcargo/blob/v0.9.0/docs/guide/good-to-know.md#reading-the-logs).
- The panel can show the lines around each match in a log.
- The screen **Commands** now has every command with its options. It says where to run each one, and whether it can change anything.

**Fixed:**

- An update to `1.1` was taken as running while the stack still ran `11.1`, or another version that contains the new number.
- A secret of the env file is hidden also in base64, as in the header of a request, as part of an address, and inside JSON.
- A login or a token inside `health.url` is no longer shown in reports, `--json`, the panel and alerts.
- On a phone or tablet, the menu closed again when it was opened at the moment the page appeared.

## [0.8.0] - 2026-12-29

Deployments you review first and that take their place as a whole, a restore that keeps what it replaces, and a calmer panel.

**Before you upgrade:**

- **Breaking:** `orcargo deploy` needs this version on the server too. With an older one there it stops before it sends anything; add
  `--program <file>` once to bring the newer one along.
- **Breaking:** a file that `deploy` sent earlier and that is no longer in git is now removed on the server. One that `deploy` never
  sent stays, and so does the env file.
- **Breaking:** `orcargo rollback --database restore` first makes a backup with `backup.command`. Without that setting it is refused;
  set it, or add `--without-backup`. The command runs without `ORCARGO_UPDATE` then and must not write over the backup of the update.
- **Breaking:** in the panel only an owner who gave the password again can put a database back. An operator or a key gets `403`; going back
  with the database as it is stays open to them.
- **Breaking:** `orcargo deploy` refuses a release that nothing can prove healthy: no `health.url`, no `health.command`, and no
  `healthcheck` in the Compose file on a service that runs the version. Add one, or set `health.required: false`. An older Orcargo does
  not know that setting, so bring the newer one to the server first.
- A version that runs without such proof is now written down as "not verified" instead of as a success like any other, for `update`,
  `install` and `rollback` too, and for apps made in the panel. `health.required: true` refuses it everywhere.
- The database of the data folder did not change, so 0.7.0 can still open it.

**Deployments**

- `orcargo deploy --review` shows what a release would bring, and changes nothing on the server: the images and their digests, what changes in
  the Compose file, the steps, and what could not be checked. Every `deploy` shows it before it asks. `--approve <id>` deploys only
  while everything is still as in that review. See [what a review tells](https://github.com/faridlab/orcargo/blob/v0.8.0/docs/guide/servers.md#what-a-review-tells).
- A deployment stops before the migration when an image on the server is not the reviewed one.
- `orcargo history --server` shows the history of the server and the deployments started from your computer as one, with the ways to
  go on after a failure. See [what happened on the server](https://github.com/faridlab/orcargo/blob/v0.8.0/docs/guide/workspace.md#see-what-happened-on-the-server).
- Each environment on a server has a page in the workspace panel: its services, releases with their review, every attempt with its
  stages, and the ways back. It connects to the server only when you ask.
- The files of a release change all at once or not at all. A connection that breaks, a check that finds a problem, settings that the
  server cannot read, and another change that runs each leave the server with the files it had.
- `orcargo rollback`, and going back by itself after an early failure, bring back the files of the old version, not only its number.
  Containers of services that only the newer version has are removed; volumes stay.
- `orcargo deploy --follow` names the deployment that it shows.
- A deployment is no longer refused because another program has the process number of an earlier one, and no longer begins beside
  one that another user of the server started.

**The panel**

- **Commands** in the menu searches the commands of the terminal and leads to the screens that go with them.
- A stack where everything runs and nothing is wrong reads "Running", with what has no check, and stands with the good ones without being called good. "Not checked"
  is only for what could not be asked. `status --json` marks a finding that nothing is set for with `no_check`.
- A panel that stops answering is noticed within seconds: the page says that it may be out of date, and its buttons go off.
- Every time on the page is in the time of your computer, on 24 hours; point at it for UTC.
- When Start and Restart are off after an unfinished update, the page says why.
- The log of a service can be paused, shown with or without wrapped lines, copied as it is filtered, and read further back, 500 lines
  at a time up to 2000. A line of another day shows its date.
- After a reload of the form of a one-time link, the page says to open the link again instead of looking as if the link were gone.
- On a tablet, at 200% zoom and on a phone on its side the menu is a bar at the foot, so the screen has the whole width.
- A viewer sees how full the disk is and when the last backup was made. What is kept from a viewer reads "The details are for
  operators." instead of "an operator can read why", also in the answers of the API.
- A mistake in a settings file is one line in the list, such as "orcargo.yaml, line 6: unknown field"; the page of the stack shows
  the lines around it, and the command that checks the file.
- With the keyboard: "Skip to content" is the first stop, the open menu keeps the keyboard and the finger, and a long report can be
  scrolled. Copy buttons are named by the words on them. No text is under 12 px, and no link or button under 24 px.
- A screen that your role may not see has a heading and a way on. A shared panel offers no "Open Workspace", and its commands can
  be filled in with the environments of its stacks. Only admins and owners can choose "People and sign-ins" in the activity.
- The text of a stack in the list and of a service stays readable on a tablet and in a half-width window.

**In the terminal**

- Ctrl-C during `update`, `install` and `rollback` no longer ends Orcargo without a word. The step that runs is stopped, the end is written
  into the history, and Orcargo says how things stand: before the database could change the old version starts again, after that you
  get the same choices as after a failure. A third Ctrl-C ends it at once.
- In a terminal, `--help` and the reports of `status`, `check`, `config`, `history`, `stacks` and `disk` fit its width, and long names
  of stacks and containers are shortened in the middle. What goes into a pipe or a file, and `--json`, is not fitted.
- In a terminal, `history` and the check before `update` and `install` look like the other reports.
- The help says that exit code 1 also covers a change that its check stopped before anything was changed.
- Wording: "1 service", "1 second", "1 entry", and the heading "only its own" of `disk` stands apart from "size".
- `orcargo reset-password` in a project folder also works for the workspace panel.
- Each restore drill is written into the history of its stack.

**Not proven yet:** a deployment to a real server over a slow or broken connection, Ctrl-C over SSH there, a screen reader, and
browsers other than Chrome.

## [0.7.0] - 2026-12-27

Apps from the panel, backups you can order and test, and a panel that is easier to read.

**Before you upgrade:**

- Once this version has opened the data folder, 0.6.0 cannot open its database any more. Keep a copy: stop `serve` first
  (`systemctl stop orcargo.socket orcargo.service`, with `--user` for a service of your own; on a Mac `orcargo service remove`,
  and install it again after), then copy the whole [data folder](https://github.com/faridlab/orcargo/blob/v0.7.0/docs/guide/stacks.md#the-data-folder).
- **Breaking:** `orcargo` without a command no longer prints the help. In a terminal it sets up or opens the panel of the project
  you are in; without a terminal it stops and says so. The help is `orcargo --help`.

**Apps**

- An owner makes an app in the panel: from a Docker image, or from a catalogue with PostgreSQL, MariaDB, Valkey, Uptime Kuma and
  Gitea. `orcargo stacks compose` imports a Compose file in the terminal, and first shows what it would reach on the machine.
  Each app is a folder of plain files that also runs with `docker compose`. See [apps](https://github.com/faridlab/orcargo/blob/v0.7.0/docs/apps.md).
- Docker starts an app from an image or the catalogue again after the machine restarts. An app from an image with a tag can be
  updated and can go back; Orcargo makes no backup of it, and says so.
- An owner sets the variables of an app. A secret value is stored sealed and never shown again.
- An owner removes an app by typing its name. One with a backup command always gets a verified final backup first. One without
  is removed only after the owner confirms that there is no backup. Its files and volumes stay, and its own unused networks go,
  also when the app had an address. The names that were added to it are free for another app.

**Backups**

- `orcargo backup`, and **Back up now** in the panel, run the new setting `backup.command` under the same lock as an update, and
  check that a new backup is reported.
- An owner can keep only the newest backups of a catalogue app, at least 2. Nothing is removed until a number is chosen, and
  the backup needed to go back always stays.
- `orcargo restore-drill` restores the latest backup of a catalogue app beside the running one and looks whether it answers.

**Alerts**

- An owner sets one Telegram bot and chat in the panel, and sends a test message. `serve` watches every app made in the panel
  and tells that chat. **Problems** says when nobody is told.
- `watch.logs` tells of errors in the logs of chosen services, in Telegram or to a webhook. See
  [alerts](https://github.com/faridlab/orcargo/blob/v0.7.0/docs/guide/alerts.md#log-error-alerts).

**The panel**

- It has a new look, in light and dark, and Orcargo has a logo. The menu shows how the work stands, a change shows its steps, and each screen says what to
  do next.
- A new screen **Disk**, and `orcargo disk`, show what Docker keeps on the machine, which images no container uses, and which of
  those a stack still needs. They remove nothing.
- "Shut out" is called "Block" in the panel.

**In the terminal**

- `orcargo` in a project folder sets up a panel for that project alone. `orcargo setup` adds another environment.
  See [workspace](https://github.com/faridlab/orcargo/blob/v0.7.0/docs/guide/workspace.md).
- `orcargo tunnel` opens a private database port of a server on your laptop, over SSH.
- `orcargo preview start` runs the attested image of a GitHub pull request by itself, and `preview close` removes it once the pull
  request is closed. See [previews](https://github.com/faridlab/orcargo/blob/v0.7.0/docs/guide/previews.md).
- `orcargo export` and `orcargo plan` write down what a stack declares and compare it later, without values of settings.
- The install script has `--check` and `--upgrade`, which asks before it replaces the program.
  See [upgrading](https://github.com/faridlab/orcargo/blob/v0.7.0/docs/guide/upgrading.md).

**Not proven yet:** a restart of a real machine, public certificates on a real server, alerts from the panel through the real
Telegram, removing old backups on Linux, and browsers other than Chromium.

## [0.6.0] - 2026-12-26

Names for stacks, on your own machine and on a server.

**Before you upgrade:** once this version has opened the data folder, 0.5.0 cannot open its database any more. Keep a copy:
stop `serve` first (`systemctl stop orcargo.socket orcargo.service`, with `--user` for a service of your own; on a Mac
`orcargo service remove`, and install it again after), then copy the whole [data folder](https://github.com/faridlab/orcargo/blob/v0.6.0/docs/guide/stacks.md#the-data-folder).

- `orcargo gateway install` starts one Caddy container that serves names such as `http://shop.localhost`, taken from `routes` in
  `orcargo.yaml` or added with `orcargo gateway add`. No file of a stack changes and no port needs to be published.
  `gateway status`, `give`, `leave`, `apply` and `remove` go with it. See [names for stacks](https://github.com/faridlab/orcargo/blob/v0.6.0/docs/guide/addresses.md).
- `orcargo gateway install --public` serves public names on ports 80 and 443 with certificates that Caddy gets and renews. A
  certificate is asked for only once the name leads to the machine; `gateway status` shows the DNS record to make.
  Docker opens the ports past a firewall such as `ufw`. This was proven with a test certificate authority, and not yet on a
  real server with a real name.
- A stack that has its own proxy can keep it, let the gateway lead to it, or [move to the gateway](https://github.com/faridlab/orcargo/blob/v0.6.0/docs/guide/addresses.md#moving-from-a-proxy-of-your-own).
- The panel has a screen **Addresses**: every name with its link and state, and the gateway. Admins and owners add, remove and
  give names there; the page of a stack and the list of stacks show the links. For a public name it shows the DNS record to
  make and how long the certificate holds.
- `orcargo serve` keeps the names right: it hears from Docker when a container is made again.
- `orcargo check` says when a route names a service the Compose file does not have, or a name another stack has.
- With a gateway, `update`, `rollback` and the start button leave a network first when the Compose file asks for another one,
  because `docker compose up` would otherwise stop the app and fail.
- `orcargo status`, `check` and `watch` warn about the certificate of each public address. `check` and `watch` also say when
  the gateway no longer runs, and `check` calls a route good only when a gateway serves it.
- The alerts no longer say that a problem is over when it only cannot be checked any more, such as the disk or a certificate. It
  ends when it is seen to be good, or when its setting is taken away.
- Orcargo's own `curl` calls, also the Telegram alerts, no longer read `~/.curlrc`; the check of `health.url` still does.
- `gateway status` does not call an address good when its app only sends visitors on to the same https address, which goes
  round in a circle, and says what to change.
- An `orcargo.yaml` that is not valid is explained once, not twice.

## [0.5.0] - 2026-12-25

A panel that runs by itself, for people who sign in. `orcargo web`, with its key, is still there.

**Before you upgrade:** open the new link of `orcargo web` after each start, and see the three lines with "Breaking".

- `orcargo serve` is one program for every stack of a machine: it serves the panel on `127.0.0.1` and runs the alerts of every stack
  that sets `watch`. A stack added or removed counts within seconds. One that hangs or breaks does not stop the others.
- `orcargo stacks` keeps the list of those stacks: `stacks add`, `stacks remove`, and `--json`. A stack that moved or cannot be
  read is shown with why. A settings file that others can change is refused. `orcargo web` without folders, where there is no
  settings file, shows this list.
- `orcargo service install`, `status` and `remove`: `serve` starts with the machine, with systemd (as a system service for root, as
  a user service otherwise), or as a `LaunchAgent` when you sign in to a Mac. With systemd the system holds the port, also while the
  panel restarts.
- People sign in with a password and, if they like or an owner requires it, an authenticator app. Roles are owner, admin, operator
  and viewer; a viewer reads no logs and no text of other programs. Programs use keys with a name, a role and an end.
  `orcargo setup-link` shows the link that makes the first account, and `orcargo reset-password <name>` helps who is locked out.
  See [people and keys](https://github.com/faridlab/orcargo/blob/v0.5.0/docs/guide/people.md).
- The page is now a panel: the stacks and which one is not well, what was done and by whom, what the alerts see now, people and
  their roles, your account, and the settings. Each role sees only what it may do. It works on a phone and with the keyboard alone.
- Every change writes down who asked for it: the name of your system user in a terminal, the person or the key in the panel.
  `history --json` shows it as `by`.
- The page shows the history 50 changes at a time, and of a change the newest 256 KiB of what it showed.
- A flood of requests from strangers does not keep out who is signed in, up to a limit that
  [the design of the panel](https://github.com/faridlab/orcargo/blob/v0.5.0/docs/panel.md) names. Many idle connections no longer keep
  out who has the key of `web`.
- A data folder with one SQLite file holds the list and the accounts: `ORCARGO_DATA`, `/var/lib/orcargo` for root on Linux, else
  `~/.local/share/orcargo`. Looking at and updating a stack never needs it.
- New address `/api/v1/problems`: what the alerts see now, since when, and how many messages wait.
- **Breaking:** `web` makes a new key at every start, so an old link stops working. `~/.config/orcargo/web.key` holds the current one.
- **Breaking:** for programs that use the addresses of `web`: they moved from `/api/` to `/api/v1/`, a stack is asked for by the
  `number` of `/api/v1/stacks`, `history` answers in parts, and a change needs `Content-Type: application/json`.
- **Breaking:** no program that Orcargo starts gets the variable `ORCARGO_SECRET`; it is kept for the passphrase of stored secrets.
- Building from source now needs a C compiler.

**Not proven yet:** a restart of a real machine (it was tried in a container with systemd, and by loading the service again on a
Mac), and browsers other than Chromium.

## [0.4.0] - 2026-12-25

- **Breaking:** Mobydock is now called **Orcargo**, and nothing of the old name works any more. Rename `mobydock.yaml` to `orcargo.yaml`,
  the folder `.mobydock` (the history) to `.orcargo`, and `MOBYDOCK_` to `ORCARGO_` in your steps. Do it while no update runs. The page
  makes a new key.
- The licence is now Apache 2.0.
- A demo stack in `examples/demo`: an application, PostgreSQL, migrations, a backup and a restore, to try an update that
  works and one that fails. `scripts/demo.sh` runs it through updates that work and fail, and every way back, and checks each result.
- A version that stands alone in the env file, such as `APP_VERSION=1.4.0`, is no longer shown as `[hidden]` in the output
  of steps and other programs.
- `init` writes a first `orcargo.yaml` from the Compose files of a folder. It never writes over one, and copies no value of
  a setting into it.
- `config` checks the settings file alone, without Docker or the env file, and `config --schema` prints a JSON schema for
  editors.
- Programs for Mac, an install script that compares the checksum, and `brew install faridlab/tap/orcargo`. GitHub builds the files
  of a release from its tag and signs where they come from.

## [0.3.0] - 2026-12-25

- `web` now does things: start, stop and restart a service or the stack, read and follow logs, open a port, check, update and go
  back, with the questions of the terminal in the page. It also shows CPU, memory and the history.
- A change that was started on the page goes on when the page or `mobydock web` stops. Everything done there is written down first and
  kept with what it showed.
- `web` takes several stacks, each with its own environment: `mobydock web shop:production blog:dev`. `--open` opens the browser.
- **Breaking:** `web` wants an access key. It makes one at the first start and shows the link that holds it.
- **Breaking:** `/status.json` is gone. Use `mobydock status --json`.
- More secrets are hidden in messages and logs: the password inside an address such as `postgres://shop:password@db`, values with
  escaped quotes, and the values of a `.env` beside the Compose file when no `env_file` is named.
- `status --json` also has the `ports` of a service.

## [0.2.0] - 2026-12-25

- `web`: the same as `status`, as a page in a browser, on phone and desktop. It listens on this machine only and changes nothing.
- An update that finds nothing here now says first that the project name may have changed, before it names the first start.

## [0.1.0] - 2026-12-25

The first release, for Linux on x86-64 and ARM. Each file is one program that needs nothing else from the system; it calls
`docker compose` and `curl`, and `deploy` also calls `git` and `ssh` on your computer.

- `check`: is this machine ready for the stack? `status` and `history`: how is it now, and which version ran when?
- `update` and `rollback`: back up, migrate, start, and wait until healthy. A failure before the migration starts the old version again.
- `install`: the first start on a new server.
- `deploy`: from your computer, send the files of a version over SSH and update or install there. The work goes on when the connection breaks.
- `watch`: tell a Telegram chat when something goes wrong, and when it is good again.
