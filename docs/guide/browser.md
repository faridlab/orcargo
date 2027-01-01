# In a browser

![The page of a stack: its services, the machine, and the buttons to update, stop and restart](../images/page.png)


```sh
orcargo web --open                                     # the stack in this folder
orcargo web shop blog --env dev --open                 # several stacks on one page
orcargo web shop:production blog:dev --open            # each with its own environment
```

Without folders, in a place with no `orcargo.yaml`, the page shows [the list of stacks](stacks.md).

One page for daily work with your stacks, on phone and desktop. [`orcargo serve`](serve.md) shows the same for a stack, to
people who sign in, and only what their role may do; the key below is for `web`.

| On the page | What it does |
|---|---|
| Start, Stop, Restart | Start or stop one service or the whole stack, or restart one service. Start and Restart wait for the services they start |
| Log | The last 500 lines of a service, followed while the window is open; show only the lines with some words |
| `:8080` | Opens the port a service has on this machine |
| Check | The same as `orcargo check` |
| Update, Go back | The same as `orcargo update` and `rollback`: every line they print, and their questions, in the page. Above the lines the page shows the stages of the change (check, steps, wait until healthy, the version that runs) and where it is or where it stopped. Of a very long output it shows the newest part and says where all of it is |
| Back up now | The same as `orcargo backup`, when the stack has a `backup.command`. The page says first whether the app stops meanwhile, when it knows. The card shows the last backup that is written down in the history; none there does not mean that there is no backup |
| Put data back | The same as `orcargo backups` and `orcargo restore`: choose a backup of the version in use and type the name of the stack. It is there when Orcargo knows the backups of the stack. In `serve` only an owner can order it, with the password given again |
| Activity | Which version ran when and how each update ended, also from a terminal, and what was ordered from the page: who did it, how it ended and what it showed. The newest 50 changes of version, and older ones when asked |

Start and Restart give the selected services up to [`health.wait`](settings.md#every-setting) to pass their Docker health checks.
A service without a check must run for ten seconds without restarting. If a service fails, the job says why and shows
its last failed check and recent logs when available. Stop returns when Docker finishes the stop command.

Why a service is not well, on the page of its stack:

![Two services that need fixing: one whose health check fails, and one that ran out of memory, each with the last lines it wrote](../images/why.png)

The log of a service:

![The log of a service, showing only the lines with the word payment](../images/logs.png)

It asks before it stops, updates or goes back. While an update is unfinished it starts nothing by hand: the database may be
halfway. One change at a time runs on a stack, whether it comes from the page or a terminal.

**The key.** The page wants a key, because a change here is a change on the machine. Orcargo makes a new one at every start and
keeps it in `~/.config/orcargo/web.key`, readable by you only. `--open` opens the browser with it; without `--open` the terminal
shows a link that holds it. The browser remembers it until Orcargo stops; after a new start, open the new link. Everyone who has
the key can do everything in the table and read the logs. To end a key, stop `orcargo web`.

It answers on `127.0.0.1` only. To use it on a server from your computer, open an SSH tunnel, and then the link that
Orcargo shows on the server:

```sh
ssh -L 127.0.0.1:7410:127.0.0.1:7410 shop-production
```

- **A change does not need the page.** It goes on when you close the browser, stop `orcargo web` or lose the SSH connection. Open the
  page again and it shows the change, its questions too. A restart of the machine does stop it; the page then says "interrupted".
- **A question without an answer for ten minutes counts as no.**
- **Do not put it behind your reverse proxy.** It answers to no other name than `127.0.0.1`, not even `localhost`, so that
  another website or program cannot get between you and the page.
- **Logs can hold data of your customers.** Only the values of the env file are hidden in them.
- **On a machine that others use too,** someone else could answer on that port while Orcargo does not run, and the browser would
  show them its key. That key opens nothing after the next start.
- **When Orcargo stops, the page says so,** marks what it still shows as old, and offers no buttons on it.
- `--port` takes another port. A change in `orcargo.yaml` or in the list needs a restart.
