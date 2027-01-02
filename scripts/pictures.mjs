// Makes the pictures of the documentation, in docs/images/: the built page of webapp/page/ in a Chrome without a
// window, with invented answers of the API. Nothing of this machine can get into a picture, and no Docker is needed.
//
//   node scripts/pictures.mjs            all of them
//   node scripts/pictures.mjs disk logs  only these
//
// CHROME  the browser, when it is not at its usual place on a Mac
// OUT     another folder for the pictures

import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const out = process.env.OUT ?? join(root, "docs/images");
const chromePath = process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

// The invented machine. Its clock stands still, so the pictures change only when the page does.
const now = Date.UTC(2026, 11, 30, 14, 40) / 1000;
const [MINUTE, HOUR, DAY] = [60, 3600, 86400];
const GB = 1e9;
const ann = { kind: "person", id: 1, name: "ann" };
const ben = { kind: "person", id: 2, name: "ben" };
const schedule = { kind: "schedule" };
const tonight = Date.UTC(2026, 11, 31, 2, 30) / 1000;
/** The scheduled backups that were made last: of shop at 02:30, of notes at 14:00. */
const [ofShop, ofNotes] = [12 * HOUR + 10 * MINUTE, 40 * MINUTE];
/** Something that looks like a digest or a commit. */
const hex = (seed, length) => createHash("sha256").update(seed).digest("hex").slice(0, length);
const digest = (seed) => `sha256:${hex(seed, 64)}`;

const service = (stack, name, version, more = {}) => ({
  service: name, container: `${stack}-${name}-1`, version, state: "running", health: "healthy",
  since: "Up 3 days (healthy)", outcome: "ok", ...more,
});
const finding = (label, detail, outcome = "ok", more = {}) => ({ label, detail, outcome, ...more });
const disk = finding("disk", "41% used, 147.5 GB free", "ok", { disk: { used_percent: 41, free: 147.5 * GB } });

const stacks = [
  { number: 1, name: "shop", environment: "production", version: "2.4.1", can_update: true, can_backup: true, can_restore: true },
  { number: 2, name: "billing", environment: "production", version: "1.9.0", can_update: true, can_backup: true, can_restore: true },
  { number: 3, name: "blog", environment: "staging", version: "0.18.2", can_update: true, can_restore: false },
  { number: 4, name: "notes", environment: "default", version: "17.2", managed: true, can_update: true, can_backup: true, backup_stops_app: true, can_restore: false },
  { number: 5, name: "metrics", environment: "production", version: "3.1.0", can_update: true, can_restore: false },
];
const reports = {
  1: {
    outcome: "ok",
    services: [
      service("shop", "web", "2.4.1", { ports: [8080] }),
      service("shop", "worker", "2.4.1"),
      service("shop", "db", "16.4", { since: "Up 12 days (healthy)" }),
    ],
    findings: [
      disk,
      finding("application", "https://shop.example.com/up answers 200"),
      finding("backup", "12 hours ago", "ok", { time: now - ofShop }),
      finding("backup schedule", "made 2026-12-30 02:30:00+00; the next one is at 2026-12-31 02:30:00+00"),
      finding("certificate", "valid for 61 days more"),
      finding("last update", "to 2.4.1, 3 days ago"),
    ],
  },
  2: {
    outcome: "fail",
    services: [
      service("billing", "api", "1.9.0", { health: "unhealthy", since: "Up 2 hours (unhealthy)", outcome: "fail",
        why: { reason: "It runs, but its health check fails.", check: "connection refused", lines: "listening on port 8080\nthe queue does not answer" } }),
      service("billing", "worker", "1.9.0", { state: "exited", health: "", since: "Exited (137) 2 hours ago", outcome: "fail",
        why: { reason: "It ran out of memory and was ended. Docker started it again 4 times.", exit_code: 137, out_of_memory: true, restarts: 4, lines: "reading the invoices of November\nreading the invoices of December" } }),
      service("billing", "db", "16.4"),
    ],
    findings: [disk, finding("backup", "30 hours ago; it may be at most 26 hours old", "fail", { time: now - 30 * HOUR })],
  },
  3: {
    outcome: "warn",
    services: [service("blog", "web", "0.18.2"), service("blog", "db", "16.4")],
    findings: [disk, finding("certificate", "valid for 9 days more", "warn")],
  },
  4: {
    outcome: "ok",
    services: [service("notes", "app", "17.2")],
    findings: [disk, finding("backup", "40 minutes ago", "ok", { time: now - ofNotes })],
  },
  5: { outcome: "ok", services: [service("metrics", "app", "3.1.0")], findings: [disk] },
};
const usage = [
  { name: "shop-web-1", cpu: "3.10%", memory: "212MiB / 15.6GiB" },
  { name: "shop-worker-1", cpu: "11.80%", memory: "480MiB / 15.6GiB" },
  { name: "shop-db-1", cpu: "1.20%", memory: "96MiB / 15.6GiB" },
  { name: "notes-app-1", cpu: "0.40%", memory: "58MiB / 15.6GiB" },
];
const change = (kind, from, to, ago, more = {}) => ({
  kind, from, to, started: now - ago, before: now - ago + 20, finished: now - ago + 70, ending: "succeeded", proven: true, message: "", by: ann, ...more,
});
const history = {
  attempts: [
    change("install", "", "2.3.0", 30 * DAY),
    change("update", "2.3.0", "2.4.0", 6 * DAY, { ending: "restored", proven: null, message: "web did not become healthy within 60 seconds", by: ben }),
    change("update", "2.3.0", "2.4.1", 3 * DAY),
  ],
  next: null,
  last_backup: { started: now - ofShop, finished: now - ofShop + 40, succeeded: true, by: schedule },
};
const shopJobs = [
  { id: 7, title: "Scheduled backup", started: now - ofShop, finished: now - ofShop + 40, running: false, problem: null, by: schedule },
  { id: 6, title: "Restart shop-worker-1", started: now - 27 * HOUR, finished: now - 27 * HOUR + 4, running: false, problem: null, by: ben },
];

const on = (stack) => {
  const { number, name, environment } = stacks[stack - 1];
  return { stack: number, name, environment };
};
const job = (stack, title, ago, by, more = {}) => ({
  source: "job", at: now - ago, by, ...on(stack), job: 1, title, finished: now - ago + 30, running: false, problem: null, ...more,
});
const version = (stack, kind, from, to, ago, by, more = {}) => ({
  source: "version", at: now - ago, by, ...on(stack), change: kind, from, to, finished: now - ago + 70, ending: "succeeded", proven: true, message: "", job: 2, ...more,
});
const told = (what, about, ago, by = ann) => ({ source: "panel", at: now - ago, by, what, about, person: "" });
const activity = {
  entries: [
    job(4, "Scheduled backup", ofNotes, schedule),
    version(5, "update", "3.0.2", "3.1.0", 2 * HOUR, { kind: "terminal", user: "deploy", key: "ci" }, { job: null }),
    told("backup_times", "4: notes default, 02:30 14:00", 5 * HOUR),
    job(1, "Scheduled backup", ofShop, schedule),
    version(2, "update", "1.9.0", "1.10.0", 26 * HOUR, ben, { ending: "restored", proven: null, message: "api did not become healthy within 60 seconds" }),
    job(1, "Restart shop-worker-1", 27 * HOUR, ben),
    version(1, "update", "2.3.0", "2.4.1", 3 * DAY, ann),
  ],
  next: null,
  unread: [],
};

const texts = [
  "GET /products 200 in 14 ms", "GET /cart 200 in 9 ms", "POST /orders 201 in 48 ms", "order 1042 confirmed",
  "GET /up 200 in 1 ms", "payment provider answered slowly: 2100 ms", "GET /products/17 200 in 11 ms",
  "error: payment provider gave no answer in 5000 ms, trying again", "payment of order 1043 succeeded at the second try",
  "GET /orders/1043 200 in 12 ms", "GET /up 200 in 1 ms", "stock of product 17 is 4",
];
const logs = Array.from({ length: 36 }, (_, line) => ({
  time: new Date((now - (36 - line) * 7) * 1000).toISOString(), text: texts[line % texts.length],
}));

const kind = (count, active, size, reclaimable) => ({ count, active, size, reclaimable });
const image = (name, size, needs) => ({ id: digest(name), names: [name], size, unique: size * 0.6, stacks: needs });
const need = (stack, what) => {
  const { stack: number, name, environment } = on(stack);
  return [{ number, name, environment, need: what }];
};
const diskLook = {
  looking: null, rest: 0, age: 240,
  answer: {
    format: 1, looked: now - 240, took: 6,
    disk: { folder: "/var/lib/docker", total: 250 * GB, free: 147.5 * GB, used_percent: 41 }, disk_problem: null,
    docker: { images: kind(19, 11, 14.8 * GB, 3.9 * GB), containers: kind(12, 11, 0.2 * GB, 0), volumes: kind(9, 8, 22.4 * GB, 0.6 * GB), build_cache: kind(0, 0, 0, 0) },
    docker_problem: null,
    unused_images: [
      image("ghcr.io/example/shop:2.3.0", 0.62 * GB, need(1, "previous")),
      image("ghcr.io/example/shop:2.2.0", 0.61 * GB, need(1, null)),
      image("ghcr.io/example/billing:1.8.0", 0.48 * GB, need(2, null)),
      image("node:24-alpine", 0.16 * GB, []),
    ],
    images_problem: null, stacks_not_read: [],
  },
};

const reviewed = (name, repository, before, after) => ({
  service: name, reference: repository, digest: digest(after), running: digest(before), platform_ok: true, reason: null,
});
const review = {
  id: hex("review", 64), observed: now, environment: "production", address: "shop-production", folder: "/srv/shop",
  version: "2.5.0", tag: "v2.5.0", revision: hex("v2.5.0", 40), first: false, active: "2.4.1", platform: "linux/amd64",
  images: [reviewed("web", "ghcr.io/example/shop:2.5.0", "shop 2.4.1", "shop 2.5.0"), reviewed("worker", "ghcr.io/example/shop:2.5.0", "shop 2.4.1", "shop 2.5.0"), reviewed("db", "postgres:16.4", "postgres", "postgres")],
  changes: { added: [], removed: [], changed: [{ service: "web", fields: ["image", "variables"] }, { service: "worker", fields: ["image"] }], unresolved: [], variables_added: ["SHOP_SEARCH_URL"], variables_removed: [] },
  changes_reason: null, bound: "enforced", bound_reason: null, steps: { before_migrate: 1, migrate: 1, after_migrate: 1 }, backup: true,
  findings: [finding("settings", "every setting of the release has a value on the server"), finding("images", "the registry has them, for linux/amd64"), finding("backup", "made 12 hours ago; the update makes a new one first")],
};
const workspace = {
  name: "shop",
  environments: [{ name: "production", stack: null, deployment: null, server: { address: "shop-production", folder: "/srv/shop", can_install: true, can_update: true } }],
};
const timeline = { observed: now, server: "read", reason: null, entries: [
    { kind: "backup", from: null, to: null, started: now - ofShop, finished: now - ofShop + 40, ending: "succeeded", proven: null, message: null, by: schedule, origin: "server", job: null, database: "unchanged" },
    { kind: "update", from: "2.3.0", to: "2.4.1", started: now - 3 * DAY, finished: now - 3 * DAY + 70, ending: "succeeded", proven: true, message: null, by: ann, origin: "server", job: null, database: "may_have_changed" },
  ],
  recovery: { active: "2.4.1", settled: true, database: "may_have_changed", restore_point: null, backup: { configured: true, last: now - ofShop, succeeded: true }, drill: { last: null, succeeded: null }, options: [] },
};

const answers = {
  "GET me": { id: 1, name: "ann", role: "owner", authenticator: true, must_set_up: false, terminal_link_until: null, sessions: [{ id: 1, made: now, seen: now, current: true }] },
  "GET stacks": stacks,
  "GET problems": stacks.map(({ number, name, environment }) => ({
    number, name, environment, watch: "on", looked: now - 30, waiting: 0, told: true,
    problems: number === 2
      ? [{ label: "api", since: now - 2 * HOUR, detail: "is unhealthy" }, { label: "worker", since: now - 2 * HOUR, detail: "has stopped" }, { label: "backup", since: now - 4 * HOUR, detail: "30 hours ago; it may be at most 26 hours old" }]
      : [],
  })),
  "GET activity": activity,
  "GET disk": diskLook,
  "GET github": { connections: [{
    number: 1, account: "example-team", organization: true, app: "orcargo-3f9a2c", since: now - 9 * DAY, apps: [],
    install: "https://github.com/apps/orcargo-3f9a2c/installations/new", settings: "https://github.com/organizations/example-team/settings/apps/orcargo-3f9a2c",
  }] },
  "GET github/1/repositories": { installed: true, more: false, repositories: [["blog", true, 20 * MINUTE], ["shop", true, 5 * HOUR], ["website", false, 3 * DAY]]
    .map(([name, hidden, ago], id) => ({ id: id + 1, name: `example-team/${name}`, private: hidden, branch: "main", pushed: now - ago })) },
  "GET settings": { authenticator_required: true, would_stop: { people: 0, keys: 0 } },
  "GET alerts": { set: true, kind: "telegram", since: now - 40 * DAY, readable: true, webhook: { set: true, since: now - 12 * DAY }, email: { set: false } },
  "GET copies": { set: true, sent: now - ofShop, sending: false, problem: null },
  "GET addresses": {
    format: 1, seen_seconds_ago: 4, gateway: { state: "running", port: 80, https_port: 443, public: true, current: true }, notes: [],
    addresses: [[1, "shop.example.com", "web"], [3, "blog.example.com", "web"]].map(([stack, name, to], id) => ({
      id, name, url: `https://${name}`, stack: stacks[stack - 1], service: to, port: 8080, from: "added", state: "works", certificate: "61 days",
    })),
  },
  "GET stacks/1/history": history,
  "GET stacks/1/jobs": shopJobs,
  "GET stacks/4/backups": { archives: 14, bytes: 0.9 * GB, unfinished: 0, unfinished_bytes: 0, keep: 14, least: 2, most: 1000, times: ["02:30", "14:00"], next: tonight },
  "GET stacks/4/variables": [],
  "GET workspace": null,
  "POST workspace/versions": ["2.5.0", "2.4.1", "2.4.0", "2.3.0"],
  "POST workspace/review": review,
  "POST workspace/timeline": timeline,
  "POST workspace/status": { name: "shop", environment: "production", ...reports[1] },
};

/** The backups that are there, newest first: how long ago, how large, of which version, and why one cannot be put back. */
const points = (version, ...found) => ({
  format: 1, version, blocked: null, left_out: 0, can_backup: true,
  backups: found.map(([ago, bytes, made, refused = null]) => ({ name: `manual-${now - ago}.${bytes ? "tar" : "sql"}`, time: now - ago, bytes, version: made, refused })),
});
const old = (made, version) => `it was made with ${made}, and ${version} is in use`;
answers["GET stacks/1/restore-points"] = points("2.4.1",
  [ofShop, null, "2.4.1"], [ofShop + DAY, null, "2.4.1"], [ofShop + 2 * DAY, null, "2.4.1"], [ofShop + 3 * DAY, null, "2.3.0", old("2.3.0", "2.4.1")]);
answers["GET stacks/4/restore-points"] = points("17.2", ...Array.from({ length: 14 }, (_, at) => [ofNotes + at * 12 * HOUR, 64e6 - at * 4e5, "17.2"]));

/** An app from the code on a Git server. It is only in the pictures about it, so the list of stacks stays short in the others. */
const site = {
  number: 6, name: "site", environment: "default", version: "20261230-101500", managed: true, can_update: true, can_backup: true, backup_stops_app: true,
  can_restore: true, from_code: true, versions: true,
};
reports[6] = {
  outcome: "ok",
  services: [service("site", "app", site.version, { since: "Up 3 hours (healthy)" })],
  findings: [disk, finding("new commits", "each new commit goes live by itself")],
};
const earlier = (version, started, backup, source = null) => ({ version, started: now - started, backup: now - backup, refused: null, source });
Object.assign(answers, {
  "GET stacks/6/versions": {
    format: 1, version: site.version, data: true, blocked: null,
    source: { commit: hex("site current", 40), title: "Add the help page" },
    earlier: [earlier("20261229-164210", 22 * HOUR, 3.4 * HOUR, { commit: hex("site earlier", 40), title: "Fix the sign-in page" }), earlier("20261228-090500", 2.2 * DAY, 22 * HOUR, { file: "site.zip" }), earlier("20261227-143012", 3 * DAY, 2.2 * DAY)],
  },
  "GET stacks/6/restore-points": points(site.version, [3.4 * HOUR, 12e6, "20261229-164210"]),
  "GET stacks/6/backups": { archives: 3, bytes: 0.04 * GB, unfinished: 0, unfinished_bytes: 0, keep: null, least: 2, most: 1000, times: [], next: null },
  "GET stacks/6/entries": {
    data: "/data",
    before: "./migrate",
    health: "3000/health",
    moving: null,
    code: { start: null, before: null, health: null },
  },
  "GET stacks/6/git": {
    git: {
      address: "git@git.example.com:team/site.git", branch: null, token: false, key: `ssh-ed25519 ${"Example".repeat(9)} orcargo`,
      follow: { state: "on", version: null, since: null, why: null },
    },
  },
  "GET stacks/6/webhook": {
    webhook: { addresses: [`https://site.example.com/.well-known/orcargo/hook/${"0123456789abcdef".repeat(2)}`], missing: [] },
  },
  "GET stacks/6/variables": [],
});
/** The build of its version in use, as it ended. */
const buildOf = (version, said, problem = null) => ({
  id: 4, title: `Build ${version}`, started: now - 4 * 60, finished: now - 60, running: false, problem, question: null, lines: said, next: said.length,
});
answers["GET stacks/6/job"] = buildOf(site.version, [
  "Fetching git@git.example.com:team/site.git.", `Commit ${hex("site current", 40)}`, `Building version ${site.version}. Files that go along: 128, 2 MB.`,
  "It gets at most 4 GB of memory and 30 minutes.", "No Dockerfile: Orcargo builds this with Railpack 0.46.2. Found: Node.js 26.15.1, started with `npm run start`.",
  "#24 exporting to image", "#24 DONE 3.1s", "", `Version ${site.version} is built.`, "", "Everything is good.", "",
  `site, default: from 20261229-164210 to ${site.version}.`, "", "> ./migrate", "  2 migrations ran", "", "> docker compose up -d app", "",
  `Waiting until ${site.version} is healthy, at most 2 minutes.`, "", `Verified that ${site.version} works: the health command succeeded.`, "", `${site.version} runs.`,
]);

/** An app whose first version could not be built. It is in the one picture about that. */
const first = { ...site, number: 7, name: "forum", version: "20261230-153600" };
reports[7] = {
  outcome: "fail",
  services: [service("forum", "app", "-", { container: "", state: "not started", since: "", health: "-", outcome: "fail" })],
  findings: [disk],
};
const refused = buildOf(first.version, [], "Orcargo found PHP. Without a Dockerfile it builds Node.js, Python, Go and static sites; add a Dockerfile for others");
Object.assign(answers, {
  "GET stacks/7/job": refused,
  "GET stacks/7/jobs": [refused],
  "GET stacks/7/git": { git: null },
  "GET stacks/7/entries": { data: null, before: null, health: null, moving: null, code: null },
  "GET stacks/7/versions": { format: 1, version: first.version, source: null, data: false, blocked: null, earlier: [] },
  "GET stacks/7/backups": null,
  "GET stacks/7/variables": [],
});
/** The stacks that a picture shows. */
let shownStacks = stacks;

/** What the page is asked to be: the panel of people, or the page of `orcargo web`. */
let mode = "people";
const unknown = new Set();

function answer(method, path) {
  if (path === "hello") return { mode, setup: false };
  const listed = mode === "key" ? [stacks[0]] : shownStacks;
  if (method === "GET" && path === "stacks") return listed;
  const [, number, what] = /^stacks\/(\d+)\/(\w+)/.exec(path) ?? [];
  const { name, environment } = shownStacks[number - 1] ?? {};
  if (what === "status") return { name, environment, ...reports[number] };
  if (what === "usage") return usage.filter((one) => one.name.startsWith(`${name}-`));
  if (what === "logs") return logs;
  const found = answers[`${method} ${path}`];
  if (found !== undefined) return found;
  // The page shows nothing about the backups of a stack that Orcargo does not know them of.
  if (what === "restore") return undefined;
  if (what === "job") return { ...shopJobs[0], question: null, lines: [], next: 0 };
  if (what === "jobs") return [];
  if (what === "history" && number === "4") return { attempts: [], next: null, last_backup: { started: now - ofNotes, finished: now - ofNotes + 12, succeeded: true, by: schedule } };
  if (what === "history") return { attempts: [], next: null, last_backup: null };
  unknown.add(`${method} ${path}`);
  return undefined;
}

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".woff2": "font/woff2" };
const server = createServer(async (request, response) => {
  const path = new URL(request.url, "http://localhost").pathname.slice(1);
  if (path.startsWith("api/v1/")) {
    const value = answer(request.method, path.slice(7));
    response.writeHead(value === undefined ? 404 : 200, { "content-type": "application/json" });
    response.end(value === undefined ? "not in the invented machine" : JSON.stringify(value));
    return;
  }
  const file = path || "index.html";
  if (!/^[a-z0-9.]+$/.test(file)) return response.writeHead(404).end();
  try {
    const body = await readFile(join(root, "webapp/page", file));
    response.writeHead(200, { "content-type": TYPES[extname(file)] ?? "text/plain" }).end(body);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
const base = `http://127.0.0.1:${server.address().port}`;

// The browser, spoken to over its own protocol so that nothing has to be installed.
const sleep = (time) => new Promise((done) => setTimeout(done, time));
const profile = await mkdtemp(join(tmpdir(), "orcargo-pictures-"));
const chrome = spawn(chromePath, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run", "--hide-scrollbars", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
const port = await new Promise((found, failed) => {
  let said = "";
  chrome.on("error", failed);
  chrome.on("exit", () => failed(new Error(`the browser ended: ${said}`)));
  chrome.stderr.on("data", (text) => {
    said += text;
    const line = /127\.0\.0\.1:(\d+)\/devtools/.exec(said);
    if (line) found(line[1]);
  });
});
const target = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((one) => one.type === "page");
const socket = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((open) => socket.addEventListener("open", open));
let sent = 0;
const waiting = new Map();
const thrown = [];
socket.addEventListener("message", ({ data }) => {
  const message = JSON.parse(data);
  if (message.id) waiting.get(message.id)?.(message);
  if (message.method === "Runtime.exceptionThrown") thrown.push(message.params.exceptionDetails.exception?.description ?? message.params.exceptionDetails.text);
});
const tell = (method, params = {}) => new Promise((done) => {
  waiting.set(++sent, done);
  socket.send(JSON.stringify({ id: sent, method, params }));
});
const run = async (expression) => (await tell("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })).result?.result?.value;
const until = async (expression, what) => {
  for (let tries = 0; tries < 100; tries += 1) {
    if (await run(expression)) return;
    await sleep(100);
  }
  throw new Error(`never came: ${what}\n${await run("document.body.innerText.slice(0, 1200)")}`);
};
const see = (text) => until(`document.body.innerText.includes(${JSON.stringify(text)})`, text);
const click = async (text) => {
  const button = `[...document.querySelectorAll("button")].find((one) => !one.disabled && (one.innerText.trim() || one.ariaLabel) === ${JSON.stringify(text)})`;
  await until(`Boolean(${button})`, `the button ${text}`);
  await run(`${button}.click()`);
};
/** Types into the field, or chooses in the list, that is number `which` of those that fit. */
const fill = (selector, value, which = 0) => run(`(() => {
  const field = document.querySelectorAll(${JSON.stringify(selector)})[${which}];
  Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value").set.call(field, ${JSON.stringify(value)});
  field.dispatchEvent(new Event(field.tagName === "SELECT" ? "change" : "input", { bubbles: true }));
})()`);

/** Each picture: where it is, how large, and what is done before it is taken. Without a height the whole page is in it. */
const pictures = {
  panel: { path: "stacks", height: 860, before: () => see("Everything is good.") },
  page: { mode: "key", path: "", before: () => see("Up 3 days") },
  release: {
    path: "environments/production/releases", height: 860, workspace, before: async () => {
      await click("Check the server");
      await until('[...document.querySelectorAll("main option")].some((one) => one.value === "2.5.0")', "the versions");
      await fill("main select", "2.5.0");
      await fill("main select", "update", 1);
      await click("Read the review");
      await see("Review of 2.5.0");
      await run('[...document.querySelectorAll("main h2")].find((one) => one.innerText.startsWith("Review of")).scrollIntoView(); scrollBy(0, -40)');
    },
  },
  why: {
    path: "stacks/2", height: 860, before: async () => {
      await see("It ran out of memory");
      await run('[...document.querySelectorAll("main details")].filter((one) => one.innerText.startsWith("Last lines")).forEach((one) => { one.open = true; })');
      await run('[...document.querySelectorAll("main h2")].find((one) => one.innerText === "Services").scrollIntoView(); scrollBy(0, -40)');
    },
  },
  logs: {
    path: "stacks/1", height: 860, before: async () => {
      await see("Up 3 days");
      await click("Log");
      await see("order 1042 confirmed");
      await fill("input[type=search]", "payment");
    },
  },
  backups: { path: "stacks/4", height: 860, before: async () => { await click("Change the times…"); await see("What happens at that time"); } },
  restore: { path: "stacks/1", height: 860, before: async () => { await see("Put back…"); await run('document.querySelector("[aria-label^=\\"Put back the backup of\\"]").click()'); await see("is lost"); } },
  code: {
    path: "stacks", height: 860, before: async () => {
      await see("Everything is good.");
      await click("New app from code");
      await see("Data folder");
      const typed = "dialog input:not([type=file]):not([type=radio]):not([type=checkbox])";
      for (const [at, text] of ["blog", "/data", "./migrate", "3000/health"].entries()) await fill(typed, text, at);
    },
  },
  github: {
    path: "stacks", height: 860, before: async () => {
      await see("Everything is good.");
      await click("New app from code");
      await see("Data folder");
      await fill("dialog input:not([type=file]):not([type=radio]):not([type=checkbox])", "blog");
      const pick = (words) => run(`[...document.querySelectorAll("dialog label")].find((one) => one.innerText.startsWith(${JSON.stringify(words)})).querySelector("input").click()`);
      await pick("A Git server");
      await see("From GitHub");
      if (!(await run('document.body.innerText.includes("Find a repository")'))) await pick("From GitHub");
      await see("example-team/blog");
      await pick("example-team/blog");
    },
  },
  versions: {
    path: "stacks/6", height: 860, apps: [site], before: async () => {
      await see("Earlier versions");
      await run('document.querySelector("[aria-label=\\"Go back to version 20261229-164210\\"]").click()');
      await see("What should happen to it?");
      await run('document.querySelector("dialog input[type=radio]").click()');
    },
  },
  build: { path: "stacks/6/change/4", height: 860, apps: [site], before: () => see(`${site.version} runs.`) },
  refused: { path: "stacks/7", height: 860, apps: [site, first], before: () => see("The first version did not start") },
  commits: {
    path: "stacks/6", height: 860, apps: [site], before: async () => {
      await see("New commits go live by themselves.");
      await run('[...document.querySelectorAll("main h2")].find((one) => one.innerText === "Code").scrollIntoView(); scrollBy(0, -40)');
    },
  },
  alerts: {
    path: "settings", height: 620, before: async () => {
      await see("2 destinations are told");
      await run('[...document.querySelectorAll("main h2")].find((one) => one.innerText === "Alerts").scrollIntoView(); scrollBy(0, -40)');
    },
  },
  activity: { path: "activity", height: 860, before: () => see("Scheduled backup") },
  disk: { path: "disk", height: 860, before: () => see("ghcr.io/example/shop:2.3.0") },
  commands: { path: "commands", height: 860, before: async () => { await see("orcargo"); await fill("main select", "production"); } },
  phone: { path: "stacks", width: 390, height: 844, before: () => see("Everything is good.") },
};

const chosen = process.argv.slice(2);
for (const name of chosen) if (!pictures[name]) throw new Error(`no picture ${name}; there are ${Object.keys(pictures).join(", ")}`);
let failed = false;
try {
  await mkdir(out, { recursive: true });
  await tell("Page.enable");
  await tell("Runtime.enable");
  await tell("Emulation.setTimezoneOverride", { timezoneId: "Europe/Amsterdam" });
  await tell("Emulation.setLocaleOverride", { locale: "en-GB" });
  await tell("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "light" }, { name: "prefers-reduced-motion", value: "reduce" }] });
  await tell("Page.addScriptToEvaluateOnNewDocument", { source: `{
    const Real = Date;
    globalThis.Date = class extends Real {
      constructor(...given) { super(...(given.length ? given : [${now * 1000}])); }
      static now() { return ${now * 1000}; }
    };
  }` });
  await tell("Page.addScriptToEvaluateOnNewDocument", { source: 'if (location.protocol === "http:") localStorage.setItem("orcargo.session", "invented"), localStorage.setItem("orcargo.key", "00")' });
  for (const name of chosen.length ? chosen : Object.keys(pictures)) {
    const { path, width = 1200, height, before, mode: kindOfPage = "people", workspace: shown = null, apps = [] } = pictures[name];
    mode = kindOfPage;
    answers["GET workspace"] = shown;
    shownStacks = [...stacks, ...apps];
    const size = (tall) => tell("Emulation.setDeviceMetricsOverride", { width, height: tall, deviceScaleFactor: 2, mobile: width < 700 });
    await size(height ?? 900);
    await tell("Page.navigate", { url: "about:blank" });
    await tell("Page.navigate", { url: `${base}/${path && `#/${path}`}` });
    await before();
    await sleep(800);
    if (!height) {
      await size(Math.min(3000, await run("document.documentElement.scrollHeight")));
      await sleep(300);
    }
    if (await run("document.documentElement.scrollWidth > document.documentElement.clientWidth")) throw new Error(`${name} is wider than its window`);
    const picture = Buffer.from((await tell("Page.captureScreenshot")).result.data, "base64");
    await writeFile(join(out, `${name}.png`), picture);
    console.log(`${name}.png  ${Math.round(picture.length / 1000)} kB`);
  }
  if (thrown.length) throw new Error(`the page failed: ${thrown[0]}`);
} catch (error) {
  failed = true;
  console.error(error.message);
}
if (unknown.size) console.error(`asked for, but not invented: ${[...unknown].join(", ")}`);
socket.close();
chrome.removeAllListeners("exit");
const ended = new Promise((done) => chrome.once("exit", done));
chrome.kill();
await ended;
server.close();
await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
process.exitCode = failed ? 1 : 0;
