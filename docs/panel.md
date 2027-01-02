# The panel: people, roles and keys

- **Status:** built in 0.5.0. What is not proven yet is in the [roadmap](roadmap.md).
- The tests named here are the proof. When code and this page differ, one of them is wrong: do not just change the page.

## Two ways to open the same page

| | `orcargo web` | `orcargo serve` |
|---|---|---|
| For | One person, now and then, on their own machine | A machine that runs for others, always |
| Stacks | The folders you name, or the one here | The list of `orcargo stacks` |
| Who gets in | Whoever has the key in `web.key` | People with an account, and keys with a name |
| Alerts | No | Yes, for every stack that sets `watch`, and for every app made in the panel |
| Starts with the machine | No | Yes, after `orcargo service install` |

Both are the same server and the same rules. They differ in one part: what answers "who is this?". Both listen on `127.0.0.1` only.

**When the panel is down, another program can take its port** and get what the browser sends or types. So:

- With systemd, the system itself holds the port (a `.socket` unit), also while the panel restarts.
- A `serve` that did not get its port from the system ends all sessions when it starts. On a Mac this is always so.
- `web` makes a new key at every start, so a key that was taken is worth nothing later.
- The laptop's end of an SSH tunnel cannot be protected from here. The guide says so, and uses `-o ExitOnForwardFailure=yes`.

## Who may do what

| | viewer | operator | admin | owner |
|---|---|---|---|---|
| See stacks, status, versions and activity | yes | yes | yes | yes |
| Read logs, and what a change showed | | yes | yes | yes |
| Run the checks, start, stop, restart, update, go back, make a backup, answer a question | | yes | yes | yes |
| See the addresses of the stacks | yes | yes | yes | yes |
| Look at an address again | | yes | yes | yes |
| Add, give and remove addresses | | | yes | yes |
| Take a stack off the list | | | yes | yes |
| Make an app from an image or the catalogue | | | | yes |
| Check a configured SSH server or prepare, confirm and follow a workspace deployment | | | | yes |
| Let a release through that the rules of its environment refuse, with a written reason | | | | yes |
| See which backups can be put back | | yes | yes | yes |
| Put the data of a stack back, to a backup or together with the version | | | | yes |
| Manage variables of a managed app | | | | yes |
| See how many backup archives a catalogue app keeps, and how large they are | yes | yes | yes | yes |
| Choose how many of the newest backup archives of a catalogue app stay | | | | yes |
| Choose at which times backups of a catalogue app are made by themselves | | | | yes |
| Remove the containers of a managed app: after its final backup, or without one when it has no backup command and the owner says so | | | | yes |
| See whether somebody is told of problems in the apps made in the panel | yes | yes | yes | yes |
| Set, test and remove the chat that is told | | | | yes |
| See whether copies go to S3 storage, and when the last one arrived | yes | yes | yes | yes |
| Set and remove that storage; send a copy now | | | | yes |
| Invite, change and remove viewers and operators; end their keys | | | yes | yes |
| The same for admins and owners | | | | yes |

- **An existing stack is added in the terminal**, with `orcargo stacks add`. Its `orcargo.yaml` holds commands that run as the panel, so
  whoever adds one controls the panel. `serve` refuses a settings file, or a folder above it, that belongs to another user than the
  panel's or root, or that others can write; it looks again every time it reads the file.
- **The alert destinations are secrets of the panel.** The chat, webhook and email settings are sealed in the database.
  Their values go to `curl` on standard input. Only the request that sets a webhook receives its new signing secret.
  The activity records the destination kind. Failed tests give a reason and advice in the panel's own words.
  The tests check answers, logs, program arguments and database bytes for invented settings echoed back by `curl`.
- **The storage for copies is a secret of the panel,** and stands in a file of the data folder that only its owner reads, because Docker
  reads it from there. Its address, keys and passphrase are in no answer, no activity entry, no log line and no argument. Whoever may set it
  decides where the accounts of the panel go, so it takes an owner and a fresh password. A new one is kept only after it opened.
  *Proof:* tests set an invented secret and look for it in the answers, the activity and the arguments of Docker.
- **A viewer sees no text of programs:** no logs, and in status, history, activity and problems only how something ended, with
  "The details are for operators." instead. The numbers that Orcargo
  counts itself stay: how full the disk is and when the last backup was made. A failed migration can name a customer. Such text has a type of its own in the code, and one
  place leaves it out. *Proof:* a failing step prints a marker, and no answer to a viewer holds it.
- **There is always an owner who can sign in.** One with an unused invitation, or shut out, does not count. The one exception is a
  reset in the terminal (see "Locked out"): who runs it controls the machine and can make another link.
- **Nobody raises themselves.** A person gives at most a role that the table lets them manage, and never changes their own. Nor do
  they remove, shut out or make a link for themselves.
- **A role counts from the next request on,** because it is read with every request, not kept in the session.
- **Changes to people, roles, keys, links and the first owner are one transaction each** (`BEGIN IMMEDIATE`). It reads the role of the
  one who asks again, looks at the role of the one it is about, and counts the owners. *Proof:* two owners who lower each other at
  the same moment leave one.
- **One table in the code** names three things for every address of the API: the lowest role, whether a key may call it, and
  whom it may be about. An address without them is refused. *Proof:* one test asks every address as every role, with every kind
  of key and as nobody, about people of every role, and for a new role with the old and the new one.

## Signing in

The [workspace panel](guide/workspace.md) opens the same first-owner form.
Its accounts, setup link and panel lock belong to that workspace's data folder.
It shows remote environments from trusted workspace settings. Only an owner
can use the configured SSH target, and the job asks for approval before
sending release files. SSH runs without prompts and requires a known host key.

- **Names** have 1 to 64 characters of `a-z 0-9 . _ - + @`; capital letters count as small ones. So two names that look the same are
  the same.
- **The first owner.** `orcargo setup-link` on the machine makes a code of 32 random bytes and shows a link that holds it after a `#`
  (`#setup=`; a link of a person has `#link=`).
  `serve` does the same when it starts in a terminal. It works once, for 30 minutes, and only while there are no people; a new
  one ends the old one. It is shown only when the panel itself answers on the port. *Proof:* two requests at the same moment
  make one owner. A link is shown in a terminal and nowhere else: when the output is a pipe, a file or a service's log, the
  command refuses before it changes anything, and `serve` only says which command to run. Over SSH that is `ssh -t`.
- **The terminal finds the panel by what it holds.** For as long as it runs, `serve` holds a lock on `serve.lock` in the data
  folder, taken after its port is open and before the database is opened, and writes that port in it. When it is told to stop, it
  empties the file before its port closes, and keeps the lock until it ends. The file is opened only as a regular file, never
  through a link. Only the panel's user can write there, so nothing else can
  claim to be the panel. `orcargo setup-link` and `reset-password` read the port from it and need no connection, so they work
  also while the panel is flooded. Run them as the panel's user, with its data folder. Without an explicit `ORCARGO_DATA`,
  `reset-password` in a workspace uses its panel and starts it if needed, binding the port and taking the lock before making
  the link. On the shared panel, both commands require an existing lock holder. A second `serve` on the same folder is refused
  before it ends a session.
- **After a link is shown,** only a port that the system holds (systemd) is safe for its whole 30 minutes. When the panel opens
  its port itself and ends, another program of the machine can open it and be given the code by whoever follows the link.
- **Passwords:** 12 to 256 characters, any of them, and not one of the well-known ones (those of 12 characters or more among the
  100,000 most used of SecLists). Stored as Argon2id (19 MiB, 2 rounds), with the cost beside it. A sign-in with a password that was
  kept at another cost keeps it again at today's, so that after a raise all names take the same time again only after each person
  has signed in once.
- **A wrong try costs time.** One counter for each name counts wrong passwords and wrong codes together. It goes up in the
  database before the check, so tries at the same moment do not pass. A right sign-in takes back only its own try, never the
  count: a count can belong to more than one name. After five, the
  next try waits 1 second, then twice as long each time, up to 30 seconds. A count is forgotten after a day without a try.
- **No typed name is kept.** A name is counted in one of 65,536 buckets: HMAC-SHA-256 of the typed text with a random key that is
  sealed in the database. A count for each name would need a limit and something to remove, and strangers could use that to remove
  the count of a real name; and what is typed as a name is sometimes a password. Two names can share a bucket, and then its wait.
- **A stranger can only slow down strangers.** A browser that signed in once keeps a random token, stored as a hash, and has a
  counter of its own.
- **What remains.** Somebody who tries a name all the time can hold out a browser that never signed in as it. A link (see below) gets
  its person in all the same. A flood of sign-ins with invented names can hold out every browser that never signed in, for all
  names, and a flood of `POST setup` or `POST link` with made-up codes and names can delay who uses a real link; a browser that
  signed in before and who is signed in are not held out by either. Four people or more who misuse their access together can
  fill all 32 places. A stranger's connection can be dropped before its request was read, when 256 newer ones came in between,
  so a page tries again. Measured on a Mac: with 640 connections that only wait, or 240 that ask for everything at once, who is
  signed in got every answer. With about 300 or more that each send a whole request with a made-up session, nearly nobody gets
  in while it lasts: they wait for the same few lookups, and the oldest is closed before its turn. The commands in the terminal
  do not use the network, so `orcargo reset-password` works all the same. Two people together can also hold up the status of
  one stack; starting and stopping it is not held up.
  A limit for each address belongs in the proxy in front, when there is one.
- **Names do not leak.** A name that does not exist costs the same time and follows the same rules.
- **Sign-in cannot stop the panel.** Two passwords are computed at the same time and four may wait; more get `503`. A stranger (no
  session, known browser or working link) gets at most one of the two and two of the four, so strangers cannot fill what the others
  need. One person holds at most two places, however many sessions and browsers they use. The panel decides who is a stranger from
  what it checked itself.
- **A connection is not work.** Up to 256 connections may wait: still sending, being looked up, or refused. When there is no
  room, the one that waited longest is closed; taking connections never waits for anything else. Each has five seconds to send
  its request. The program raises its limit of open files to 1024, as far as the system lets it, and keeps the room at a quarter
  of that limit, so at the 256 files that a Mac gives a program by itself it is 64.
- **Places.** A request takes one of 32 places only when it is all here and it is known who asks. One person, with all their
  sessions and keys together, holds at most 8, and their keys at most 4 of those, so that a key in wrong hands leaves them room.
  A place is held until the work has ended and the answer is written or given up; more get `429`.
  What strangers ask for takes none of the 32. It runs at most eight at a time, apart for `hello`, signing in and links, so that
  a flood of one does not stop the others; `hello` needs none of them once there are people. A request with a link that waits,
  or from a browser that signed in before, is not one of them. Four callers are looked up at a time, as each opens the database.
- **A stack that hangs** has at most four requests in work that ask its programs (status, check, usage, logs), two of one
  person. Reading its files, ordering a change and answering a question are not held up by them.
- **A large answer comes in parts.** The history holds the newest 50 changes and says what to ask for the older ones; a change
  holds the newest 256 KiB of what it showed and says how many lines it left out.
- **A look that fails is not a refusal.** When the database cannot say who asks, the answer is `503`, so that a page keeps its
  session.
- **No other website can send anything.** Everything that changes needs `Content-Type: application/json`, and an `Origin`, when there is
  one, must be the panel's own.
- **An authenticator app** (TOTP, RFC 6238) is offered to everybody. One step early or late is accepted. The number of the last step
  is kept and only a later one counts, also when it is set up. Its secret is sealed in the database. An owner can make it required:
  who has none can then do nothing but set it up, and nobody can take their own away. A right password followed by wrong codes
  goes into the activity.
- **A session** is 32 random bytes; the database holds only its SHA-256. It ends after 7 days without use, after 30 days in any case,
  at sign-out, when the person is removed, and when the password or the authenticator changes (all but the one that changed it).
  The page sends it in a header: a cookie would go to every port of this machine. "Last used" is written at most once an hour, so
  the 7 days can be up to an hour shorter.
- **Important acts ask for the password again,** and the code when there is one, after 10 minutes: people, roles, making a key, the
  authenticator, taking a stack off, adding, giving and removing an address, setting and removing alert destinations, setting and removing the storage for copies, putting a
  database back, and starting a deployment. This belongs to the session, and signing in counts. Five wrong ones end the session; a right one
  never does: no more are checked at once than may still be wrong, and one too many is told to try again. Taking away
  your own access (a key, another session) never asks. Changing your password always asks for the old one, and the code when there
  is one; wrong ones count in the same way.
- **A clock that went back** shortens nothing: a confirmation from "later than now" counts for nothing, and a wrong try from "later
  than now" counts as one of now.

### Links that work once

The first owner, an invitation (3 days) and a reset (30 minutes) are the same thing.

- Only the SHA-256 is stored. The code travels in the body of a request, never in an address.
- The page takes the code out of the address at once and keeps it in memory only. After a reload it says to open the link again,
  when a form of a link was open in that tab and not sent. For that the tab keeps the kind of the link, never the code.
- A new link for a person ends the older ones. One made on the page never ends or replaces one made in the terminal, or else who
  took over an account could cancel the way back; a second one of the terminal does, and so does removing the person. A change of
  the password ends no link, for the same reason.
- A link ends with the person who made it, and their role is read again when it is used.
- **Nothing changes until it is used** (but see "Locked out"). Then, in one transaction: the new password; the end of the
  authenticator, of all sessions and keys, of the links that person made, of those the page made for them, and of the link itself;
  and a session for who used it. A link of the terminal that was not the one used still works; the page says until when.
  It signs in at once, so that nobody who tries the name can hold out who just chose a password.
- **Shut out,** for an account in wrong hands: whoever manages the person ends at once their password, authenticator, sessions,
  known browsers, keys, the links they made, and the links the page made for them. Ending only sessions and keys would leave the password to who has it, and the
  invitations they made. A reset link then lets the real person in.
- **Locked out:** `orcargo reset-password <name>` on the machine shows such a link. It takes effect **at once**: in the transaction
  that makes the link, it ends the same things as "shut out". Who can run it already controls Docker, and a link that waits could be
  undone by who is in the account. This may leave no owner who can sign in until the link is used; the command says so, the terminal
  can always make another link, and the setup link stays closed, because there are people. The command names the other owners who
  can still sign in.
- **When another owner is not to be trusted,** a reset of one account is not enough: a thief with the password of the only owner can
  invite a second one, who then removes the first. `orcargo reset-password <name> --shut-out-others` is the way of the terminal that
  always works. In one transaction: this name is an owner, made when nobody has it; everybody is shut out, not only owners, because
  an operator controls Docker; every link ends, also the setup link; and a reset link for this name is shown. The people stay in
  the list and get back in with new links.

## Keys for programs

- A key has a name, a role and an end (at most one year ahead; 90 days unless chosen). It is shown once. The database holds its
  SHA-256, and when it was last used.
- **At most operator, and only for the stacks.** No key can call an address about people, keys, sessions or the list.
- **It never outlives its person.** It ends when they are removed, when their role falls below that of the key, when they are shut
  out, and when the password is reset. A normal change of the password shows the keys and offers to end them.
- **While an authenticator is required,** the keys of a person who has none get no answer; they work again once it is set up. Before
  an owner switches it on, the page says how many people and keys that stops.
- **It answers only its own questions.** A key can say yes only to a change that the same key began. People may answer for each other,
  because somebody may have closed the page.
- It starts with `orc_`, so that scanners for leaked secrets can find it.

## Who did it

Every change writes down who asked for it: in the first line of its job file, in the history of versions, and in the activity.
An answer to a question holds who gave it.
From a terminal that is the name of the system's user; from a key, the name of the key and of its person. Signing in, wrong tries
after the fifth, and every change to people, roles, keys and the list go into the activity of the panel too, which
nobody can edit there. Names of people are shown to people who are signed in, never in alerts. A key is given no name of
another person or of the system's user, also not in the history and the job files; what its own person did keeps the name.

- The newest 10,000 changes are kept; apart from them the newest 2,000 entries about signing in, and apart from those the newest
  2,000 wrong tries, so that what strangers cause pushes out nothing else.
- A wrong try for a name that nobody has says only that: the text can be a password.
- The name of a key and the person it belongs to are apart, so that a name cannot pass for a person. Characters that are not seen,
  or that turn text around, are refused in the name of a key and replaced in every other text there, also in the name of the
  system's user.

## GitHub connections

An owner can connect a GitHub account or organization in Settings. Connecting or removing one asks for a fresh password
confirmation. Each connection shows the apps that use it. Change their Git source or remove them before removing the connection.
Delete the GitHub App in GitHub settings to end its access there. The panel backup includes the GitHub connections.

## Builds from the page

**Build and start** and **Build and update** give permission to start the version after the build and the machine check. Orcargo asks again
when the last change is unsettled. The build shows its stages as they happen, keeps the reason and a next step visible if it fails, and links
to an address when the app is running and has one. The app's versions show the Git commit and title or the zip file name when known.

## The API

Everything is under `/api/v1/`, in JSON. "Role" is the lowest one. "Key" says whether a key for programs may call it. `web` with its own
key counts as an operator, and has no people, keys or list to manage. It answers `GET addresses` and `look` only when it shows
the list of stacks; a page of folders has no addresses.

| Address | Role | Key | What |
|---|---|---|---|
| `GET hello` | nobody | | `{"mode": "key" \| "people", "setup": bool}`: which sign-in to show. Nothing else, no version |
| `POST setup` | the code | | `{code, name, password}` makes the first owner, and gives a session |
| `POST session` | nobody | | `{name, password, code?, device?}` gives `{token, device}`; `{"needs": "code"}` when the password is right and a code is missing |
| `POST link/look`, `POST link` | the code | | See whose link it is; choose the password, and get a session |
| `DELETE session` | viewer | no | Sign out here |
| `GET me` | viewer | no | Name, role, authenticator, sessions |
| `POST me/password`, `POST me/confirm` | viewer | no | Change it, with the old one; give it again for an important act. Both take the code when there is one |
| `POST me/authenticator`, `DELETE me/authenticator` | viewer | no | Begin (the secret, shown once) and finish with a code; take it away |
| `DELETE me/sessions` | viewer | no | Sign out everywhere else |
| `GET people` | admin | no | Name, role, authenticator yes or no, last seen |
| `POST people` | admin | no | Invite, with a role the caller may manage |
| `PATCH people/<id>`, `DELETE people/<id>`, `POST people/<id>/link`, `POST people/<id>/shut-out` | admin | no | Role; remove; a reset link; shut out. Only about somebody the caller may manage |
| `GET keys`, `DELETE keys/<id>` | viewer | no | Your own; an admin also those of people they manage |
| `POST keys` | operator | no | A new one, at most with your own role |
| `GET settings` | admin | no | Whether an authenticator is required, and how many people and keys requiring one stops |
| `PATCH settings` | owner | no | Require one, or stop requiring it. An owner without one of their own cannot require it |
| `GET activity` | viewer | yes | Changes of every stack and of the panel, newest first; entries about people for admins only |
| `GET problems` | viewer | yes | What the alerts see now, since when, and how many messages wait |
| `GET disk` | viewer | yes | The last look at what uses the disk: Docker's totals and the images no container uses. Asks Docker nothing. Without the names of images for a viewer |
| `POST disk/look` | operator | yes | Look now: Docker measures every image and volume. At most one at a time, and one in 60 seconds. Removes nothing |
| `DELETE stacks/<id>` | admin | no | Take it off the list |
| `POST apps/image` | owner | no | Use an image to make a stack. Requires a fresh confirmation |
| `POST apps/catalogue` | owner | no | Use a catalogue entry to make a stack. Requires a fresh confirmation |
| `POST uploads` | owner | no | Send a zip file with the code of an app, at most 200 MB. The only address that takes no JSON |
| `POST apps/code` | owner | no | Make an app of that file: build it and start it. Requires a fresh confirmation |
| `POST stacks/<id>/build` | owner | no | Build a new version of an app from a sent file or from its Git server, and update to it. Requires a fresh confirmation |
| `GET stacks/<id>/entries` | owner | no | The owner's data folder, command before a start and health page, plus the code's start command, command before a start and health page for the version named in the env file. The code's answers win where given. If they could not be read, the owner's answers are still returned |
| `POST stacks/<id>/entries` | owner | no | Set that, and move the data into a volume when the folder is a new one. The command runs in the container of the app only. Only an owner answers its question. Requires a fresh confirmation |
| `GET github` | owner | no | List connections and the apps using each one |
| `POST github/begin`, `POST github/finish` | owner | no | Register a private GitHub App. Requires a fresh confirmation |
| `GET github/<id>/repositories` | owner | no | List repositories the App may read, newest push first |
| `DELETE github/<id>` | owner | no | Remove an unused connection. Requires a fresh confirmation |
| `POST git/look` | owner | no | Ask a Git server for the key it shows. Requires a fresh confirmation, because this machine connects to that server |
| `POST apps/git` | owner | no | Make an app whose code is on a Git server. Requires a fresh confirmation |
| `GET stacks/<id>/git` | owner | no | Where the app takes its code from, and the public half of its key. Never a token or the private half |
| `POST stacks/<id>/git` | owner | no | Set that. Requires a fresh confirmation |
| `POST stacks/<id>/follow` | owner | no | Let new commits of the app go live by themselves, or not. Whoever may push to the branch decides what runs from then on. Requires a fresh confirmation |
| `GET stacks/<id>/webhook` | owner | no | Where the Git server of the app says that there is a new commit, and what is missing for that. Never the secret |
| `POST stacks/<id>/webhook` | owner | no | Make that address and its secret, give it another secret, or take it away. A new secret is in this answer only. Requires a fresh confirmation |
| `GET stacks/<id>/variables` | owner | no | List variable names and whether each is secret |
| `POST stacks/<id>/variables`, `DELETE stacks/<id>/variables` | owner | no | Set or remove a variable. Requires a fresh confirmation |
| `GET stacks/<id>/backups` | viewer | yes | How many backup archives a catalogue app keeps, their size, and how many were chosen to stay |
| `GET stacks/<id>/restore-points` | operator | yes | The backups that are there, with their version and why one cannot be put back |
| `GET stacks/<id>/versions` | operator | yes | The last versions of an app from code or an image, what they were made from when known, and why one cannot start again |
| `POST stacks/<id>/backups` | owner | no | Choose how many of the newest stay, or all. Requires a fresh confirmation. Removes nothing by itself |
| `POST stacks/<id>/backup-times` | owner | no | Choose the times of the day at which backups are made by themselves, or none. Requires a fresh confirmation |
| `POST stacks/<id>/remove` | owner | no | Confirm the app name and order a final backup and container removal. An app without a backup command needs `without_backup` too, and is removed without one |
| `GET alerts` | viewer | yes | Which alert destinations are set and since when |
| `POST alerts`, `DELETE alerts` | owner | no | Set or remove the chat. Requires a fresh confirmation |
| `POST alerts/test` | owner | no | Test the chat. The three tests share a 30-second wait |
| `POST alerts/webhook` | owner | no | Set the signed receiver and return its new secret. Requires a fresh confirmation |
| `DELETE alerts/webhook` | owner | no | Remove the signed receiver. Requires a fresh confirmation |
| `POST alerts/webhook/test` | owner | no | Test the signed receiver |
| `POST alerts/email` | owner | no | Set the mail server and addresses. Requires a fresh confirmation |
| `DELETE alerts/email` | owner | no | Remove the email destination. Requires a fresh confirmation |
| `POST alerts/email/test` | owner | no | Test email delivery |
| `GET copies` | viewer | yes | Whether an S3 storage is set for the copies of the panel, when the last one arrived, and what is wrong. Never the address or a key |
| `POST copies`, `DELETE copies` | owner | no | Try and set the storage; remove it, which leaves the copies there. Requires a fresh confirmation |
| `POST copies/send` | owner | no | Send a backup of the panel now |
| `GET addresses` | viewer | yes | Every address and its state, and the gateway; without text of programs for a viewer |
| `POST addresses`, `DELETE addresses/<id>`, `POST addresses/give` | admin | no | Add, remove, give a free name to a stack that waits. See [addresses](addresses.md) |
| `POST addresses/<id>/look` | operator | yes | Look again now |
| `GET stacks/<id>/services` | admin | no | The services of the Compose file and their ports, to add an address |
| `GET stacks`, `stacks/<id>/status`, `history`, `jobs`, `usage` | viewer | yes | As today, without text of programs for a viewer. A finding about the disk has its numbers in `disk`, one about a backup its moment in `time` |
| `GET stacks/<id>/check`, `logs`, `job` | operator | yes | As today |
| `POST stacks/<id>/act`, `reply` | operator | yes | As today. Putting data back (`rollback` or `back_to` with `restore`, or `restore`) takes an owner, no key, and a fresh confirmation. `act` also takes `{"do": "backup"}`: see [the API](api.md#a-backup-from-the-page) |

**The number of a stack is given once and never used again.** It is not its place in the list, so a page that is behind cannot act on
another stack.

Refusals: `401` when nobody is known, `403` when the role is not enough, `403` with `{"needs": "confirm"}` when the password must
be given again, `403` with `{"needs": "authenticator"}` for whoever must set one up first, `429` with `Retry-After` for the
waiting time or for too many at once, `503` when the panel cannot answer at this moment. The number of a person or key the caller may not see gives the same `404` as one that does not exist. Admins see
every person in the list, so one they may not manage gives `403`. A link that does not work gives `410`.

**While somebody must set up an authenticator,** they reach `GET me`, `POST me/confirm` (beginning one is an important act),
`POST me/authenticator` and `DELETE session`, and nothing else. The one place where every request comes in decides that.

[api.md](api.md) shows what each address takes and answers.

## What we decided against

| Idea | Why not |
|---|---|
| Accounts in `orcargo web` too | A person alone on their laptop gains nothing; the key file already belongs to them |
| Roles for each stack | Every app of one machine shares Docker. A role for one stack would promise a wall that is not there |
| Lock an account after wrong passwords, or a long wait | Anybody could lock the owner out |
| Keep the session in the browser for one tab only | A tab that is open sends it anyway, and everybody signs in again for each tab |
| Add a stack on the page | It would let an admin run any command, and so become the owner |
| Codes to print for a lost phone | `reset-password` on the machine and a link from an admin do the same, with nothing to lose |
| Signing in with GitHub or Google | It needs a public address, which comes in 0.24.0 |
