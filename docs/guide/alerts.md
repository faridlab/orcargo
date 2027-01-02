# Alerts

For several stacks of one machine, [`orcargo serve`](serve.md) runs the alerts of all of them in one program, and
[`orcargo service install`](serve.md#start-it-with-the-machine) starts it with the machine.

`orcargo watch` tells you when a service stops, is unhealthy or keeps restarting; when the application, the disk, the
backup or the last update is not good; and when a certificate ends within two weeks. One message when a problem starts,
one when it is over. It also tells when an update, rollback, first start or restore ends, when a backup fails, and
when a build fails before an attempt to start that version. An interrupted change still appears as a problem.
A change message stands in for the problem message about the same event. Set `watch.changes: false` to keep the
problem alerts and skip change messages.

1. In Telegram, ask [@BotFather](https://t.me/BotFather) for a new bot. Write to that bot once, or add it to a group.
2. Open `https://api.telegram.org/bot<token>/getUpdates`; the number after `"chat":{"id":` is the chat.
3. Put both in the env file, and their names in `orcargo.yaml`:

```yaml
    watch:
      every: 1m                      # this is the default; at least 10s
      telegram:
        token_setting: ALERT_BOT_TOKEN
        chat_setting: ALERT_CHAT_ID
    health:
      url: https://shop.example.com/up
      certificate:                   # only when `url` is not the public address
        address_setting: APP_URL     # a name in the env file
```

4. `orcargo watch --env production --test` sends a test to each configured destination.
5. Let the server keep it running, for example with `/etc/systemd/system/orcargo.service`:

```ini
[Unit]
Description=Orcargo watches the shop
Wants=network-online.target
After=network-online.target docker.service

[Service]
WorkingDirectory=/srv/shop
ExecStart=/usr/local/bin/orcargo watch --env production
Restart=always
RestartSec=10
KillMode=process                     # a backup that runs goes on when this stops

[Install]
WantedBy=multi-user.target
```

`systemctl enable --now orcargo` starts it, `journalctl -u orcargo` shows what it sent. A change in `orcargo.yaml`, or
of the destination settings, needs `systemctl restart orcargo`. With another scheduler, start `orcargo watch --once` every minute.

- **A problem counts when two looks in a row see it,** so an alert takes one to two minutes, and a bad moment is no alert.
- **It is silent during `orcargo update` and `rollback`.** The next look tells how the change ended.
- **What cannot be checked is no news:** a problem stays open until it is seen to be over, or its setting is taken away.
- **A destination that cannot be reached keeps its own waiting messages.** The others can still receive them.
- **A good backup or certificate is looked at again after 15 minutes,** not every minute.
- **A server cannot report its own death.** Let something on another machine look at your address too.
- Telegram receives the names of your stack and services, and the short messages `orcargo status` shows.

## Signed webhook and email

Each destination can be used on its own or alongside the chat. Put the values in the env file and their setting names
in `orcargo.yaml`.

```yaml
    watch:
      webhook:
        url_setting: ALERT_WEBHOOK_URL
        secret_setting: ALERT_WEBHOOK_SECRET
      email:
        server_setting: ALERT_MAIL_SERVER
        from_setting: ALERT_MAIL_FROM
        to_setting: ALERT_MAIL_TO
        user_setting: ALERT_MAIL_USER
        password_setting: ALERT_MAIL_PASSWORD
```

Use an HTTPS receiver such as `https://hooks.example.com/alerts`. A stack's env file can also use
`http://127.0.0.1:8088/alerts` for a listener on this machine. Give the receiver its signing secret separately.
For mail, use `smtps://mail.example.com` or `smtp://mail.example.com:587` with STARTTLS. Give one to five
comma-separated recipients. Leave both login settings out if the server needs no login. A stack can also use
unencrypted SMTP without credentials on `127.0.0.1`. If the mail server refuses one recipient, it refuses the mail
for all recipients. Send a test after setting them.

Email and signed webhooks carry the stack, environment and alert words. They omit program output, setting values,
names of people and problem details. The chat still gets the short reason for a problem. Messages about a change
that ended leave out program output on every destination.

### Webhook requests

The receiver gets a POST with `Content-Type: application/json`. A 2xx response accepts it. Redirects are refused.
Each body has `format: 1`, `kind`, `id`, `time`, `stack`, `environment` and `text`. The kinds are:

- `problem_started`, with `label` and `since`.
- `problem_ended`, with `label`, `since` and `lasted` in seconds.
- `change_ended`, with `change`, `ending`, `started`, `finished` and any applicable `from`, `to`, `proven`,
  `asked` and `by_itself`.
- `test`, with the common fields only.

Each queued alert gets a random 128-bit ID, written as 32 hexadecimal characters. A retry keeps the saved ID.
An email groups alert lines and derives its Message-ID from their IDs. A test message gets a fresh ID.
If the system cannot supply random bytes, Orcargo uses a hash of the alert fields. The headers are
`webhook-id`, `webhook-timestamp` in Unix seconds and `webhook-signature` as `v1,<base64>`. Verify the header values and the exact request body before parsing the JSON.
For a signing secret that begins with `whsec_`, decode the part after that prefix as the key. An env-file secret
without the prefix uses its own bytes as the key.

```python
import base64, hashlib, hmac, time

def accepted(headers, body, secret):
    try:
        event = headers["webhook-id"]
        stamp = headers["webhook-timestamp"]
        if abs(int(time.time()) - int(stamp)) > 300:
            return False
        key = base64.b64decode(secret[6:], validate=True) if secret.startswith("whsec_") else secret.encode()
        message = f"{event}.{stamp}.".encode() + body
        mac = hmac.new(key, message, hashlib.sha256).digest()
        expected = "v1," + base64.b64encode(mac).decode("ascii")
        return hmac.compare_digest(expected, headers["webhook-signature"])
    except (KeyError, TypeError, ValueError):
        return False
```

Deduplicate accepted requests by `webhook-id`. Log error alerts still go only to the chat and
`watch.logs.webhook`.

Before returning to 0.21.0, take `watch.webhook`, `watch.email` and `watch.changes` out of your settings file.
An older panel can still use the chat in the sealed row. Saving the chat with that version replaces the row,
so set the webhook and email again after upgrading.

## Backups on a schedule

What watches a stack also makes its backups, at times of the day that you set:

```yaml
    backup:
      max_age: 26h
      command: ./scripts/backup.sh
      last_backup_command: ./scripts/last-backup.sh
      schedule: ["02:30", "14:00"]   # in UTC, up to 24 a day
    watch:
      telegram:
        token_setting: ALERT_BOT_TOKEN
        chat_setting: ALERT_CHAT_ID
```

It runs the same as [`orcargo backup`](settings.md): under the lock of a change, checked, and written into the history, with
"the schedule" as the one who asked.

- **The times are in UTC,** so they do not move with summer time. `orcargo status` says when the next one is.
- **It needs `orcargo serve` or `orcargo watch` to run all the time.** When neither does, `orcargo status` fails and says that nothing
  makes the backups. `orcargo watch --once` from another scheduler works too, when it comes every minute.
- **A backup begins up to an hour late,** when the machine was off or a change was running. Later than that it is missed and not made up
  for: your backup command may stop the application, and that belongs in the night.
- **One that failed or was missed is a problem** until a backup is made, by the schedule or by `orcargo backup`. It is not tried again
  before its next time.
- **While the last change of the version, or the last restore, did not end well, none begins.** Your backup command could write over the only good backup. The alert
  says that it waits for you.
- **A backup on the same disk is lost with that disk.** Let your command copy it to another machine.
- The unit above needs `KillMode=process`; the one of `orcargo service install` has it.
- Orcargo older than 0.12.0 refuses a settings file with `schedule`. For a server, bring the new one along with `deploy --program`.

For a catalogue app made in the panel, an owner sets the times on its page: see [apps](../apps.md#backups-at-fixed-times).

## Log error alerts

Opt in per environment. List the Compose services whose Docker logs Orcargo
may read. Use Telegram, a JSON webhook, or both. A webhook-only configuration
sends log events and keeps health observations in the panel.

```yaml
    watch:
      every: 10s
      telegram:
        token_setting: ALERT_BOT_TOKEN
        chat_setting: ALERT_CHAT_ID
      logs:
        services: [app, jobs]
        webhook:
          url_setting: INCIDENT_WEBHOOK_URL
          token_setting: INCIDENT_WEBHOOK_TOKEN
```

Put the webhook URL and bearer token in the stack's private env file. Use
HTTPS for another machine. For a receiver on the same host, a URL such as
`http://127.0.0.1:8088/incidents` also works. The receiver gets a POST with
`Content-Type: application/json` and `Authorization: Bearer …`. Respond
with a 2xx status once the event has been durably accepted.

The watcher recognizes explicit error and critical-family levels in JSON
and text prefixes, including `ERROR:` and timestamped `production.ERROR:`.
It reads stdout and stderr from the configured services, so point the
application logger there. Each look groups matching records by container
and severity. It starts with new logs when first enabled, resumes saved
positions after restart, and caps each scan at 501 lines per container.
When a scan reaches that limit, earlier records in the window may be missing.
Shorter intervals or an external log collector suit very busy services.

Events carry a schema version, kind, stable ID, stack, environment, service,
severity, timestamp in UTC, and occurrence count. A webhook retry can deliver
the same ID again. Deduplicate by ID. Pending deliveries are kept in
`.orcargo/<env>/log-watch.json`. A failing destination retries separately.
Up to 100 events can wait before scanning pauses.

```json
{
  "format": 1,
  "kind": "log_error",
  "id": "a stable event ID",
  "stack": "shop",
  "environment": "production",
  "service": "app",
  "level": "error",
  "first_seen": "2026-01-01T12:00:00.000000000Z",
  "count": 3
}
```

The default sends metadata only. A workspace owner can opt into one short
sample per event with `watch.logs.include_excerpt: true`. Orcargo redacts
known settings and cleans the text. Send excerpts only to a trusted receiver
because application output can contain customer data and unknown secrets.

`orcargo watch --once` performs one look. `orcargo watch --test` sends a
Telegram test message when configured and a webhook event of kind `test`.
Consumers that create incidents should accept only `log_error` events.
See [From alerts to hotfixes](incident-response.md) for CI and AI consumers.

## Apps made in the panel

An [app made in the panel](../apps.md) is watched by `orcargo serve` once a minute. An owner can set the chat, webhook
and email in **Settings → Alerts**. Orcargo checks the webhook address as written, without checking where its
name leads. Save the new webhook secret in the receiver when the panel shows it. Use
**Send a test message** to check each destination. The panel seals the settings in its database.

For the chat, make a bot and find the chat as in steps 1 and 2 above. When a test does not arrive, the answer says
what to do next. A program can use [the API](../api.md#alerts-for-apps-made-in-the-panel).

- **Without a destination the apps are watched all the same.** Problems shows what is wrong and says that nobody is
  told. What happened before a destination was set is not sent to it later.
- **A change of a destination counts at the next look,** without a restart.
- **The same destinations are told when a copy of the panel's own backup fails.**
- **A stack you added in the terminal keeps its own `watch` part** and never uses the destinations of the panel.
  Without a `watch` part it is not watched.
- **An app that is stopped, or was never started, is a problem** like a stopped service of any stack. An app whose
  containers were removed in the panel is no longer watched.
- The [workspace panel](workspace.md) starts no alerts, so it watches no apps either.
