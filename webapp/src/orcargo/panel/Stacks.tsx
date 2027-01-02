import { IconChevronLeft, IconChevronRight, IconPointFilled } from "@tabler/icons-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Callout } from "@/components/page/Callout";
import { Card } from "@/components/page/Card";
import { api, type Stack, send } from "../api";
import { buildVersion } from "../flow";
import { JobWindow } from "../JobWindow";
import s from "../page.module.css";
import { Button, Mark, PageHead, State } from "../parts";
import { faultOf, running, type Standing, standing, wrong } from "../report";
import { EVERY, StackView } from "../StackView";
import { type Look, useLook } from "../useLook";
import { ActWindow } from "./ActWindow";
import { AddressLink } from "./AddressLinks";
import { BackupsKept } from "./BackupsKept";
import { buildFromGit, Code, listed, useCode, useZip, ZipField } from "./Code";
import { CopyCommand, shellArgument } from "./Commands";
import { EntryFields, useEntries } from "./Entries";
import type { Observations } from "./environment/observations";
import { FollowBox } from "./Follow";
import { Field, Problem, useSending } from "./fields";
import { GitFields, gitButton, useGit } from "./Git";
import { go, type Route } from "./route";
import { atLeast } from "./session";
import { type Address, addressesOf } from "./states";
import type { Entry, Me, Watch } from "./types";
import { Variables } from "./Variables";
import { type Workspace, WorkspaceEnvironments } from "./Workspace";

/** Every stack, and at a glance which one is not well. */
export function Stacks({
  me,
  stacks,
  problems,
  activity,
  addresses,
  workspace,
  observations,
  onTally,
}: {
  me: Me;
  stacks: Look<Stack[]>;
  problems: Watch[] | undefined;
  activity: Entry[] | undefined;
  addresses: Address[] | undefined;
  workspace: Look<Workspace | null>;
  observations: Observations;
  /** Tells the menu how the stacks stand, in the words of this screen; null when this screen is left. */
  onTally?: (tally: Tallied | null) => void;
}) {
  const all = stacks.seen?.value.filter((stack) => !stack.removed);
  const project = workspace.seen?.value;
  const other = all?.filter(
    (stack) => !project?.environments.some((one) => one.stack === stack.number),
  );
  // What each row found: what needs fixing comes first. Rows of the same kind keep the order of the list.
  const [ranks, setRanks] = useState<Record<number, number>>({});
  const [creating, setCreating] = useState<"image" | "code" | "catalogue">();
  const [created, setCreated] = useState<Created>();
  const starting = useSending();
  const onRank = useCallback((number: number, rank: number) => {
    setRanks((was) => (was[number] === rank ? was : { ...was, [number]: rank }));
  }, []);
  const onStatus = useCallback(
    (number: number, outcome: Standing) => onRank(number, RANK[outcome]),
    [onRank],
  );
  const rankOf = (one: Stack) => ranks[one.number] ?? UNKNOWN;
  const parts = all && all.length > 0 ? tallyOf(all.map(rankOf)) : null;
  const said = parts
    ? parts
        .filter(([, , words]) => words !== "good" && words !== "running")
        .map(([number, , words]) => `${number} ${words}`)
        .join(", ") ||
      // Good is only said when every stack has shown it.
      (parts.some(([, , words]) => words === "running") ? "all running" : "all good")
    : null;
  const toFix = parts?.some(([, tone]) => tone === "crit") ?? false;
  useEffect(() => {
    onTally?.(said === null ? null : { said, toFix });
    return () => onTally?.(null);
  }, [onTally, said, toFix]);
  return (
    <>
      <PageHead
        title={project?.name ?? "Stacks"}
        after
        lead={!project && all && parts ? <Tally count={all.length} parts={parts} /> : undefined}
        actions={
          !project && all?.length !== 0 && me.role === "owner" ? (
            <>
              <Button onClick={() => setCreating("image")}>New app from an image</Button>
              <Button onClick={() => setCreating("code")}>New app from code</Button>
              <Button onClick={() => setCreating("catalogue")}>New app from the catalogue</Button>
            </>
          ) : undefined
        }
      />
      {workspace.problem && workspace.status !== 404 ? (
        <Callout tone="bad" title="Workspace configuration is unavailable" role="alert">
          {workspace.problem}
        </Callout>
      ) : null}
      {project ? (
        <WorkspaceEnvironments
          workspace={project}
          owner={me.role === "owner"}
          observations={observations}
          onStatus={onStatus}
        />
      ) : null}
      {creating === "code" && me.role === "owner" ? (
        <NewAppFromCode
          onClose={() => setCreating(undefined)}
          onBegun={(app) => {
            setCreating(undefined);
            stacks.again();
            go(`stacks/${app.number}${app.id === undefined ? "" : `/change/${app.id}`}`);
          }}
        />
      ) : null}
      {creating && creating !== "code" && me.role === "owner" ? (
        <NewApp
          kind={creating}
          onClose={() => setCreating(undefined)}
          onCreated={(app) => {
            setCreating(undefined);
            setCreated(app);
            stacks.again();
          }}
        />
      ) : null}
      {created ? (
        <>
          <Callout
            tone="warn"
            title={`${created.name} is made, and not started yet`}
            role="status"
            action={
              <Button
                tone="main"
                disabled={starting.held}
                onClick={starting.submit(async () => {
                  const { id } = await api.act(created.number, { do: "start_all" });
                  setCreated(undefined);
                  go(`stacks/${created.number}/change/${id}`);
                })}
              >
                {starting.sending ? "Starting…" : `Start ${created.name} now`}
              </Button>
            }
          >
            Nothing runs until you start it. An app that is not started counts as a problem after
            about two minutes, and it is sent to the alert destinations that are set.
            {created.kind === "image" && !created.can_update
              ? " This app stays at the image it was made with: no update will be offered for it."
              : ""}
            {created.kind === "image"
              ? " Orcargo makes no backup of an app made from an image."
              : ""}
          </Callout>
          <Problem state={starting} />
        </>
      ) : null}
      {stacks.problem ? (
        <Callout tone="bad" title="This may be out of date" role="alert">
          {stacks.problem}
        </Callout>
      ) : null}
      {all?.length === 0 && !project ? (
        <Card title="No stacks yet">
          <div className={s.form}>
            {me.role === "owner" ? (
              <>
                <p>You can create an app here from code, an image or the catalogue.</p>
                <div className={s.actions}>
                  <Button tone="main" onClick={() => setCreating("code")}>
                    New app from code
                  </Button>
                  <Button onClick={() => setCreating("image")}>New app from an image</Button>
                  <Button onClick={() => setCreating("catalogue")}>
                    New app from the catalogue
                  </Button>
                </div>
              </>
            ) : null}
            <p>
              To list a stack that already runs, an administrator of the machine can run{" "}
              <code>orcargo stacks add &lt;folder&gt;:&lt;environment&gt;</code> in a terminal.
            </p>
          </div>
        </Card>
      ) : null}
      {other && other.length > 0 ? (
        <Card
          flush
          aria-label={project ? "Other local stacks" : "Stacks"}
          title={project ? "Other local stacks" : undefined}
        >
          <ul className={s.rows}>
            {[...other]
              .sort((a, b) => rankOf(a) - rankOf(b))
              .map((one) => (
                <StackRow
                  key={one.number}
                  stack={one}
                  building={
                    activity?.some(
                      (entry) =>
                        entry.source === "job" &&
                        entry.stack === one.number &&
                        entry.running &&
                        buildVersion(entry.title),
                    ) ?? false
                  }
                  alerts={problems?.find((watch) => watch.number === one.number)?.problems.length}
                  onRank={onRank}
                  addresses={addressesOf(addresses, one.number)}
                  onGone={stacks.again}
                />
              ))}
          </ul>
        </Card>
      ) : null}
      {!all && !stacks.problem ? (
        <p className={s.quiet} role="status">
          One moment…
        </p>
      ) : null}
    </>
  );
}

function NewApp({
  kind,
  onClose,
  onCreated,
}: {
  kind: "image" | "catalogue";
  onClose: () => void;
  onCreated: (app: Created) => void;
}) {
  const [name, setName] = useState("");
  const [image, setImage] = useState("");
  const tag = tagOf(image.trim());
  const [recipe, setRecipe] = useState<(typeof RECIPES)[number][0]>("postgresql");
  return (
    <ActWindow
      title={kind === "image" ? "New app from an image" : "New app from the catalogue"}
      yes="Create app"
      onClose={onClose}
      work={async () => {
        const body = kind === "image" ? { name, image } : { name, recipe };
        const app = await send<{ number: number; can_update?: boolean }>(
          `apps/${kind}`,
          "POST",
          body,
        );
        // An answer without the field is from an older program: nothing is known, so nothing is claimed.
        onCreated({ number: app.number, name, kind, can_update: app.can_update !== false });
      }}
    >
      <Field
        label="App name"
        value={name}
        onChange={(event) => setName(event.target.value)}
        maxLength={64}
        required
        data-first
      />
      {kind === "image" ? (
        <Field
          label="Image"
          value={image}
          onChange={(event) => setImage(event.target.value)}
          placeholder="nginx:1.28"
          hint="The name of the image, a colon, and its tag. The tag is the version of the app: an update later moves it to another tag."
          autoCapitalize="off"
          autoCorrect="off"
          maxLength={512}
          required
        />
      ) : (
        <fieldset className={s.choices}>
          <legend>App</legend>
          {RECIPES.map(([value, title, use]) => (
            <label key={value} className={s.pick}>
              <input
                type="radio"
                name="recipe"
                value={value}
                checked={recipe === value}
                onChange={() => setRecipe(value)}
              />
              <span>
                <strong>{title}</strong>
                <span className={s.quiet}>{use}</span>
              </span>
            </label>
          ))}
        </fieldset>
      )}
      {kind !== "image" || tag.kind === "none" ? null : tag.kind === "version" ? (
        <p className={s.quiet} role="status">
          Version: <strong>{tag.tag}</strong>.
        </p>
      ) : (
        <Callout tone="warn" title={TAG_TITLES[tag.kind]} role="status">
          {tag.kind === "digest"
            ? "The app will stay at exactly this image: Orcargo offers no update for it. To get a newer one, you make a new app."
            : `${tag.kind === "missing" ? "Without a tag the version is “latest”" : "It always names the newest image"}, and an update cannot refresh it: Orcargo refuses to update to the version that is already in use. Name a version instead, such as nginx:1.28.`}
        </Callout>
      )}
      {kind === "image" ? (
        <p className={s.quiet}>
          Orcargo makes no backup of an app made from an image, as it does not know where the image
          keeps its data. Back up that data yourself.
        </p>
      ) : null}
      <p className={s.quiet}>
        Orcargo makes the app in a folder of its own and adds it to the list of stacks. It is not
        started by this: the next step offers to start it.
      </p>
    </ActWindow>
  );
}

/** An app from a zip file or a Git server. It is built and started at once, unless a new key has to be added first. */
function NewAppFromCode({
  onClose,
  onBegun,
}: {
  onClose: () => void;
  /** Without `id` nothing is built yet: the page of the app says what is next. */
  onBegun: (app: { number: number; id?: number }) => void;
}) {
  const [name, setName] = useState("");
  const [from, setFrom] = useState<"zip" | "git">("zip");
  const zip = useZip();
  const git = useGit();
  const [follow, setFollow] = useState(true);
  const entries = useEntries();
  const fromZip = async () => {
    const app = await zip.use((source) =>
      send<{ number: number; id: number }>("apps/code", "POST", {
        name,
        ...source,
        entries: entries.said,
      }),
    );
    await listed(app.number);
    onBegun(app);
  };
  const fromGit = async (place: object) => {
    const { number, key } = await send<{ number: number; key: string | null }>("apps/git", "POST", {
      name,
      git: place,
      entries: entries.said,
      follow,
    });
    await listed(number);
    // The app is there. When its build does not begin, trying again here would make a second one.
    const id = key ? undefined : await buildFromGit(number).catch(() => undefined);
    onBegun({ number, id });
  };
  return (
    <ActWindow
      title="New app from code"
      yes={from === "zip" ? "Build and start" : gitButton(git, "Build and start")}
      disabled={from === "git" && git.fromGitHub && !git.picked}
      onClose={onClose}
      work={() => (from === "zip" ? fromZip() : git.use(fromGit))}
    >
      <Field
        label="App name"
        value={name}
        onChange={(event) => setName(event.target.value)}
        maxLength={64}
        required
        data-first
      />
      <fieldset className={s.choices}>
        <legend>Where the code is</legend>
        {(
          [
            ["zip", "A zip file", "You send it from this device."],
            [
              "git",
              "A Git server",
              "Orcargo fetches the newest commit, now and for later versions.",
            ],
          ] as const
        ).map(([value, title, use]) => (
          <label key={value} className={s.pick}>
            <input
              type="radio"
              name="from"
              value={value}
              checked={from === value}
              onChange={() => setFrom(value)}
            />
            <span>
              <strong>{title}</strong>
              <span className={s.quiet}>{use}</span>
            </span>
          </label>
        ))}
      </fieldset>
      {from === "zip" ? (
        <ZipField zip={zip} />
      ) : (
        <>
          <GitFields
            git={git}
            onRepository={(repository) => {
              const name = repository.split("/")[1]?.replace(/[^A-Za-z0-9_-]/g, "-");
              setName((current) => current || name?.slice(0, 64) || "");
            }}
          />
          <FollowBox checked={follow} onChange={setFollow} />
        </>
      )}
      <EntryFields entries={entries} />
      <p className={s.quiet}>
        Orcargo builds the code on this machine and starts the app. When it needs settings, add them
        as variables on its page and build it again.
      </p>
    </ActWindow>
  );
}

/** An app that was just made here. */
interface Created {
  number: number;
  name: string;
  kind: "image" | "catalogue";
  can_update: boolean;
}

type Tag = { kind: "none" | "missing" | "latest" | "digest" } | { kind: "version"; tag: string };

const TAG_TITLES = {
  missing: "This image has no tag",
  latest: "The tag “latest” is not a version",
  digest: "This image is named by its digest",
};

/** What the reference of an image says about its version. A colon before the last slash is a port, not a tag. */
export function tagOf(image: string): Tag {
  if (image === "") return { kind: "none" };
  if (image.includes("@")) return { kind: "digest" };
  const last = image.slice(image.lastIndexOf("/") + 1);
  const at = last.indexOf(":");
  const tag = at < 0 ? "" : last.slice(at + 1);
  if (tag === "") return { kind: "missing" };
  return tag === "latest" ? { kind: "latest" } : { kind: "version", tag };
}

/** The apps of the catalogue, and what each is for in one line. */
const RECIPES = [
  ["postgresql", "PostgreSQL", "A database for the data of other apps."],
  ["mariadb", "MariaDB", "A database for apps that ask for MySQL or MariaDB."],
  ["valkey", "Valkey", "A fast store in memory, used by other apps as a cache or a queue."],
  ["uptime_kuma", "Uptime Kuma", "Watches whether websites and services answer, and tells you."],
  ["gitea", "Gitea", "Keeps Git repositories, with a web page to read and review them."],
] as const;

/** How the stacks stand, as the menu says it too. */
export interface Tallied {
  said: string;
  toFix: boolean;
}

/** How many stacks stand how, worst first, in the words of their rows. */
function tallyOf(all: number[]) {
  const of = (rank: number) => all.filter((one) => one === rank).length;
  return (
    [
      [of(BROKEN), "crit", "to fix"],
      [of(DOUBTFUL), "warn", "to look at"],
      [of(UNKNOWN), "neutral", "not checked"],
      [of(BUILDING), "neutral", "building a first version"],
      [of(RUNS), "neutral", "running"],
      [of(WELL), "good", "good"],
    ] as const
  ).filter(([number]) => number > 0);
}

function Tally({ count, parts }: { count: number; parts: ReturnType<typeof tallyOf> }) {
  return (
    <>
      <span>
        {count} {count === 1 ? "stack" : "stacks"}:
      </span>
      {parts.map(([number, tone, words]) => (
        <State key={words} tone={tone} shape={words === "running" ? IconPointFilled : undefined}>
          {number} {words}
        </State>
      ))}
    </>
  );
}

const BROKEN = 0;
const DOUBTFUL = 1;
const UNKNOWN = 2;
/** Nothing is wrong, and not everything has a check: beside the good ones, and not called good. */
const BUILDING = 3;
const RUNS = 4;
const WELL = 5;
const RANK = {
  fail: BROKEN,
  warn: DOUBTFUL,
  unknown: UNKNOWN,
  runs: RUNS,
  no_check: RUNS,
  ok: WELL,
};

function StackRow({
  stack,
  building,
  alerts,
  onRank,
  addresses,
  onGone,
}: {
  stack: Stack;
  building: boolean;
  alerts: number | undefined;
  addresses: Address[];
  onRank: (number: number, rank: number) => void;
  onGone: () => void;
}) {
  const unusable = stack.problem !== undefined;
  const status = useLook(
    () => (unusable ? Promise.resolve(null) : api.status(stack.number)),
    EVERY,
  );
  const report = status.seen?.value;
  const old = status.problem !== null;
  // Somebody else took it off the list: read the list again, so that its row goes.
  const gone = useRef(onGone);
  gone.current = onGone;
  useEffect(() => {
    if (status.status === 404) gone.current();
  }, [status.status]);
  const firstBuilding =
    stack.from_code &&
    building &&
    report &&
    !old &&
    !report.findings.some((one) => one.label === "last update") &&
    report.services?.length &&
    report.services.every((one) => !one.container);
  const rank = firstBuilding
    ? BUILDING
    : unusable || alerts
      ? BROKEN
      : report && !old
        ? RANK[standing(report)]
        : UNKNOWN;
  useEffect(() => onRank(stack.number, rank), [onRank, stack.number, rank]);
  return (
    <li className={`${s.row} ${s.opens}`} aria-label={`${stack.name} ${stack.environment}`}>
      <span className={s.mark}>
        {unusable ? (
          <State tone="crit">Cannot be used</State>
        ) : old ? (
          <State>{report ? "Out of date" : "Not checked"}</State>
        ) : firstBuilding ? (
          <State>Building its first version</State>
        ) : report ? (
          <Mark outcome={standing(report)} />
        ) : (
          <State>Checking…</State>
        )}
      </span>
      <span className={s.what}>
        {/* The link covers the whole row. */}
        <a className={s.stackLink} href={`#/stacks/${stack.number}`}>
          {stack.name} <span className={s.quiet}>{stack.environment}</span>
        </a>
        {unusable ? (
          <span className={s.quiet}>{faultOf(stack.problem ?? "").short}</span>
        ) : (
          <>
            <span className={s.quiet}>
              {old ? status.problem : report && !firstBuilding ? wrong(report) : null}
            </span>
            <span className={`${s.quiet} ${s.narrowOnly}`}>
              {[stack.version, report && !old && !firstBuilding ? running(report) : null]
                .filter(Boolean)
                .join(" · ")}
            </span>
          </>
        )}
        {addresses[0] ? (
          <span className={s.above}>
            <AddressLink one={addresses[0]} />
            {addresses.length > 1 ? (
              <span className={s.quiet}> and {addresses.length - 1} more</span>
            ) : null}
          </span>
        ) : null}
        {alerts && !firstBuilding ? (
          <span className={s.quiet}>
            The alerts see {alerts} {alerts === 1 ? "problem" : "problems"}.
          </span>
        ) : null}
      </span>
      {unusable ? null : (
        <span className={s.meta}>
          {stack.version ? <strong>{stack.version}</strong> : null}
          {report && !old && !firstBuilding && running(report) ? (
            <span>{running(report)}</span>
          ) : null}
        </span>
      )}
      <IconChevronRight className={s.chevron} size={18} stroke={1.8} aria-hidden />
    </li>
  );
}

function TakeOff({ stack, onDone }: { stack: Stack; onDone: () => void }) {
  const [open, setOpen] = useState(false);
  return (
    <Card title="Remove from this list">
      <div className={s.said}>
        <p>
          The stack leaves this page and its alerts stop. Nothing of the stack is touched: its
          containers, files and data stay as they are, and <code>orcargo stacks add</code> puts it
          back.
        </p>
        <div className={s.actions}>
          <Button tone="risk" onClick={() => setOpen(true)}>
            Remove from this list…
          </Button>
        </div>
        {open ? (
          <ActWindow
            title={`Take ${stack.name}, ${stack.environment} from this list?`}
            yes="Remove from the list"
            danger
            onClose={() => setOpen(false)}
            work={async () => {
              await send(`stacks/${stack.number}`, "DELETE");
              setOpen(false);
              onDone();
            }}
          >
            <p>Nothing of the stack is touched.</p>
          </ActWindow>
        ) : null}
      </div>
    </Card>
  );
}

/**
 * Removing an app made in the panel. What comes first depends on the app: one with a backup command is
 * backed up, always; one without is removed only after the owner says that there is no backup. The
 * server decides which it is, so a refusal of it is shown as it comes.
 */
function RemoveApp({ stack }: { stack: Stack }) {
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [agreed, setAgreed] = useState(false);
  const backup = stack.can_backup === true;
  return (
    <Card title="Remove app">
      <div className={s.said}>
        {backup ? (
          <p>
            Orcargo must finish a final backup before it removes the containers. Files, backups and
            volumes are kept.
          </p>
        ) : (
          <>
            <p>
              <strong>Orcargo has no backup of this app</strong>, and cannot make one: the app has
              no backup command.
            </p>
            <p>
              Removing it deletes its containers, and what is stored only inside them is lost. Its
              files and volumes are kept.
            </p>
          </>
        )}
        <Button
          tone="risk"
          onClick={() => {
            setName("");
            setAgreed(false);
            setOpen(true);
          }}
        >
          Remove app…
        </Button>
      </div>
      {open ? (
        <ActWindow
          title={backup ? `Remove ${stack.name}?` : `Remove ${stack.name} without a backup?`}
          yes={backup ? "Back up and remove" : "Remove without a backup"}
          danger
          onClose={() => setOpen(false)}
          work={async () => {
            const job = await send<{ id: number }>(
              `stacks/${stack.number}/remove`,
              "POST",
              backup ? { name } : { name, without_backup: true },
            );
            setOpen(false);
            go(`stacks/${stack.number}/change/${job.id}`);
          }}
        >
          {backup ? (
            <p>
              Orcargo makes a final backup first. If that backup fails, nothing is removed. Then the
              containers are deleted; files, backups and volumes are kept.
            </p>
          ) : (
            <>
              <Callout tone="bad" title="Orcargo has no backup of this app">
                This app has no backup command, so none is made before it is removed. This cannot be
                taken back.
              </Callout>
              <ul className={s.points}>
                <li>
                  <strong>Lost:</strong> the containers of {stack.name}, and everything stored only
                  inside them.
                </li>
                <li>
                  <strong>Kept:</strong> the files of the app on this machine, and its volumes.
                </li>
              </ul>
              <label className={`${s.check} ${s.pledge}`}>
                <input
                  type="checkbox"
                  checked={agreed}
                  onChange={(event) => setAgreed(event.target.checked)}
                  required
                  data-first
                />
                <span>I know that there is no backup of {stack.name}.</span>
              </label>
            </>
          )}
          <Field
            label={`Type ${stack.name} to confirm`}
            value={name}
            onChange={(event) => setName(event.target.value)}
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="off"
            required
            data-first={backup ? true : undefined}
          />
        </ActWindow>
      ) : null}
    </Card>
  );
}

/** Why a stack cannot be used: one line, and behind it the lines of the settings file that it is about. */
function Fault({ text, environment }: { text: string; environment: string }) {
  const { short, rest } = faultOf(text);
  return (
    <div className={s.said}>
      <p className={s.why}>{short}</p>
      {rest ? (
        <>
          <details className={s.fault}>
            <summary>Details</summary>
            {/* biome-ignore lint/a11y/noNoninteractiveTabindex: the keyboard must be able to scroll it */}
            <pre tabIndex={0}>{rest}</pre>
          </details>
          <p>After a change, check the file in the folder of the stack:</p>
          <CopyCommand command={`orcargo config -e ${shellArgument(environment)}`} />
        </>
      ) : null}
    </div>
  );
}

/** One stack, with everything that the role of the person allows. */
export function StackPage({
  me,
  route,
  stacks,
  addresses,
  onTakenOff,
  onChange,
}: {
  me: Me;
  route: Extract<Route, { screen: "stack" }>;
  stacks: Look<Stack[]>;
  addresses: Address[] | undefined;
  onTakenOff: (number: number) => void;
  /** A change of this stack ended. */
  onChange: () => void;
}) {
  // How many changes ended while this page is open: what a backup leaves is read again after each.
  const [changes, setChanges] = useState(0);

  const stack = stacks.seen?.value.find((one) => one.number === route.number);
  const title = stack?.managed
    ? stack.name
    : stack
      ? `${stack.name}, ${stack.environment}`
      : "Stack";
  useEffect(() => {
    if (!stack || stack.problem) document.title = `${title} · Orcargo`;
  }, [title, stack]);
  const app = stack?.managed && !stack.problem && !stack.removed && me.role === "owner";
  const code = useCode({
    number: route.number,
    enabled: !!app && !!stack?.from_code,
    changes,
    change: route.change,
  });
  const retryFirstBuild =
    app && !code.look.problem && code.git !== undefined ? (
      <Button tone="main" onClick={() => code.setOpen(code.git ? "firstGit" : "firstZip")}>
        {code.git ? "Build the newest commit…" : "Send a new zip file…"}
      </Button>
    ) : undefined;
  return (
    <>
      <header className={s.pageHead}>
        <p>
          <a className={s.back} href="#/stacks">
            <IconChevronLeft size={16} stroke={1.8} aria-hidden />
            All stacks
          </a>
        </p>
        <h1 className={s.title}>{title}</h1>
      </header>
      {!stack ? (
        <p className={s.quiet} role="status">
          {stacks.seen
            ? "There is no stack with this number on the list."
            : (stacks.problem ?? "One moment…")}
        </p>
      ) : stack.removed ? (
        <>
          <Callout tone="neutral" title="App removed">
            Its containers are gone, and so are the networks that Docker Compose made for it alone,
            when nothing else was attached to them. Its files, backups and volumes are still on the
            host. The web addresses that were added to it are free for another app. The change that
            removed it lists every network that stayed, and why.
          </Callout>
          {route.change !== undefined && atLeast(me.role, "operator") ? (
            <JobWindow
              stack={stack.number}
              environment={stack.environment}
              only={route.change}
              onClose={() => go(`stacks/${stack.number}`)}
              onEnd={stacks.again}
            />
          ) : null}
        </>
      ) : stack.problem ? (
        <Callout tone="bad" title="This stack cannot be used" role="alert">
          <Fault text={stack.problem} environment={stack.environment} />
        </Callout>
      ) : (
        <StackView
          key={`${stack.number}/${route.change ?? ""}`}
          number={stack.number}
          stack={stack}
          addresses={addressesOf(addresses, stack.number)}
          buildAddresses={
            me.role === "owner" && addresses ? addressesOf(addresses, stack.number) : undefined
          }
          retryFirstBuild={retryFirstBuild}
          onChange={() => {
            stacks.again();
            setChanges((count) => count + 1);
            onChange();
          }}
          mayOperate={atLeast(me.role, "operator")}
          mayRestore={atLeast(me.role, "owner")}
          diskAt="#/disk"
          afterBackup={
            stack.managed && stack.backup_stops_app ? (
              <BackupsKept
                key={stack.number}
                number={stack.number}
                name={stack.name}
                role={me.role}
                changes={changes}
              />
            ) : null
          }
          change={route.change}
          onChangeClosed={() => go(`stacks/${stack.number}`)}
        />
      )}
      {app && stack.from_code ? <Code stack={stack} code={code} /> : null}
      {app ? <Variables key={stack.number} number={stack.number} /> : null}
      {stack && atLeast(me.role, "admin") ? (
        <section className={s.careful} aria-labelledby="careful">
          <h2 id="careful" className={s.sectionTitle}>
            Removing
          </h2>
          {app ? <RemoveApp key={`remove/${stack.number}`} stack={stack} /> : null}
          <TakeOff
            key={stack.number}
            stack={stack}
            onDone={() => {
              onTakenOff(stack.number);
              go("stacks");
            }}
          />
        </section>
      ) : null}
    </>
  );
}
