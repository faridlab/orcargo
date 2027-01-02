# The API of `orcargo serve`: what each address takes and answers

For who builds the page. [panel.md](panel.md) says who may call which address, and why. A test sends every request shown here
and compares what comes back, so this page is true: `src/accounts/tests/shapes.rs`.

## Every request

- Everything is under `/api/v1/`, on `127.0.0.1`. Send `Authorization: Bearer <token or key>`, except at the addresses for
  nobody: `hello`, `setup`, `session`, `link/look` and `link`.
- What is not a `GET` needs `Content-Type: application/json`, and an `Origin`, when sent, must be the panel's own.
- A request that takes nothing may have an empty body or `{}`. A field that is not shown here is refused.
- A field that is shown with a value and marked "may be left out" may also be `null`.
- A time is in seconds since 1970. A role is `viewer`, `operator`, `admin` or `owner`.
- A link that the panel gives is a `code`. The page shows `<its own origin>/#link=<code>`; the terminal's first link is
  `#setup=<code>`.

## Refusals

A refusal is a sentence as plain text, to show as it is, except where the page has to do something:

| Status | When |
|---|---|
| 400 | The request is not what the address takes (a body is always one object), or a name, password or number of days is not allowed |
| 401 | Nobody is known: sign in. At `session`, the name, password or code is wrong |
| 403 | The role is not enough, or it is yourself. At `me/confirm` and `me/password`, a wrong password or code |
| 403 `{"needs":"confirm"}` | Give the password again with `POST me/confirm`, then repeat |
| 403 `{"needs":"authenticator"}` | Set up an authenticator app first |
| 404 | No such address, or no person, key or stack with this number |
| 409 | It does not fit what is there now, such as a name that is taken |
| 410 | The link does not work any more |
| 429 | Wait as many seconds as `Retry-After` says: too many wrong tries, too many requests of one person at once (8, of which 4 by keys), a stack that answers slowly, or a test message of the alerts too soon after the last one |
| 503 | With `Retry-After`: too many requests or strangers at this moment, or who asks cannot be told now; try again, and keep the session. Without: a stack that cannot be used |

## Answers that come in parts

- `GET stacks/<n>/logs?name=<container>` gives the last 500 lines of that container, oldest first:
  `[{"time": "<as Docker writes it, in UTC>", "text": "..."}]`. `&lines=<number>` asks for another number, from 1 to 2000; anything
  else is refused with `400`. Fewer lines than asked means that there are no more.
- `GET stacks/<n>/history` gives `{"attempts": [...], "next": <number or null>}`: the newest 50 changes, oldest first. When
  `next` is a number, `?before=<next>` gives the 50 before them. A change that the rules of the environment refused and somebody let
  through has `let_through`, with the `reason` and the `refusals`. Going back after a failed update that no person asked for has
  `"by_itself": true`.
- `GET stacks/<n>/job` gives the newest lines that fit in 256 KiB, from the number asked for with `after=` on. `left_out` says
  how many lines before them are not in the answer. A line longer than a whole answer is cut and says so; `next` is still what to ask with `after=` for what comes later.

## A backup from the page

- `GET stacks` says for each stack whether it can be asked for: `"can_backup": true` when `backup.command` is set. A stack
  whose command is the one Orcargo wrote for a catalogue app also has `"backup_stops_app": true`: the app is stopped while the
  backup is made, and started again if it ran. Without that field it is **not known** what the command stops, because
  somebody else wrote it: say so, and do not say that the app keeps running.
- `POST stacks/<n>/act` with exactly `{"do": "backup"}` starts it, for an operator or a key of one, and answers
  `{"id": <number of the change>}`. Any other field is refused with 400. Without a backup command it is refused with 409 and
  nothing is written down; while another change of the page runs, with 409 too.
- It is a change like a restart: follow it with `GET stacks/<n>/job?id=<id>`. Its `title` is `Back up`. It ends with
  `"problem": null` only when the command worked and `backup.last_backup_command` reported a backup made during it. What
  the command prints is never kept. It is in `GET activity` as a `job`, with who asked.
- `GET stacks/<n>/history` has `last_backup`: the newest backup made by `orcargo backup`, the page, a restore or the removal of an app
  that ended well, as `{"started": 1800000000, "finished": 1800000060, "succeeded": true, "by": <who, or null>}`. `null`
  means that no such backup is written down, **not** that there is no backup: one made by an update or by a timer of the
  system is not in it. The line `backup` of `GET stacks/<n>/status` asks the stack itself how old its newest backup is.

## Putting a database back from the page

- `POST stacks/<n>/act` with `{"do": "rollback", "database": "restore"}` makes a backup first and changes nothing when that fails.
  It takes an **owner who gave the password again**: a key and every other role get `403`, and an owner `{"needs":"confirm"}` when
  the password was given too long ago. `"database": "keep"` and `null` stay open to an operator and a key of one.
- Without a backup command it is refused with `409`, unless the request has `"without_backup": true`. That word is taken for a stack with
  one too, for when the backup fails, and with anything but a restore it is `400`. The change is then named `Go back without a backup`.
- The page of `orcargo web` has no accounts: who holds its key may order it.

### To a backup of your choice

`GET stacks/<n>/restore-points`, for an operator or a key of one, lists the newest 100 backups that are there, newest first:

```json
{
  "format": 1,
  "version": "1.2.0",
  "blocked": null,
  "backups": [
    { "name": "manual-1800000000.sql", "time": 1800000000, "bytes": null, "version": "1.2.0", "refused": null },
    { "name": "update-1799990000.sql", "time": 1799990000, "bytes": null, "version": "1.1.0",
      "refused": "it was made with 1.1.0, and 1.2.0 is in use" }
  ],
  "left_out": 0,
  "can_backup": true
}
```

- `refused` says why that one cannot be put back now, `blocked` why none can. `bytes` and `version` are `null` when not known.
- It runs a command of the stack, so ask when somebody looks, not every few seconds. `409` means that Orcargo does not know the backups of
  this stack, `503` that they could not be listed now.
- `POST stacks/<n>/act` with `{"do": "restore", "backup": "manual-1800000000.sql", "made": 1800000000, "name": "shop"}` puts one back, for the
  same owner as above. `made` is its `time` in the list, and `name` the name of the stack as the person typed it: another one is `400`. A
  backup is made first; `"without_backup": true` goes without.
- `GET stacks/<n>/history` has `last_restore`: `{"started", "finished", "succeeded", "proven", "backup", "made", "version", "kept", "message",
  "by"}`, or `null`. `kept` is the moment of the backup made just before, and `succeeded` is `null` without a known end.

### Together with an earlier version

An app made in the panel from code or from an image has `"versions": true` in `GET stacks`. For any other stack the address answers `409`.

### `GET stacks/<id>/versions`

`GET stacks/<n>/versions`, for an operator or a key of one, lists the last five that ran well before the one in use, the last one first:

```json answer
{
  "format": 1,
  "version": "20261230-100000",
  "source": {"commit":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","title":"Add a page"},
  "data": true,
  "blocked": null,
  "earlier": [
    { "version": "20261229-100000", "source": {"file":"blog.zip"}, "started": 1800000000, "backup": 1800003600, "refused": null },
    { "version": "20261220-100000", "source": null, "started": 1799000000, "backup": null,
      "refused": "its image is not on this machine any more, so the code has to be built again" }
  ]
}
```

```json answer
{"format":1,"version":"1.28","source":null,"data":false,"blocked":null,"earlier":[]}
```

- `source` describes the image of each version. For Git, `commit` is a 40- or 64-digit hex ID and `title` is its first line, which may be empty.
  For a named zip upload, `file` is its name. An unknown or unreadable source is `null`.
- `data` says whether Orcargo makes backups of the app. `started` and `backup`, the moment of the newest backup made while that version ran, are
  `null` when there is none. `refused` and `blocked` are as above.
- `POST stacks/<n>/act` with `{"do": "back_to", "version": "20261229-100000", "data": "keep"}` starts it on the data as it is, for an operator or a
  key of one. When it does not work, the version in use starts again by itself. An app with `"data": false` needs no `data` in the order.
- `"data": {"restore": {"made": 1800003600, "name": "blog"}}` puts that backup back too, for the same owner as above, with `name` as the person
  typed it. `made` is `backup` in the list: when another one is the newest by now, nothing is changed. `"without_backup": true` stands beside them.

## Before signing in

### `GET hello`

`mode` is `key` for `orcargo web`, where the page asks for its key, and `people` for `serve`. With `setup` there is nobody
yet, and the link of the terminal makes the first account.

```json answer
{ "mode": "people", "setup": true }
```

### `POST setup`

```json request
{ "code": "of the link", "name": "ann", "password": "at least 12 characters" }
```

```json answer
{ "token": "the session", "device": "keep it in this browser" }
```

### `POST session`

`code` is the code of the authenticator app, and `device` what this browser got the last time; both may be left out.

```json request
{ "name": "ann", "password": "secret words here", "code": "123456", "device": "kept by this browser" }
```

```json answer
{ "token": "the session", "device": "keep it in this browser" }
```

```json answer
{ "needs": "code" }
```

### `POST link/look`

`kind` is `invitation`, `reset` or `first_owner`; for the last one `name` is `null`.

```json request
{ "code": "of the link" }
```

```json answer
{ "kind": "invitation", "name": "vic", "role": "viewer" }
```

```json answer
{ "kind": "first_owner", "name": null, "role": "owner" }
```

### `POST link`

```json request
{ "code": "of the link", "password": "at least 12 characters" }
```

```json answer
{ "token": "the session", "device": "keep it in this browser" }
```

## Your own account

### `DELETE session`

```json answer
{}
```

### `GET me`

With `must_set_up`, the page shows only the setting up of an authenticator app and signing out.
`terminal_link_until` is not `null` while a link made in the terminal for this person still works: using another link does not
end it, so the page says until when.

```json answer
{
  "id": 1, "name": "ann", "role": "owner", "authenticator": false, "must_set_up": false, "terminal_link_until": null,
  "sessions": [{ "id": 1, "made": 1800000000, "seen": 1800000000, "current": true }]
}
```

```json answer
{
  "id": 1, "name": "ann", "role": "owner", "authenticator": false, "must_set_up": false,
  "terminal_link_until": 1800001800, "sessions": [{ "id": 1, "made": 1800000000, "seen": 1800000000, "current": true }]
}
```

### `POST me/password`

`code` may be left out. `keys` are the keys of the person, which stay: offer to end them.

```json request
{ "old": "the password of now", "new": "the new password", "code": "123456" }
```

```json answer
{
  "keys": [{ "id": 1, "person": 1, "person_name": "ann", "name": "ci", "role": "viewer", "made": 1800000000,
             "ends": 1807776000, "used": null }]
}
```

```json answer
{ "needs": "code" }
```

### `POST me/confirm`

`code` may be left out.

```json request
{ "password": "the password of now", "code": "123456" }
```

```json answer
{}
```

```json answer
{ "needs": "code" }
```

### `POST me/authenticator`

First with nothing: the secret is shown this once. Then with a code of the app.

```json request
{}
```

```json answer
{ "secret": "base32, to type into the app", "address": "otpauth://... for a picture to scan" }
```

```json request
{ "code": "123456" }
```

```json answer
{}
```

### `DELETE me/authenticator`

```json answer
{}
```

### `DELETE me/sessions`

Signs out everywhere else.

```json answer
{}
```

## People

For admins and owners. `invited` never had a password; `shut_out` had one taken away; both wait for a link.

### `GET people`

`seen` is `null` for who never signed in.

```json answer
[
  { "id": 1, "name": "ann", "role": "owner", "authenticator": false, "invited": false, "shut_out": false,
    "seen": 1800000000 },
  { "id": 2, "name": "new.one", "role": "viewer", "authenticator": false, "invited": true, "shut_out": false,
    "seen": null }
]
```

### `POST people`

```json request
{ "name": "vic", "role": "viewer" }
```

```json answer
{ "id": 2, "code": "of the link, shown once, for 3 days" }
```

### `PATCH people/<id>`

```json request
{ "role": "operator" }
```

```json answer
{}
```

### `DELETE people/<id>`

```json answer
{}
```

### `POST people/<id>/link`

```json answer
{ "code": "of the link, shown once" }
```

### `POST people/<id>/shut-out`

```json answer
{}
```

## Keys for programs

A key starts with `orc_`. It is sent like a session, and reaches the stacks, the activity, `GET addresses` and, as an
operator, `POST addresses/<id>/look` only.

### `GET keys`

`used` is `null` for a key that was never used.

```json answer
[
  { "id": 1, "person": 1, "person_name": "ann", "name": "ci", "role": "viewer", "made": 1800000000, "ends": 1807776000,
    "used": null },
  { "id": 2, "person": 1, "person_name": "ann", "name": "ci", "role": "operator", "made": 1800000000,
    "ends": 1807776000, "used": 1800000000 }
]
```

### `POST keys`

`days` may be left out: 90.

```json request
{ "name": "ci", "role": "operator", "days": 30 }
```

```json answer
{ "id": 1, "key": "orc_..., shown once", "ends": 1802592000 }
```

### `DELETE keys/<id>`

```json answer
{}
```

## The panel

### `GET stacks/<id>/status`

Returns the same format 1 report as `orcargo status --json`. A failed container or one with health
`starting` or `unhealthy` can have a `why` object. Services with no container or with a disabled
profile omit it. Within `why`, only `reason` is required. Docker can report an `exit_code` after a
container ends, `out_of_memory` when true, and `restarts` when greater than zero. The last failed health
check appears in `check` and up to ten recent log lines appear in `lines`, when available and the
settings can be read. Viewers see "The details are for operators." in each of those fields when present.

```json answer
{
  "format": 1,
  "command": "status",
  "name": "shop",
  "environment": "dev",
  "outcome": "fail",
  "services": [
    {
      "service": "app",
      "container": "shop-app-1",
      "version": "1.0",
      "state": "exited",
      "health": "-",
      "since": "Exited (137) 2 seconds ago",
      "outcome": "fail",
      "why": {
        "reason": "It ran out of memory and was ended. Docker started it again 4 times.",
        "exit_code": 137,
        "out_of_memory": true,
        "restarts": 4,
        "check": "connection refused",
        "lines": "first line\nsecond line"
      }
    }
  ],
  "findings": []
}
```

### `GET activity`

Newest first, 50 at a time. `next` is what to ask for the older ones with `?before=`, or `null`. `unread` are the numbers of
stacks whose files cannot be read. `by` says who: a person, a key and its person, the user of a terminal (with `key` when it was a [deploy key](guide/servers.md#a-key-that-may-only-change-the-version)), `{"kind":"web_key"}`,
`{"kind":"schedule"}` for a backup at the times that were set, `{"kind":"commit"}` for a new commit that went live by itself, or `null` for somebody unknown. An entry is one of three, told apart by `source`:

- `panel`: signing in, and changes to people, keys, the list, the alert destinations and the storage for copies. `what` is a word such as `invited`; `person` is the person of
  a key, else empty. Only admins and owners get those about people. `taken_back` is the terminal shutting everybody out.
- `version`: an update, rollback or first start, from the history of a stack. `finished` and `ending` are `null` when it was
  interrupted or runs; `job` is the change of the page that did it, else `null`. `proven` tells whether something
  showed that the version works, and not only runs; `null` when it failed or that was not written down.
- `job`: anything else that was ordered on a page, such as a restart. `finished` and `problem` may be `null`.

A viewer reads "The details are for operators." in `message` and `problem`.

```json answer
{
  "entries": [
    { "source": "panel", "at": 1800000000, "by": { "kind": "person", "id": 1, "name": "ann" }, "what": "signed_in",
      "about": "ann", "person": "" },
    { "source": "panel", "at": 1800000000, "by": null, "what": "setup_link", "about": "the first owner", "person": "" },
    { "source": "panel", "at": 1800000000, "by": { "kind": "person", "id": 1, "name": "ann" }, "what": "key_made",
      "about": "operator: ci", "person": "ann" },
    { "source": "job", "at": 1800000000, "by": { "kind": "key", "id": 1, "name": "ci", "person_id": 1, "person": "ann" },
      "stack": 0, "name": "shop", "environment": "dev", "job": 1, "title": "Start everything", "finished": null,
      "running": false, "problem": "what went wrong" },
    { "source": "version", "at": 100, "by": null, "stack": 0, "name": "shop", "environment": "dev", "change": "update",
      "from": "1.0", "to": "1.1", "finished": 101, "ending": "failed", "proven": null, "message": "what went wrong", "job": null }
  ],
  "next": null,
  "unread": []
}
```

### `GET settings`

`would_stop` counts who has no authenticator app: people, who could then only set one up, and their keys.

```json answer
{ "authenticator_required": false, "would_stop": { "people": 1, "keys": 1 } }
```

### `PATCH settings`

For owners. One without an authenticator app of their own cannot require one.

```json request
{ "authenticator_required": true }
```

```json answer
{ "stopped": { "people": 1, "keys": 1 } }
```

### `POST apps/image`

A confirmed owner session makes a stack from an image reference. The number identifies the stack
when the panel refreshes its list.

`can_update` says whether an update can change the image. It is `false` for a reference with a
digest, such as `nginx@sha256:…`: that app stays at exactly that image.

```json request
{"name":"site","image":"nginx:1.28"}
```

```json answer
{"number":1,"can_update":true}
```

### `POST uploads`

An owner sends the code of an app as a zip file. The body is the file itself with `Content-Type: application/zip`, not JSON, and at most 200 MB.
The answer names the file for one of the next two addresses. A person has at most one file here: a new one takes the place of the last, and a
file that was not used goes when the panel starts again. One file at a time is taken in; another one gets `503` and `Retry-After`.

A request that says it is larger is closed without an answer, as every request that is too large.

```json answer
{"upload":"0123456789abcdef0123456789abcdef"}
```

### `POST apps/code`

A confirmed owner makes an app of the code that was sent. It is built and started in a change of its own: `id` is
its number, for `GET stacks/<number>/job`. `410` when the file is not here any more: send it again. A name that is refused does not use the file up.

`entries` can be left out. It says what makes a new version safe, with the `entries` of [`POST stacks/<id>/entries`](#post-stacksidentries).
The optional `file` gives the zip file's name for display. Orcargo keeps the last part of the name, up to 200 characters.
Control characters are refused with `400`.

```json request
{"name":"blog","upload":"0123456789abcdef0123456789abcdef"}
```

```json request
{"name":"blog","upload":"0123456789abcdef0123456789abcdef","entries":{"data":"/data","before":"./migrate","health":"3000/health"}}
```

```json request
{"name":"blog","upload":"0123456789abcdef0123456789abcdef","file":"blog.zip","entries":{"data":"/data","before":"./migrate","health":"3000/health"}}
```

```json answer
{"number":1,"id":1}
```

### `POST stacks/<id>/build`

A confirmed owner builds a new version of an app that was made from code, and updates to it when the build works. While the build runs, the
version before goes on. `from_code` in `GET stacks` says which apps take this. The answer is the number of the change.
After the build, Orcargo checks the machine and starts the version. It asks before starting only if the last change of an app that worked before is unsettled.

```json request
{"upload":"0123456789abcdef0123456789abcdef"}
```

```json request
{"upload":"0123456789abcdef0123456789abcdef","file":"blog.zip"}
```

```json answer
{"id":2}
```

The optional `file` follows the same rules as for `POST apps/code`. With `file` but no `upload`, the answer is `400`.
With `{}`, the newest commit of the Git server of the app is built. The answer is `409` when it has none.
The job is titled `Build <version>` and prints `Version <version> is built.` once the image is ready, before checking the machine.

### `GET stacks/<id>/entries`

The owner's answers for an app from code are `data`, `before` and `health`. An answer of `null` means none. `409` for an app that was not made from code, and for one whose
`orcargo.yaml` or `compose.yaml` was changed by hand. `moving` is `null`, or the three answers that a move of the data was bringing when it was
cut off. Nothing starts the app then until they are sent again.

The `code` object has `start`, `before` and `health` for the version named in the env file. Each is a string or `null` if the code gives no answer.
Its health page uses the same port and path form as the owner's. Where the code gives an answer, it wins.
An image with no label gives no code answers.
If the version or its image label could not be read, `code` is `null` and the owner's answers are still returned.

```json answer
{"data":"/data","before":"./migrate","health":"3000/health","moving":null,"code":{"start":"./serve","before":null,"health":"3000/ready"}}
```

```json answer
{"data":"/data","before":"./migrate","health":"3000/health","moving":null,"code":null}
```

### `POST stacks/<id>/entries`

A confirmed owner sets all three; one that is `null` or left out is taken away. `data` is the folder in the container that holds the data, `before`
a command that runs in the new version before it starts, and `health` the port and path of a page that answers while the app works. `was` holds the
owner's answers from `GET`. When they have changed by now, the answer is `409` and nothing is written over. `400` when one of them cannot be used, and
when a data folder would be taken away: it can only become another one.

The answer is the number of a change, because a new data folder moves the data of the app into a volume: the app stops for it. The change asks
before files outside that folder go, and only an owner can answer that. See [what makes a new version safe](apps.md#start-from-code-in-a-folder).

```json request
{"entries":{"data":"/data","before":"./migrate","health":"3000/health"},"was":{"data":null,"before":null,"health":null}}
```

```json answer
{"id":3}
```

### `GET github`

An owner sees the connected GitHub accounts and the apps using each. This reads the panel's records.

```json answer
{"connections":[]}
```

```json answer
{"connections":[{"number":1,"account":"team","organization":true,"app":"orcargo-3f9a2c","install":"https://github.com/apps/orcargo-3f9a2c/installations/new","settings":"https://github.com/organizations/team/settings/apps/orcargo-3f9a2c","since":1800000000,"apps":["blog"]}]}
```

### `POST github/begin`

A confirmed owner begins registering an App. Use `null` for a personal account and the panel's own origin as shown in
the browser. Post `manifest` as a form field to `action` in the same tab.

```json request
{"organization":"team","origin":"http://127.0.0.1:7420"}
```

```json answer
{"action":"https://github.com/organizations/team/settings/apps/new?state=invented","manifest":"{}"}
```

### `POST github/finish`

A confirmed owner sends the code and state that GitHub returned to the panel page. The state lasts an hour and can be
used once, from the same sign-in. A missing or wrong state or an account already connected gives `409`. Open `install`
at GitHub and choose repositories for the App.

```json request
{"code":"invented-code","state":"invented"}
```

```json answer
{"number":1,"account":"team","install":"https://github.com/apps/orcargo-3f9a2c/installations/new"}
```

### `GET github/<id>/repositories`

An owner sees up to 1,000 readable repositories, newest push first. `pushed` is seconds since 1970 or `null`.
`more` indicates more results. An App with no active installation has `installed: false`.

```json answer
{"installed":true,"repositories":[{"id":123,"name":"team/blog","private":true,"branch":"main","pushed":1800000000}],"more":false}
```

```json answer
{"installed":false,"repositories":[],"more":false}
```

### `DELETE github/<id>`

A confirmed owner removes a connection. If apps use it, the response is `409` and names them.
The activity records `github_connected` and `github_removed` with the GitHub account name.

```json answer
{}
```

### `POST git/look`

A confirmed owner asks a Git server for its key, before anything is made. An address with SSH gives the key to compare with what the owner of the
server publishes. One with `https` gives `null`: its certificate says who it is. The first look can take a minute, because Docker gets an image.

```json request
{"address":"git@git.example.com:team/blog.git"}
```

```json answer
{"server":{"kind":"ED25519","fingerprint":"SHA256:invented"}}
```

```json answer
{"server":null}
```

### `POST apps/git`

A confirmed owner makes an app whose code is on a Git server. Nothing is built yet: `POST stacks/<id>/build` with `{}` does that.
`branch` is left out for the main one, and `token` for a public repository. An address with SSH takes no token and needs the
`fingerprint` that the person agreed to; when the server shows another key by now, the answer is `409` and there is no app.

`entries` can be there as in `POST apps/code`. With `"follow": true`, new commits go live by themselves after the first version; without it they do not.

`key` is the public half of the new key of this app. It has to be added to the repository, as a deploy key that may only read, before the
first build. It is `null` when there is none to add. No address ever answers with a token or the private half.

```json request
{"name":"notes","git":{"address":"git@git.example.com:team/blog.git","branch":"main","token":null,"fingerprint":"SHA256:invented"},"follow":true}
```

A connected GitHub repository uses its connection and repository numbers. It takes an optional branch. Mixing these
fields with a Git address, token or fingerprint gives `400`.

```json request
{"name":"blog","git":{"github":{"connection":1,"repository":123},"branch":null}}
```

```json answer
{"number":3,"key":"ssh-ed25519 AAAA… orcargo"}
```

```json answer
{"number":3,"key":null}
```

### `GET stacks/<id>/git`

Where an app takes its code from, for an owner. `git` is `null` for an app from a zip file or a folder. `token` says whether the app has
one. For a GitHub source `token` is false and `github` names the connection and account. Other Git sources have
`github: null`. `409` for an app that was not made from code.

`follow` says whether new commits go live by themselves. It is `null` when that cannot be read; none does then. `state` is `off`, `on`, `not_yet` (a
person starts the first version), `paused` (somebody went back to `version`, at `since`) or `waits` (`why` says what has to end first).

```json answer
{"git":{"address":"git@git.example.com:team/blog.git","branch":"main","key":"ssh-ed25519 AAAA… orcargo","token":false,"github":null,
  "follow":{"state":"not_yet","version":null,"since":null,"why":null}}}
```

```json answer
{"git":{"address":"https://github.com/team/blog.git","branch":null,"key":null,"token":false,"github":{"connection":1,"account":"team"},
  "follow":{"state":"off","version":null,"since":null,"why":null}}}
```

### `POST stacks/<id>/git`

A confirmed owner sets another address or branch, or gives a new token, also for an app that was made from a zip file. The fields are those of
`POST apps/git`. For the same manually entered address the key stays, and the token too when none is given. `key` is there only when it is a new one.

```json request
{"address":"git@git.example.com:team/blog.git","branch":"main","token":null,"fingerprint":"SHA256:invented"}
```

```json request
{"github":{"connection":1,"repository":123},"branch":null}
```

```json answer
{"key":null}
```

### `POST stacks/<id>/follow`

A confirmed owner lets new commits go live by themselves, or not any more. `on` also ends a pause. `409` for an app without a Git server. The activity
has it as `follow`.

```json request
{"on":true}
```

```json answer
{}
```

### `GET stacks/<id>/webhook`

Where the Git server of an app says that there is a new commit, for an owner. `webhook` is `null` when there is none. `addresses` has one for each
public name of the app, and `missing` says in words what has to be there before a message gets through. The secret is in no answer but the one that
made it.

```json answer
{"webhook":{"addresses":[],"missing":["a public gateway: `orcargo gateway install --public`"]}}
```

### `POST stacks/<id>/webhook`

A confirmed owner makes a webhook, or gives the one that is there another secret; the address stays. `token` is the signing token that GitLab made; without
it `secret` is a new one, in this answer only. `"on": false` takes the webhook away. `409` for an app without a Git server. The activity has it as
`webhook`.

```json request
{"on":true,"token":null}
```

```json answer
{"secret":"invented"}
```

### `POST apps/catalogue`

A confirmed owner makes a stack using `postgresql`, `mariadb`, `valkey`, `uptime_kuma`, or `gitea`.

```json request
{"name":"database","recipe":"postgresql"}
```

```json answer
{"number":2,"can_update":true}
```

### `GET stacks/<id>/variables`

The names of a managed app's variables and whether they are secret.

```json answer
[{"name":"KEY","secret":true}]
```

### `POST stacks/<id>/variables`

A confirmed owner sets a variable. Its value is used on the next start or update.

```json request
{"name":"KEY","value":"synthetic-secret","secret":true}
```

```json answer
{}
```

### `DELETE stacks/<id>/variables`

A confirmed owner removes a variable from future starts.

```json request
{"name":"KEY"}
```

```json answer
{}
```

### `GET stacks/<id>/backups`

The archives in the backup folder of a catalogue app made in the panel, for everybody who may
look. Only finished archives of Orcargo's own backup script count: `update-<number>.tar` and
`manual.<8 characters>`, as regular files with something in them. `unfinished` are the files a
backup left that did not finish; Orcargo never removes them. `keep` is how many of the newest stay
after each backup, and `null` means that all are kept.

A number that is `null` could not be read: it is not known, never zero. With
`"keep_unknown": true` the choice itself cannot be read, and nothing is removed until an owner
chooses again. `times` are the times of the day, in UTC, at which a backup is made by itself, and
`next` is when the next one is; no times mean none, and `null` that the choice cannot be read. For an app whose backup command Orcargo did not write, the answer is `409`: where
that app keeps its backups is not known. A stack that was not made in the panel answers `404`.

```json answer
{"archives":4,"bytes":1048576,"unfinished":0,"unfinished_bytes":0,"keep":null,"least":2,"most":1000,"times":[],"next":null}
```

### `POST stacks/<id>/backup-times`

A freshly confirmed owner chooses at which times of the day a backup is made by itself: up to 24, in
UTC, or an empty list for none. `serve` makes them, and follows a change within a minute. The choice
is written into the activity as `backup_times`. It is refused as the number of backups to keep is.

```json request
{"times":["02:30"]}
```

```json answer
{}
```

### `POST stacks/<id>/backups`

A freshly confirmed owner chooses how many of the newest archives stay: a number from `least` to
`most`, or `null` to keep all again. The field must be there. Nothing is removed by this request.
After the next backup or update that was made and verified, the older archives go, under the
lock of the change. The archive that going back would put back for the last update always stays.
The choice is written into the activity as `backups_kept`.

`400` for a number outside the range, `409` while another change holds the app, when its removal
has begun, or when Orcargo did not write its backup command.

```json request
{"keep":3}
```

```json answer
{}
```

### `POST stacks/<id>/remove`

A freshly confirmed owner orders removal of a managed app. Its ID is used with the stack's usual
job endpoint. What comes before the containers go is decided by Orcargo from the app's settings
file, when the request comes and again under the lock of the change:

- An app with `backup.command` gets a verified final backup first, always. A failed backup ends
  the job and leaves the containers. `"without_backup": true` is refused for it with `400`.
- An app without one, such as an app made from an image, is removed only with
  `"without_backup": true` besides its name. Without that field the answer is `409`, says that
  Orcargo has no backup of this app, and nothing begins. With it no backup is made: what is stored
  only inside the containers is lost. The job is named `Remove app without a backup` in the list of
  changes, with who asked.

Files and volumes stay in both cases. The networks that Compose made for the app go after its
containers when nothing is attached to them. One that stays is a line of the job, such as
`The network <name> stays: a container is still attached to it. …`, and the job still ends well.

Afterwards the app is still in `GET stacks`, with `"removed": true`, so that its changes can be
opened; the page leaves such an entry out of its list. `GET problems` has no entry for it. The addresses that were added to
it are taken away within seconds, written into the activity as `address_released` with `by` `null`, and another stack can have
them at once; a new address for it is refused with `409`. Asking
for its removal again answers `409`.

```json request
{"name":"database"}
```

For an app without a backup command the request is `{"name":"site","without_backup":true}`.

```json answer
{"id":1}
```

### `DELETE stacks/<id>`

Takes the stack off the list. Nothing of the stack is touched.

```json answer
{}
```

## Workspace

A panel opened by running `orcargo` in a repository has a workspace. The POST routes below
require an owner session and use the server configured for the requested environment.

### `GET workspace`

Returns `null` in a shared panel. In a workspace, each declared environment includes its local
stack number or `null`, its configured `server` or `null`, and the latest `deployment` if the
caller is an owner and one has been recorded. Server address and folder are sent only to an
owner session. This request makes no SSH connection. A key is refused.

A `deployment` has `id`, `title`, `running`, `finished` and `failed`, and what `workspace/job` tells about the way it
went: `origin`, `stages`, `release`, `artifact` and `waiting_in_terminal`.

```json answer
null
```

```json answer
{
  "name": "shop",
  "environments": [
    { "name": "dev", "stack": 1, "server": null, "deployment": null },
    { "name": "production", "stack": null, "deployment": null,
      "server": { "address": "shop-production", "folder": "/srv/shop", "can_install": true, "can_update": true } }
  ]
}
```

### `POST workspace/status`

Returns the remote `orcargo status --json` report, or `null` if the deployment settings file is still absent.

```json request
{ "environment": "production" }
```

### `POST workspace/check`

Returns `orcargo check --json` from the configured server, or `null` if its deployment settings file is absent.
The report may contain failed, warning, and unchecked findings. It runs no deployment.

```json request
{ "environment": "production" }
```

### `POST workspace/timeline`

Reads the history of the server over SSH and puts the deployments that were started here beside it, newest
first. It changes nothing. A server that does not answer is an answer too, not an error.

```json request
{ "environment": "production" }
```

```json answer
{
  "observed": 1800000000,
  "server": "read",
  "reason": null,
  "entries": [
    { "kind": "update", "from": "1.1.0", "to": "1.2.0", "started": 1799990000, "finished": 1799990090,
      "ending": "failed", "proven": null, "message": "the migration failed", "by": { "kind": "terminal", "user": "ann" },
      "origin": "terminal", "job": 12, "database": "may_have_changed" },
    { "kind": "drill", "from": null, "to": null, "started": 1799900000, "finished": 1799900060,
      "ending": "succeeded", "proven": null, "message": null, "by": null, "origin": "server", "job": null, "database": "unchanged" }
  ],
  "recovery": {
    "active": null,
    "settled": false,
    "database": "may_have_changed",
    "restore_point": 1799990010,
    "backup": { "configured": true, "last": 1799990005, "succeeded": true },
    "drill": { "last": 1799900060, "succeeded": true },
    "options": [
      { "kind": "retry_update", "command": "orcargo deploy 1.2.0 --env production",
        "runs_on": "laptop", "address": null, "folder": "/home/ann/shop", "loses_since": null,
        "note": "Fix the cause and update again, to this version or a newer one." },
      { "kind": "rollback_code", "command": "orcargo rollback --database keep --env production",
        "runs_on": "server", "address": "shop-production", "folder": "/srv/shop", "loses_since": null,
        "note": "Start 1.1.0 on the database as it is now; only when 1.1.0 can work with it." },
      { "kind": "rollback_restore", "command": "orcargo rollback --database restore --env production",
        "runs_on": "server", "address": "shop-production", "folder": "/srv/shop", "loses_since": 1799990010,
        "note": "Put the database back first and start 1.1.0; everything written since 2027-01-15 05:13:30+00 is lost." }
    ]
  }
}
```

- `server` is `read`; `absent` when nothing was deployed there; `unreachable` when its history could not be
  read; or `too_old` when its Orcargo cannot tell it. `reason` says why, or what is missing. In the last three
  cases `entries` holds only what was started here, and `recovery` is `null`. It is `null` too when some
  entries were written by a newer Orcargo.
- `kind` is `install`, `update`, `rollback`, `backup`, `restore`, `drill`, or `deploy`: a deployment that only this machine
  knows of. A deployment and its record on the server are one entry when both hold the same number, and the
  server says how it ended. Without that number both are listed.
- `ending` is `succeeded`, `restored` (it failed and the version before runs again), `failed`, `stopped` (nothing
  began on the server), `running`, `interrupted` or `unknown`. A record without an end is `running` only while the
  lock of the stack is held, and `unknown` when that cannot be seen: the server needs the program `flock` for it.
- `proven` belongs to a change of the version that succeeded: `true` when its health address, its health command or
  the check of a service that runs it said that it works, `false` when it only runs. `null` is not known, or another
  kind of entry.
- `let_through` is there only for a change that the rules of the environment refused and somebody let through:
  `{"reason": "the shop is down", "refusals": ["releases are held since …: stock count"]}`.
- `origin` is `panel` or `terminal` of this machine, or `server` when only the server knows of it. `job` is the
  number for `workspace/job`.
- `active` is the version that the last change left working, `null` when it does not tell. How the last attempt
  ended is a different fact. `settled` is `false` when a person must choose, and `null` while something works or may
  work there, or when there was no change.
- A `null` in `backup` and `drill` means that there is no record, **not** that none was made: one may be older than
  the records.
- `runs_on` tells where a command runs: `server`, in `folder` at `address`, or `laptop`, in `folder` of this machine.
  `loses_since` is the moment from which everything written to the database is lost, or `null`.

### `POST workspace/versions`

Returns up to 50 version strings found in the local repository's Git tags under the configured tag prefix.

```json request
{ "environment": "production" }
```

### `POST workspace/review`

Shows what a deployment would bring. It reads over SSH, starts nothing and leaves no file on the server. `409`
when there is no git tag for the version, or no steps for this kind of deployment.

What is not known is `null` or `"unknown"`, never good. A variable in `reference`, other than the version, stays a
variable, as it can hold a value of a setting. `digest` is what the registry gives now, asked by the server;
`running` is what the service runs now. `steps` and `backup` come from the settings file in the git tag.

`bound` says how the images are tied to the review: `enforced` when the Orcargo on the server compares them before
the database can change, `detected_after` when it cannot and another image is found only afterwards, `not_bound` when
a digest is not known. The `id` stands for everything here but the time and the sentences (`reason`, `detail`,
`changes_reason`, `bound_reason`): a finding that gets another outcome gives another id.

```json request
{ "environment": "production", "version": "1.2.0", "first": false }
```

```json answer
{
  "id": "0000000000000000000000000000000000000000000000000000000000000000",
  "observed": 1800000000,
  "environment": "production", "address": "shop-production", "folder": "/srv/shop",
  "version": "1.2.0", "tag": "v1.2.0", "revision": "1111111111111111111111111111111111111111", "first": false,
  "active": "1.1.0", "platform": "linux/arm64",
  "images": [
    { "service": "app", "reference": "ghcr.io/example/shop:1.2.0",
      "digest": "sha256:2222222222222222222222222222222222222222222222222222222222222222",
      "running": "sha256:3333333333333333333333333333333333333333333333333333333333333333",
      "platform_ok": true, "reason": null }
  ],
  "changes": {
    "added": ["worker"], "removed": [],
    "changed": [{ "service": "app", "fields": ["ports", "mounts", "variables"] }],
    "unresolved": [{ "service": "app", "fields": ["image"] }],
    "variables_added": ["SHOP_QUEUE"], "variables_removed": []
  },
  "changes_reason": null,
  "bound": "enforced", "bound_reason": null,
  "steps": { "before_migrate": 2, "migrate": 1, "after_migrate": 1 },
  "backup": true,
  "findings": [{ "label": "image app", "outcome": "ok", "detail": "the registry has it, for linux/arm64" }]
}
```

### `POST workspace/deploy`

Starts a job that prepares the deployment and waits for confirmation. `first` chooses the configured first
install or update. The address and folder must match the current workspace configuration. `review` is the id of the
review that the person agreed to. The job makes the review again before its question and after the yes, and stops
before a file is sent when the id differs. A review with a finding that is `fail` is refused with `409`.

It takes an owner who gave the password in the last 10 minutes; otherwise the answer is `403` with `{"needs":"confirm"}`.

When the finding `release rules` is the one that fails, the environment does not take this version now. An optional
`override` lets it through: a reason in words, on one line of at most 300 characters. It is written into the history of
the server, and gets past no other finding.

```json request
{ "environment": "production", "version": "1.0.0", "first": true, "address": "shop-production", "folder": "/srv/shop",
  "review": "0000000000000000000000000000000000000000000000000000000000000000" }
```

```json answer
{ "id": 1 }
```

### `POST workspace/job`

Reads a deployment job and its pending question, if any. Use `next` from the response as `after` in the next request.
A deployment that was started in a terminal of this machine is here too.

These fields are there only when there is something to say, and never for a deployment of an older Orcargo:

- `origin` is `panel` or `terminal`.
- `stages` lists the parts that began, each with its `stage` and `time`; `release` says exactly what was sent, and
  `artifact` what was seen of its image, once they are known.
- `waiting_in_terminal` is `true` while a question waits for its answer in the terminal that asked. Then
  `workspace/reply` is refused with 409.

Deployments are seen and answered only at `workspace/*`: every `stacks/<n>/job`, `jobs` and `reply`, and `GET activity`,
leave them out.

```json request
{ "environment": "production", "id": 1, "after": 0 }
```

### `POST workspace/reply`

Answers the job's question using its current question number.

```json request
{ "environment": "production", "reply": { "job": 1, "question": 1, "yes": true } }
```

```json answer
{}
```

## Alerts for apps made in the panel

`serve` watches every app made in the panel and tells the destinations set here: a Telegram chat, a signed webhook or
email. A stack added in the terminal uses the `watch` part of its own settings. The values are sealed in the database.
Only the request that creates a webhook returns its signing secret.

### `GET alerts`

For everybody, also a key. The top-level fields describe the chat. Each of `webhook` and `email` has a `set` flag and
a `since` time when set. When the row cannot be opened, `readable` is false and the other destinations are shown as unset.

```json answer
{ "set": false, "webhook": { "set": false }, "email": { "set": false } }
```

```json answer
{ "set": true, "kind": "telegram", "since": 1800000000, "readable": true, "webhook": { "set": false }, "email": { "set": false } }
```

```json answer
{ "set": true, "kind": "telegram", "since": 1800000000, "readable": true, "webhook": { "set": true, "since": 1800000500 }, "email": { "set": false } }
```

```json answer
{ "set": false, "webhook": { "set": true, "since": 1800000500 }, "email": { "set": false } }
```

```json answer
{ "set": true, "kind": "telegram", "since": 1800000000, "readable": false, "webhook": { "set": false }, "email": { "set": false } }
```

### `POST alerts`

For an owner who gave the password a short while ago. Sets or replaces the chat. Give the bot token and the chat number
as text, with its minus sign for a group, or a public channel name beginning with `@`. A `400` names the invalid field.
When a stored row cannot be opened, setting the chat replaces it.

```json request
{ "token": "123456:invented-token", "chat": "-1001234567890" }
```

```json answer
{}
```

### `POST alerts/test`

For an owner. It sends one message to the chat. Tests share a 30-second wait.
A request during the wait gives `429` with `Retry-After`. A test that could not send answers `200` with a reason and advice.
The reasons are `not_set`, `unreadable`, `wrong_token`, `wrong_chat`, `not_started`, `blocked`, `not_a_member`,
`moved`, `too_many`, `no_network`, `no_curl` and `other`. The log holds the chat failure with its secrets removed.

```json answer
{ "sent": true }
```

```json answer
{ "sent": false, "reason": "wrong_chat", "advice": "Check the chat number." }
```

### `DELETE alerts`

For an owner who gave the password a short while ago. Removes the chat. If the row cannot be opened, removes the row.

```json answer
{}
```

### `POST alerts/webhook`

For an owner who gave the password a short while ago. Sets or replaces the HTTPS receiver and creates a new signing
secret. Keep the secret from this answer for the receiver. An address that cannot be used gives `400`. An unreadable
stored row gives `409` and asks the owner to set or remove the chat first.

```json request
{ "url": "https://hooks.example.com/alerts" }
```

```json answer
{ "secret": "whsec_ZXhhbXBsZS1zaWduaW5nLWtleQ==" }
```

### `DELETE alerts/webhook`

For an owner who gave the password a short while ago. Removes the webhook. An unreadable stored row gives `409`.

```json answer
{}
```

### `POST alerts/webhook/test`

For an owner. Sends a signed test, with the same wait and answer shape as `POST alerts/test`. The reasons are
`not_set`, `unreadable`, `refused`, `redirected`, `no_network`, `no_curl` and `other`.

```json answer
{ "sent": true }
```

```json answer
{ "sent": false, "reason": "redirected", "advice": "Set the address that accepts the webhook directly." }
```

### `POST alerts/email`

For an owner who gave the password a short while ago. Sets or replaces the mail server and addresses. Give both
`user` and `password`, or leave both empty. Give one to five recipients. A `400` names the invalid field.
An unreadable stored row gives `409`, as it does for webhook edits:

> The stored destinations cannot be opened with the key of this panel. Set the chat again, or remove it, first.

```json request
{ "server": "smtps://mail.example.com", "user": "", "password": "", "from": "alerts@example.com", "to": ["ann@example.com"] }
```

```json answer
{}
```

### `DELETE alerts/email`

For an owner who gave the password a short while ago. Removes the email destination. An unreadable stored row gives `409`.

```json answer
{}
```

### `POST alerts/email/test`

For an owner. Sends a test email, with the same wait and answer shape as `POST alerts/test`. The reasons are
`not_set`, `unreadable`, `wrong_login`, `no_tls`, `refused`, `no_network`, `no_curl`, `no_smtp` and `other`.

```json answer
{ "sent": true }
```

```json answer
{ "sent": false, "reason": "wrong_login", "advice": "Check the mail server user and password." }
```

## Copies in S3 storage

One storage for the panel: `serve` sends it a sealed backup of the panel every day, and the good backups of the catalogue apps.
[copies.md](guide/copies.md#one-storage-for-the-whole-panel) says what goes there. The storage, its keys and the passphrase are in a file
of the data folder that only its owner reads. No address gives them back, and the activity names none of them.

### `GET copies`

For everybody, also a key. `sent` is when the last good backup of the panel arrived in the storage that is set now, or `null`.
`problem` says what is wrong, or is `null`. The storage is not asked: this is what the history of the panel holds.

```json answer
{ "set": false }
```

```json answer
{ "set": true, "sent": 1800000000, "sending": false, "problem": null }
```

### `POST copies`

For an owner who gave the password a short while ago. The storage is tried first, which can take a few minutes when it does not
answer. Only one that opens is kept, and it takes the place of the one before. `new` tells whether a new repository was made; `false`
means that there was one, which this passphrase opens. `region` may be empty or left out. `400` says which field cannot be right, without
repeating it, or what the storage said. `409` means that a copy is being sent now.

```json request
{
  "address": "https://s3.example.com",
  "bucket": "copies",
  "folder": "my-server",
  "region": "eu-central-1",
  "key": "server",
  "secret": "invented",
  "passphrase": "invented words to seal"
}
```

```json answer
{ "new": true }
```

### `POST copies/send`

For an owner. Makes a backup of the panel, sends it, and answers when it arrived, with its size. `409` means that no storage is
set, or that a copy is being sent already. `400` holds what the storage said.

```json answer
{ "bytes": 3000 }
```

### `DELETE copies`

For an owner who gave the password a short while ago. Nothing is sent any more. The copies in the storage stay.

```json answer
{}
```

## Addresses

The names under which visitors reach the stacks of the list; [addresses.md](addresses.md) has the rules. A change is only kept
by the panel; `serve` applies it within seconds. `orcargo web` answers the two that look, and only when it shows the list.
An address of a settings file has no `id` to look at again: `GET addresses` looks at all of them.

### `GET addresses`

What `orcargo gateway status --json` prints, with `seen_seconds_ago`, the age of the list, and `before_a_change: true` when
something was added, removed or given after it was looked at. While a look runs, which can take long when names do not answer,
this answers at once with the last list; before the first one it waits, and may answer `429`.

`gateway.state` is `not_installed`, `running`, `stopped`, `missing`, `foreign` or
`unknown`. `gateway.public` says whether it is open to everybody; a public one serves public names with certificates, and no
`.localhost` name, and then has `https_port`. `gateway` may also have `current` (whether it runs the Caddy of this program),
`refused` and `detail`.

The `state` of an address is `works`, `not_answering`, `stopped`, `name_taken`, `name_free`, `too_many`, `no_service`,
`not_reachable`, `waiting`, `refused`, `not_served`, `waits_for_dns`, `dns_unknown`, `waits_for_certificate`,
`certificate_failed`, `gateway_down` or `unknown`; more may come, and one that is not known is never good. `not_answering` is
also an app that only sends visitors on to the https address they asked for; `detail` then says so. `from` is `added`
or `settings_file`; only an added one has an `id`. An address may also have `decoded` (the name with its `xn--` parts read),
`taken_by` (a stack, as in `stack`), `detail`, `record` (the DNS records to make, such as
`[{"type": "A", "name": "shop.example.com", "value": "203.0.113.7"}]`; `value` is left out when the machine does not know its
public address) and `certificate` (how long it still holds). A viewer reads "The details are for
operators." for `refused` and `detail`, so also for why a certificate was refused.

```json answer
{
  "format": 1,
  "seen_seconds_ago": 0,
  "gateway": { "state": "not_installed", "port": 0, "public": false },
  "addresses": [
    { "id": 1, "name": "shop.localhost", "url": "http://shop.localhost",
      "stack": { "number": 1, "name": "shop", "environment": "dev" },
      "service": "web", "port": 8080, "from": "added", "state": "gateway_down" }
  ],
  "notes": []
}
```

### `POST addresses`

`stack` is the number of a stack of the list; `port` is the one inside the container. An important act. `409` says why a name
cannot be had: taken, added already, no such service. A name that the gateway of this kind does not serve is kept, and its
state says `not_served`. That a public name leads here can be told in the terminal only, with `--leads-here`.

```json request
{ "stack": 1, "name": "shop.localhost", "service": "web", "port": 8080 }
```

```json answer
{ "id": 1, "next": "a sentence about what happens now" }
```

### `POST addresses/<id>/look`

Looks again now, for an added address; the answer is that of `GET addresses`. DNS is asked about a public name once a minute
at most, however often somebody looks: when it was asked too lately, the answer also has `dns_again_in_seconds`.

```json answer
{
  "format": 1,
  "seen_seconds_ago": 0,
  "gateway": { "state": "not_installed", "port": 0, "public": false },
  "addresses": [
    { "id": 1, "name": "shop.localhost", "url": "http://shop.localhost",
      "stack": { "number": 1, "name": "shop", "environment": "dev" },
      "service": "web", "port": 8080, "from": "added", "state": "gateway_down" }
  ],
  "notes": []
}
```

### `POST addresses/give`

Gives a name that became free to a stack that asks for it. An important act.

```json request
{ "stack": 1, "name": "shop.localhost" }
```

```json answer
{ "next": "a sentence about what happens now" }
```

### `DELETE addresses/<id>`

An important act. Nothing of the stack is touched; an address of a settings file is removed there.

```json answer
{ "next": "a sentence about what happens now" }
```

## What uses the disk

Docker's own totals, and the images that no container uses. Nothing here removes anything, and volumes are never listed as
something to remove.

Asking Docker makes it measure every image and every volume, which takes seconds on a small machine and minutes on a full
one. So `GET disk` asks Docker nothing: it gives the last look, and how old it is. Only `POST disk/look` takes a look. A page
reads `GET disk` as often as it likes, and posts only when a person asks for it.

### `GET disk`

Before the first look since the panel started there is no answer:

```json answer
{ "looking": null, "rest": 0, "age": null, "answer": null }
```

After a look:

```json answer
{
  "looking": null,
  "rest": 18,
  "age": 42,
  "answer": {
    "format": 1,
    "looked": 1800000000,
    "took": 17,
    "disk": { "folder": "/var/lib/docker", "total": 250000000000, "free": 35000000000, "used_percent": 86 },
    "disk_problem": null,
    "docker": {
      "images": { "count": 55, "active": 40, "size": 16790000000, "reclaimable": 2194000000 },
      "containers": { "count": 105, "active": 23, "size": 1759000000, "reclaimable": 659000000 },
      "volumes": { "count": 177, "active": 62, "size": 90320000000, "reclaimable": 15980000000 },
      "build_cache": { "count": 363, "active": 0, "size": 0, "reclaimable": 0 }
    },
    "docker_problem": null,
    "unused_images": [
      { "id": "sha256:0f5c…", "names": ["shop:1.3.0"], "size": 726000000, "unique": 12290000,
        "stacks": [{ "number": 1, "name": "shop", "environment": "production", "need": "previous" }] },
      { "id": "sha256:77aa…", "names": [], "size": 505000000, "unique": null, "stacks": [] }
    ],
    "images_problem": null,
    "stacks_not_read": [{ "number": 2, "name": "blog", "environment": "production" }]
  }
}
```

- `looking` is the time since when a look runs, or `null`. While it is set, read `GET disk` again every few seconds.
- `age` is how many seconds ago the look in `answer` began. `rest` is how many seconds a new look still has to wait: a
  look that began less than 60 seconds ago is given again.
- Sizes are bytes, as Docker rounds them to four digits. **`null` means not known, never zero.** `disk`, `docker` and
  `unused_images` are `null` as a whole when that part could not be read, and `disk_problem`, `docker_problem` or
  `images_problem` then says why. `disk` is not known when Docker runs in a virtual machine, as Docker Desktop does:
  its disk is not visible from the panel.
- `reclaimable` is what Docker calls reclaimable. It is Docker's estimate, and nothing that Orcargo promises.
- **The sizes of images must not be added up.** Images share layers, which `docker.images.size` counts once and every
  `size` in `unused_images` counts again. `unique` is what only that image holds: what removing it alone would free.
  Layers that two unused images share are in neither `unique`, so those do not add up either. Show each image by
  itself, and Docker's totals as the only totals.
- `unused_images` has the largest first. `stacks` names every stack of the list whose Compose file names the image's
  repository, with `need`: `"current"` when the files of the stack name this image now, so its next start uses it;
  `"previous"` when its tag names a version of the stack's last change (`1.3.0`, `v1.3.0`, `1.3.0-alpine`), so `orcargo rollback` may start it; `null` for
  another version. **An image with no `stacks` is not Orcargo's to judge:** it may belong to another stack or program
  on the machine. No value here means "safe to remove".
- `stacks_not_read` names the stacks whose Compose file or history could not be read. While there is one, an image
  without `stacks` may still be needed by it.
- A viewer reads "The details are for operators." in `id`, in every name of `names` and in the three `..._problem` fields:
  names of images tell what runs on the machine. The numbers, and which of the listed stacks needs an image, stay.

### `POST disk/look`

Takes a look now and answers as `GET disk`, when the look is over. It takes no body. While a look of somebody else runs,
or when the last one began less than 60 seconds ago, it starts nothing and answers at once with what is known; `looking`
then says that one runs. The look goes on when the connection is closed, and waits at most two minutes for Docker.

A look in which Docker did not answer is still an answer. Each part is known or not by itself; here the totals and
the disk are not known, and Docker listed no image:

```json answer
{
  "looking": null,
  "rest": 60,
  "age": 0,
  "answer": {
    "format": 1,
    "looked": 1800000000,
    "took": 0,
    "disk": null,
    "disk_problem": "Docker does not answer",
    "docker": null,
    "docker_problem": "cannot read the answer of docker system df",
    "unused_images": [],
    "images_problem": null,
    "stacks_not_read": []
  }
}
```

When no stack of the page can be used, Docker cannot be asked from the panel, and both addresses answer `503`.

## The stacks

`stacks`, `stacks/<id>/...` and `problems` answer as for `orcargo web`; their shapes are typed in
`webapp/src/orcargo/api.ts`. A stack created by Orcargo includes `"managed": true` in the list, and
`"removed": true` once its containers were removed in the panel; then `problems` leaves it out.

Each entry of `problems` that is watched has `told`: whether somebody is told when it has a problem. An app made in the
panel is watched without a `watch` part, and has `"told": false` until an owner sets an alert destination. A stack that is not to be
watched has `"watch": "unset"` and no `told`.

`GET stacks/<id>/services`, for an admin, lists the services of the Compose file with the ports it names, to choose from:
`[{"name": "web", "ports": [8080], "on_host": false}]`.
