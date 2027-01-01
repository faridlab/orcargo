# Apps made by Orcargo

The image, code, Compose and catalogue sources make the same kind of stack. The panel seals the
generated documents in its store and writes `compose.yaml`, `.env` and `orcargo.yaml` in a private
folder under its data folder. The folder receives a fresh name, independent of the name shown in
the list. The stack appears in the list and activity once the three files have been written.

Copy the three files together to a private folder on another Docker host. From that folder,
`docker compose up` starts the app. Copy any attached data separately. Keep the files private
because both Compose and dotenv can hold secrets.

## Start from an image

In `orcargo serve`, sign in as an owner and choose **New app from an image** on the **Stacks**
page. Enter an app name and a Docker image reference, such as `nginx:1.28`. After the app appears
in the list, open it and choose **Start**. Orcargo runs the normal Compose start job. To give a web
app an address, choose the service and its container port in **Addresses**.

For a private image, use the full reference, such as `registry.example.com/team/app:1`. Sign into
the registry with `docker login registry.example.com` as the system account that runs `orcargo serve`,
with its Docker context and credential store. Compose uses that sign-in when it pulls the image.

The tag is the app's version. Orcargo keeps it as `APP_VERSION` in the app's `.env`, so **Update**
or `orcargo update 1.29` pulls the image with that tag and starts it, and **Go back** starts the
earlier tag again. Three things to know:

- **No backup is made.** Orcargo does not know where an image keeps its data, so an update says so
  before it changes anything, and going back starts the earlier image on the data as it is then.
  Back up the data yourself before an update that can change it.
- **Without a tag, the version is `latest`,** as Docker reads it. An update to `latest` again is
  refused as the version in use, so it cannot fetch a newer `latest`. Give a tag to follow
  versions.
- **A reference with a digest stays at that image.** `nginx:1.28@sha256:…` names exactly one
  image, so no update or going back is offered for it. To move on, make a new app from another
  reference.

## Start from code in a folder

On the machine of the panel, from the folder of your app:

```sh
orcargo create blog .
```

Orcargo makes the app, builds its image here and starts it. It is on the list from the first moment, so when the build fails its output stays
on the page of the app, and `orcargo build blog .` tries again. Give it an address as any other app. Use the port your program listens on.

A new version later:

```sh
orcargo build blog .
```

![The window for a new app from code: a zip file or a Git server, the data folder, and the command before a start](images/code.png)

**From a browser,** an owner uses **New app from code** on the page Stacks, with a zip file of the folder. Put the code at the top of the zip
file or in its only folder, as in what a Git website gives you. For a new version, open the
app and use **New version from a zip file**. **Build and start** and **Build and update** give permission to build and start the version once
the machine passes its checks. Orcargo asks again if the last change is unsettled, because the old version would not come back by itself.
The version before goes on while the new one builds. A zip file has at most
200 MB, and 1 GB and 100,000 files and folders when unpacked. It is removed after the build. A name in it such as `../file` is refused.

In a terminal, `orcargo build` changes nothing that runs. It names the version, such as `20261230-143012` (the moment it was asked for, in UTC), and the
`orcargo update` command that starts it. **Update** on the page takes the same version. Going back starts an earlier one, without a build.

**Say where the app keeps its data,** or Orcargo makes no backup of it, and what it keeps inside its container is gone with every new version.
Three answers make a new version safe. On the page, an owner gives them with **New app from code**, or later on the page of the app with
**Make new versions safe**. In a terminal on the machine of the panel they go with `create` or with any `build`:

```sh
orcargo create blog . --data /data --before './migrate' --health 3000/health
```

| | |
|---|---|
| `--data <folder>` | The folder in the container that holds the data, and only data. It becomes a volume that stays, with a backup before every new version |
| `--before <command>` | Runs in the new version before it starts, with the data and the variables of the app; for a migration. The image needs `sh` for it |
| `--health <port/path>` | A page that answers with a success code while the app works. Orcargo asks for it from a small container in the app's network |

Orcargo keeps the answers. `orcargo build` changes the ones you name again; `--before ''` and `--health ''` take one away.

**When a new version fails,** the version before runs again by itself:

| It fails | What happens |
|---|---|
| In the build | Nothing of the app changed; it runs on |
| In the backup | The version before starts again on its data |
| In the command before the start | The data goes back to the backup made just before, and the version before starts again |
| It ends, or its health page does not answer within two minutes | The same. What the new version wrote until then is lost |

Without a data folder the version before starts again too, and no data is put back. That also holds for a database elsewhere that your command
changes: Orcargo has no backup of that. When going back fails too, Orcargo stops and shows what you can do.

- **A data folder that you name later** is moved at once: the app stops, what it has there goes from its container into the volume, a
  first backup is made, and it starts again. When that fails, the app is as it was before. When it is cut off, as by a computer that goes off,
  nothing starts the app until you run the same command again, or save the answers again on the page.
- **Only the data folder moves.** Orcargo asks before other files that the app wrote in its container go; in a terminal `--yes` answers that beforehand.
- **A folder that the app does not have is refused,** as the rest of its container would go. For a folder that only a newer version has, start
  that version first. A folder that you change later must hold nothing that is not in the volume yet.
- **The folder of the code cannot hold the data.** A volume there would keep the code of the first version, so Orcargo refuses the `WORKDIR` of
  the image and the folders above it. When your app does not run as root, make the data folder in the `Dockerfile` with the right owner.
- **A health page that only the new version has**, when set by the owner, is asked of the version that runs now as well unless its code names
  its own page. Then its status is bad until the update. After a failure Orcargo takes the version before back when it runs, and says when its
  health was not verified.
- Do not write a secret in the command. The command can appear in the settings file, the history or the image label. Give the secret to the
  app as a variable.
- With a data folder the app has what a catalogue app has: [backups](#put-the-data-back) by hand and at fixed times, copies in S3, a
  number of archives to keep, and a last backup when it is removed. A restore drill works for catalogue apps only.
- An `orcargo.yaml` or `compose.yaml` of the app that you changed by hand is yours: Orcargo does not write these answers into it any more, and says so.

### Connect GitHub

As an owner, open **Settings** and choose **Connect GitHub**. For a repository owned by an organization, enter the
organization name and use a GitHub account that can register an App for it. Install the App on GitHub and choose the
repositories Orcargo may read. The App can read their contents and metadata. It has no write permission.

In **New app from code**, choose GitHub and select the repository. You can also choose a repository when changing an
existing app's Git source. To change which repositories Orcargo can read, open the installation at GitHub and change
its repository access. If a repository moves or changes its name, choose it again in the app's Git settings.

To remove a connection, first change the Git source of every app using it or remove those apps. Then remove the
connection from Settings and delete the App at GitHub using its settings link. Removing the connection clears the
panel's stored App credentials. Any copied installation token expires within an hour.

### Apps without a Dockerfile

Orcargo uses a Dockerfile when there is one. Otherwise, Railpack 0.46.2 checks the top of the code and shows what it found before building.

| App | Files Railpack looks for | How to choose a version |
|---|---|---|
| Node.js | `package.json` | Set `engines.node` in `package.json` or use `.node-version`. [Railpack Node.js docs](https://railpack.com/languages/node) |
| Python | `requirements.txt`, `pyproject.toml`, `Pipfile` or a standard entry file such as `main.py` or `app.py` | Use `.python-version`. [Railpack Python docs](https://railpack.com/languages/python) |
| Go | `go.mod`, `go.work` or `main.go` | Set the Go version in `go.mod`. [Railpack Go docs](https://railpack.com/languages/golang) |
| Static site | `index.html`, `public/` or `Staticfile` | Railpack supplies Caddy. [Railpack static site docs](https://railpack.com/languages/staticfile) |

Set `start` in `orcargo.app.yaml` to supply or override the start command. For example, Node.js can use the `start` script in `package.json`.
Listen on `0.0.0.0` so the gateway can reach the app. Set `port` in `orcargo.app.yaml` to give the running app a `PORT` variable.
Caddy uses that port and defaults to 80. Add a Dockerfile for other languages.

Images are roughly 200 to 750 MB, depending on the app. Builds fetch packages over the internet and images from `ghcr.io`.
Orcargo gives app secrets to the running app only. The process runs as root. Bring a Dockerfile to choose another user.

### Settings that travel with the code

A folder, zip file or Git repository can have an `orcargo.app.yaml` at the top of the code Orcargo builds.
Keep it in the copied code, along with any Dockerfile you use. Names excluded by `.gitignore` are left out.

```yaml
version: 1
build:
  dockerfile: docker/web.Dockerfile
  target: web
start: ./server --quiet
port: 3000
health: /health
before: ./migrate
```

| Key | What it does |
|---|---|
| `version` | Required. Use `1`. The file must be a regular file of at most 64 KB. |
| `build.dockerfile` | A path inside the copied code, without `..`, spaces or a leading dash. The default is `Dockerfile` at the top. |
| `build.target` | A Dockerfile stage. Its name starts with a letter. |
| `start` | Runs in place of the image’s start command, with `sh -c` for Dockerfile builds and `bash -c` for Railpack builds. |
| `port` | The port where the app listens, from 1 to 65535. |
| `health` | The page Orcargo asks on that port. It starts with `/` and needs `port`. |
| `before` | Runs with `sh` in the new version before it starts, with its data and variables. |

Give `start` and `before` on one line of at most 1000 characters. Orcargo passes `start` to the shell as written. To give the server
Docker's signals, use `start: exec ./server --quiet`. With steps before it, use `start: ./prepare && exec ./server --quiet` so the shell
can finish the preparation first.

For `before` and `health`, the code wins when it gives an answer. Otherwise the owner's answer stays in force. Each image carries its
answers, so going back uses that version's start and health page. The command before a start does not run on the way back.
The app's page shows which answers come from the code and which of yours they override.

The data folder, variables, secrets, limits and addresses belong on the server so the owner controls them. An unknown key refuses the build.

### Back to an earlier version

```sh
orcargo versions                                         # the last five that ran well before the one in use
orcargo rollback --to 20261230-143012 --database keep
```

![The window that goes back to an earlier version, with the choice about the data](images/versions.png)

In the browser, the card **Earlier versions** of the app does the same: **Go back…** beside a version. An operator may do that with the data as it is;
putting data back takes an owner, their password and the name of the app.

On the page and in `orcargo versions`, a version built from Git shows its short commit ID and title. A version built from a named zip upload
shows the file name.

In a terminal, run them in the folder of the app, or name its settings file with `--file`. Nothing is built again, so the version starts at once; Orcargo then
watches it for ten seconds. An app with a data folder needs your choice about the data, every time:

- **`--database keep`:** the version starts on the data as it is now. Later versions may have changed that data. When the version does not
  work with it, the one that ran before starts again by itself.
- **`--database restore`:** after a backup of now, the newest backup that was made while this version ran takes its place. That is also the one that a
  restore makes first, so look at the time in `orcargo versions`. Everything written since then is gone from the app. When that fails, `orcargo rollback --database restore` goes on with it.

You can go forward again the same way. The command before a start does not run on the way back. A backup that was removed, by the number you chose to
keep, cannot go back: then only `keep` is left.

**Images of older versions are removed** after an update that ended well: the version in use and the five before it stay, and so does a newer one
that you built and did not start yet. Data and backups are not touched.

An app from an image does the same with `orcargo rollback --to <tag>`. Orcargo has no backup of its data, so it always starts on the data as it is, and
its images are never removed. An app from the catalogue goes back one version only.

**From a Git server,** an owner uses **New app from code** in the browser and chooses **A Git server**. An app that gets a new key waits for you:
add the key that its page shows to the repository, then use **Build the newest commit** there, as for every later version. **Change the Git server**
sets another address or branch, or a new token. For the same address, a token that you leave empty stays.

The same in a terminal on the machine of the panel:

```sh
orcargo create blog --git git@git.example.com:team/blog.git
orcargo build blog                 # later: the newest commit
```

In both:

- **With SSH,** Orcargo shows the fingerprint of the server and asks whether it is the right one. Compare it with what the owner of the server
  publishes. Then it makes a key for this app alone and shows the public half: add that to the repository as a deploy key that may only
  read. When the server shows another key one day, nothing is fetched until you agree to the new one.
- **With `https`,** a public repository needs nothing. For a private one give a token, in a terminal with `--token`: Orcargo asks for it, and it does not show while you type. Make
  one that may only read this repository. Some servers want a certain name with it: `https://<name>@git.example.com/team/blog.git`.
- Another branch than the main one is taken when you name it, in a terminal with `--branch <name>`.

`orcargo build blog --git <address>` changes any of this later, also for an app that was made from a folder; the same address keeps its key.
Submodules and files in Git LFS are not fetched. The server must be reachable from a container: `localhost` is not this machine there.

![The card of the code of an app: its Git server, and that new commits go live by themselves](images/commits.png)

**New commits go live by themselves** for an app that you make with `orcargo create --git`, or in the browser while that box is ticked. While `orcargo serve` runs, it asks the Git server once
a minute for the newest commit of the branch, builds it, and updates to it as `orcargo update` does, without a question. Whoever may push to that
branch decides what runs on your server; `--no-follow` leaves it off. The card **Code** of the app says how it is, and an owner switches it there too.

```sh
orcargo follow blog                # how it is
orcargo follow blog off
orcargo follow blog on             # also for an app that was made before
```

- The first version is started by you; new commits count from then on.
- Each commit is tried once. When one does not build or does not work, the version before stays or comes back, the
  [chat of the alerts](#problems-and-alerts) is told, and the next commit is tried. `orcargo build` tries the same one again.
- When you go back to an earlier version, it pauses: that version stays until you switch it on again or start a newer one.
- It waits while another change of the app runs, while [releases are held](guide/updates.md#which-releases-an-environment-takes), and while the last change is not settled.
- A commit that you built with `orcargo build` and did not start is not started by itself either.

**Within seconds, with a webhook.** Without one a new commit is found within a minute, and nothing has to be set up. With one the Git server says
"look now", and Orcargo asks it at once. The app needs a public name at a [public gateway](guide/addresses.md) on Linux:

```sh
orcargo webhook blog on            # shows an address and a secret, the secret this once
orcargo webhook blog               # the address again, and what is still missing
orcargo webhook blog on --new-secret
orcargo webhook blog off
```

In the panel an owner finds the same on the page of the app, on the card **Code**: **Set up a webhook…**, once new commits go live by themselves.

- **GitHub, Gitea, Forgejo:** add a webhook to the repository with this address and secret, for pushes only.
- **GitLab** (19.0 or newer) makes a signing token itself. Give it the address first, then run `orcargo webhook blog on --token` and enter the
  token, or press **Enter a GitLab token…** in the panel; it does not show while you type. The older "secret token" of GitLab is sent as it is and is no signature, so it is not taken.
- A gateway that an older Orcargo made has to be made anew once: `orcargo gateway install --public`. It says so and asks; the names do not answer for
  a few seconds.
- What the message says is not used. Orcargo asks the Git server itself, and for messages at most every ten seconds, so a false or an old one changes nothing.
- When messages do not arrive, for example while `serve` is stopped, the look of every minute finds the commit.
- With SELinux, as on Fedora and RHEL, the system can forbid the gateway to reach `serve`. The Git server then shows `503` for its messages.

**What goes into the build** is a copy of the folder, without:

- what `.gitignore` names, there and in the folders below it, and in the folders above when they are in the same Git repository;
- the `.git` folder;
- every `.env` file, `.envrc` and `.env.*`, except `.env.example` and `.env.sample`. The output names them. An image keeps what is copied into
  it, so give the app its settings [as variables](#set-app-variables).

A secret in a file with another name is not recognised: name it in `.gitignore`. `.dockerignore` works too. A folder of more than 1 GB is refused.
For a zip file and for code from Git the same is left out, by the `.gitignore` files in it.

**What a build may use:**

- **Memory:** half of the machine, or what you give with `--memory 2GB`. It counts for all steps together. A build that needs more is stopped,
  and the apps that run go on.
- **Time:** 30 minutes.
- **One build at a time** on a machine. Another one waits, and of two that wait for the same app only the newest is built.

Builds run in a container of their own, `buildx_buildkit_orcargo-build0`, with BuildKit from Docker Hub. It is privileged, because it
makes containers itself, so **build only code that you trust**. It runs only during a build. It needs the buildx plugin of Docker
(`docker buildx version`; the package is `docker-buildx-plugin`).

Nothing removes what the builder keeps to be faster next time. `orcargo disk` shows the images. `docker buildx prune
--builder orcargo-build` empties what the builder keeps, and `docker buildx rm orcargo-build` removes it; the next build makes it again.

## After a restart of the machine

The app of an image, of code and of the catalogue has `restart: unless-stopped`. Docker starts it again
after the machine or Docker restarts, and also when the app ends by itself. An app that you, an
update or a backup stopped stays stopped. A new version that ends as soon as it starts is started
again and again by Docker until you go back or stop it; the update reports that it did not become
healthy.

## Apps made by an earlier version

Orcargo never rewrites the files of an app that exists. An app made before these changes keeps
working as it did: it does not start again by itself, and an app from an image has no update.
To change that by hand, as the account that runs `orcargo serve`, in the app's folder:

1. Add `restart: unless-stopped` under `app:` in `compose.yaml`.
2. For an app from an image with a tag such as `nginx:1.28`: write `image: "nginx:${APP_VERSION:?}"`
   in `compose.yaml`, add a line `APP_VERSION=1.28` at the top of `.env`, above the variables
   that Orcargo manages, and add to the environment in `orcargo.yaml`:

   ```yaml
       version_setting: APP_VERSION
       update:
         before_migrate: [docker compose pull app]
         after_migrate: [docker compose up -d app]
   ```

3. Choose **Start**. Docker makes the container again with the new settings.

## Import Compose in the terminal

Run `orcargo stacks compose site compose.yaml` to import a self-contained file. Read the preview
of published ports, host mounts and other host access, then approve the import. To paste from a
pipe, use `-` as the file and give `--yes` to approve the host access shown in the preview.
Once registered, open the app in the panel and choose **Start**, or run `docker compose up -d`
in its folder.

Use the adoption flow for projects that use includes, separate env or configuration files,
or build images from a Compose file.

## Start from the catalogue

Choose **New app from the catalogue** and select PostgreSQL, MariaDB, Valkey, Uptime Kuma, or
Gitea. Each app uses a named data volume. Database passwords are generated per app and kept in
the private dotenv file. For Uptime Kuma and Gitea, use the app's own first-user setup screen.
Choose SQLite in the Gitea setup to keep its database with the rest of the app's data.

`orcargo backup` pauses the catalogue app, archives its data volume, and resumes it if it was
running. Updates take a snapshot before the new container starts. Use tags in the same supported
series as the original image. On an approved rollback with a restore, the volume is restored
from the snapshot of that update. Keep the backup folder alongside the app's files when copying
the app for recovery.

## Put the data back

On the page of the app, **Put data back** lists its backups, and an owner puts one back: the app is backed up as it is now, stopped, given
the data of that moment and started. `orcargo backups` and `orcargo restore <name>` do the same in the folder of the app. Only a
backup of the version in use can be chosen; [updates](guide/updates.md#back-to-a-backup-of-your-choice) has the rules.

## Backups at fixed times

![The window for scheduled backups: every day at two times, and what happens then](images/backups.png)

An owner can let the panel back up a catalogue app by itself: on the page of the app, under **Scheduled backups**, or with
`POST stacks/<id>/backup-times` ([the API](api.md#post-stacksidbackup-times)). The times are in UTC, up to 24 a day; the page shows
them in your own time as well. The password is asked again, and the choice is written into the activity.

- `orcargo serve` makes them, so it must run all the time. The workspace panel makes none.
- **The app is stopped while its backup is made,** as with **Back up now**, and started again when it ran before.
- One that fails or is missed is shown under **Problems**, and sent to the chat of the alerts when one is set. The other
  rules are those of [a schedule in `orcargo.yaml`](guide/alerts.md#backups-on-a-schedule).
- Every backup is a full copy. Choose below how many stay, or the disk fills up.

## Copies on another machine

`orcargo copies init --env-file copy.env` in the folder of a catalogue app sends its backups to S3 storage from then on, sealed with a
passphrase. `orcargo panel copies init --env-file copy.env` does it for all of them and the panel itself. See
[copies of backups in S3](guide/copies.md).

## Keep only the newest backups

Every backup and every update of a catalogue app writes a full archive of its data into the
`backups` folder of the app, and by default nothing removes one. `orcargo status` and the panel
show how many archives there are and how large they are together, so a full disk does not come
as a surprise:

```text
  ok    backup archives  6 archives, 4.1 GB; all are kept, as no number was chosen
```

An owner can choose to keep only the newest ones, per app: on the page of the app in the panel,
under **Backups kept**, or with `POST stacks/<id>/backups` ([the API](api.md#post-stacksidbackups)).
Everybody who may open the app reads there how many archives there are, how large they are, what
is kept, and whether a backup left unfinished files. The password is asked again, and the choice is written
into the activity. The fewest that can be chosen is 2: an archive is only known to be good once it
was put back, so the one made a moment ago is never the only one.

What Orcargo does then, and what it never does:

- Older archives go only after a new backup was made and verified in the same run: after
  `orcargo backup`, **Back up now**, or an update that finished. A backup that failed or was
  broken off removes nothing.
- The archive that going back would put back for the last update stays, whatever the number is.
  It can be one more than the number.
- Nothing goes when the removal of the app has begun, while a restore drill reads an archive, or
  when the history, the choice or the folder cannot be read.
- Only finished archives that the backup script named are removed: `update-<number>.tar` and
  `manual.<8 characters>`, as regular files directly in `backups`. A link is never followed. Any
  other file there is yours and stays, and so does a file of a backup that did not finish;
  `status` counts those apart.
- What is about to go is written into the history file first. An archive that cannot be removed
  is told in the output, and the backup still counts as made.

This works for catalogue apps that were made before this feature too. For a stack with a backup
command of your own, Orcargo does not know where the archives are, shows nothing and removes
nothing: keep your own rule in that script.

## Set app variables

On a managed app, an owner can add, replace or remove variables. The panel shows variable names
and marks the secret ones. It saves the value to the app's private `.env` and seals it in the
store. The activity records the variable name. Start or update the app to apply the change.

An app of an image or of code passes these variables to its service. In an imported Compose file, reference
them for interpolation or give a service `env_file: .env`. Keep ordinary Compose variable
precedence in mind when setting variables in the host shell.

## Problems and alerts

`orcargo serve` watches every managed app once a minute, without a `watch` part in its files. **Problems** shows what it sees.
To be told in Telegram, an owner gives the panel one bot token and one chat; see
[alerts for apps made in the panel](guide/alerts.md#apps-made-in-the-panel). Until then the app is watched and nobody is told.

## Adopt or remove a stack

Orcargo uses its ordinary stack commands for the generated files. Adopting a stack registers its
existing folder and leaves its files and data there.

Creating an image or catalogue app in the panel requires a freshly confirmed owner session.
A pasted Compose file is reviewed and approved in the terminal, where Orcargo shows its host
access and published ports.

To remove a managed app, choose **Remove app** and type its name. For an app that has a backup
command, such as one from the catalogue or from code with a data folder, the background job must verify a final backup before it
removes the containers. A failed backup ends the job and leaves the containers in place, and
nothing in the request can skip that backup. Only an app that never ran is removed without one.

An app made from an image, or from code without a data folder, has no backup command, so Orcargo has no backup of it and cannot make
one. The page says so, and removes it only after you tick **I know that there is no backup** and
type its name. What is stored only inside its containers is lost then. The change is listed as
**Remove app without a backup**, with who asked.

A removal that was interrupted goes on when it is ordered again, without a second backup.
Its files, volumes and the backups that were made stay on the host.

After the containers, Orcargo removes the networks that Compose made for this app, such as
`<project>_default`, when nothing is attached to them. A network that another container is still
in, running or stopped, stays, and so does the gateway's and any network the app only used
(`external`). The job says which network stayed and why; that never makes the removal fail.
Remove such a network yourself with `docker network rm <name>` once nothing uses it.

A removed app stays on the list of stacks, marked as removed. The page leaves it out of **Stacks**
and of **Problems**, and the activity still opens its changes. `orcargo stacks` in the terminal
still shows it; `orcargo stacks remove <number>` takes it off the list for good. It is no longer
watched, tells nobody, and cannot be started, updated or removed again. Its name is free: a new
app may have the same name, as an app's folder and Compose project never come from its name.
