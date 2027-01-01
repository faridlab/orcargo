import { IconAlertTriangle, IconExternalLink } from "@tabler/icons-react";
import { type FormEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { Callout } from "@/components/page/Callout";
import { Card } from "@/components/page/Card";
import {
  type Attempt,
  api,
  type Backup,
  type History,
  type Job,
  type JobHead,
  type Order,
  problemOf,
  type Stack,
} from "./api";
import { EarlierVersions } from "./EarlierVersions";
import { attemptEnding, attemptStages, buildVersion, NOT_VERIFIED, type Stage } from "./flow";
import { firstParagraph, JobWindow } from "./JobWindow";
import { LogWindow } from "./LogWindow";
import s from "./page.module.css";
import { ActWindow } from "./panel/ActWindow";
import { AddressLink } from "./panel/AddressLinks";
import { ago } from "./panel/environment/model";
import type { Address } from "./panel/states";
import { byWhom, who } from "./panel/who";
import { Button, Detail, Flow, Mark, moment, Sentence, State, When, WhyNot, Window } from "./parts";
import { RestorePoints } from "./RestorePoints";
import {
  HIDDEN,
  hiddenOnce,
  type Report,
  running as runningOf,
  type Service,
  servicesForCard,
  standing,
  standingOf,
  summary,
} from "./report";
import { useLook } from "./useLook";

/** How long the page waits before it looks again. */
export const EVERY = 30_000;

/** The sentence that says why buttons are off. */
const WHY = "why-off";

const clock = (at: Date) => at.toLocaleTimeString([], { hour12: false });

type Open =
  | { what: "job"; only?: number }
  | { what: "log"; name: string }
  | { what: "check" }
  | { what: "update" }
  | { what: "backup" }
  | { what: "rollback"; last: Attempt }
  | { what: "sure"; order: Order; title: string; text: string; yes: string };

/** When it was looked at, and how long ago once that is longer than two looks. */
function LastChecked({ at }: { at: Date }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 10_000);
    return () => clearInterval(timer);
  }, []);
  const age = Math.max(now, at.getTime()) - at.getTime();
  return (
    <span>
      Last checked at {clock(at)}
      {age > 2 * EVERY ? `, ${ago(at.getTime() / 1000, now / 1000)}` : ""}
    </span>
  );
}

/** One stack: how it is, and everything that can be done with it. */
export function StackView({
  number,
  stack,
  addresses = [],
  onChange,
  mayOperate = true,
  mayRestore = true,
  afterBackup,
  diskAt,
  change,
  onChangeClosed,
  retryFirstBuild,
  buildAddresses,
}: {
  number: number;
  stack: Stack;
  /** The names that lead to it. */
  addresses?: Address[];
  onChange: () => void;
  /** False for who may only look: nothing that changes the stack is offered, and no text of programs. */
  mayOperate?: boolean;
  /** False for who may not put a database back, as that loses what was written since. */
  mayRestore?: boolean;
  /** What the panel knows about the backups of this stack, shown beside the backup itself. */
  afterBackup?: ReactNode;
  /** Where the screen is that says what uses the disk; only the panel has one. */
  diskAt?: string;
  /** A change to show at once, by its number. */
  change?: number;
  onChangeClosed?: () => void;
  retryFirstBuild?: ReactNode;
  buildAddresses?: Address[];
}) {
  const status = useLook(() => api.status(number), EVERY);
  const usage = useLook(() => api.usage(number), EVERY);
  const history = useLook(() => api.history(number), EVERY);
  // A viewer may not read one change, only the list of them.
  const job = useLook<Pick<Job, "id" | "running" | "title" | "question" | "problem">>(
    () =>
      mayOperate
        ? api.job(number, Number.MAX_SAFE_INTEGER)
        : api.jobs(number).then((all) => {
            const one = all.find((head) => head.running) ?? all[0];
            return {
              id: one?.id ?? 0,
              running: one?.running ?? false,
              title: one?.title ?? "",
              question: null,
              problem: one?.problem ?? null,
            };
          }),
    5_000,
  );
  const activity = useLook(() => api.jobs(number), EVERY);
  const [chosen, setOpen] = useState<Open | null>(
    change === undefined ? null : { what: "job", only: change },
  );
  // A window of something the role no longer allows closes by itself.
  const open = mayOperate ? chosen : null;
  const [problem, setProblem] = useState<string | null>(null);

  // Somebody else took the stack off the list: the list is read again, and this page stops asking.
  const listChanged = useRef(onChange);
  listChanged.current = onChange;
  useEffect(() => {
    if (status.status === 404) listChanged.current();
  }, [status.status]);

  const report = status.seen?.value;
  const services = report?.services ?? [];
  const { attempts, more, loadingMore, moreProblem, loadMore } = useChanges(
    number,
    history.seen?.value,
  );
  const last = attempts.at(-1);
  const unfinished =
    last !== undefined && last.ending !== "succeeded" && last.ending !== "restored";
  const changes = changesOf(attempts, activity.seen?.value ?? [], more);
  // The list is asked less often, and can still call a change running that ended. One that ended never runs again.
  const newest = job.seen?.value;
  const running = Boolean(
    newest?.running || activity.seen?.value.some((one) => one.running && one.id !== newest?.id),
  );
  const seenHistory = history.problem ? undefined : history.seen?.value;
  const neverStarted =
    stack.from_code &&
    seenHistory &&
    seenHistory.next == null &&
    !attempts.some((one) => one.ending === "succeeded" || one.ending === "restored");
  const knownBuild = activity.problem
    ? undefined
    : activity.seen?.value.find((one) => buildVersion(one.title));
  const latest = job.problem ? undefined : job.seen?.value;
  const firstBuild = neverStarted
    ? latest && buildVersion(latest.title) && latest.id >= (knownBuild?.id ?? 0)
      ? latest
      : knownBuild
    : undefined;
  // The history can tell of the start before the change itself has ended: it is the first build until then.
  const [firstId, setFirstId] = useState<number>();
  const begun = firstBuild?.running ? firstBuild.id : undefined;
  useEffect(() => {
    if (begun !== undefined) setFirstId(begun);
  }, [begun]);
  const isFirst = latest !== undefined && latest.id === firstId;
  const firstBuilding = begun !== undefined || (isFirst && latest.running);
  const firstProblem = firstBuild && !running ? firstBuild.problem : null;
  const crashed = report?.services?.find(
    (one) => one.container && standingOf(one) !== "ok",
  )?.container;
  // The short question every five seconds is the first to notice that nobody answers any more.
  const silent = job.problem !== null && job.status === null;
  const old = status.problem !== null || silent;
  const historyUnavailable =
    !history.seen || !!history.problem || !activity.seen || !!activity.problem;
  // What was seen before a change ended says nothing about now.
  const [ended, setEnded] = useState<Date | null>(null);
  const waiting = ended !== null && (status.seen?.at ?? 0) < ended && !old;
  // Right after the first build the old look still says that there is no image.
  const notYet = firstBuilding || (isFirst && waiting);
  // Nothing is offered on top of what may be old, or beside another change.
  const held = running || old || waiting || !report || historyUnavailable;
  const mayStart = !held && !unfinished;
  // Why the buttons are off, said where they are.
  const why = !mayOperate
    ? "You may look. An operator can start, stop and update."
    : running
      ? "A change is running. Nothing else can be started until it ends."
      : old
        ? "Orcargo does not answer, so nothing can be done from here now."
        : waiting || !report
          ? "Checking the stack before anything can be started."
          : historyUnavailable
            ? "Waiting for recent changes and deployment history. Refresh if this persists."
            : unfinished
              ? `The last ${last?.kind === "install" ? "first start" : last?.kind} did not finish. ${
                  last?.kind === "install" ? "Finish it first" : "Update again or go back first"
                }: starting or restarting a service now could start the wrong version.`
              : null;

  useEffect(() => {
    document.title = `${old ? "(?) " : !firstBuilding && report?.outcome === "fail" ? "(!) " : ""}${stack.managed ? stack.name : `${stack.name}, ${stack.environment}`} · Orcargo`;
  }, [old, report, stack, firstBuilding]);

  /** Sends an order of a window, which stays open and says why when it is refused. */
  const orderHere = async (order: Order) => {
    setProblem(null);
    await api.act(number, order);
    setOpen({ what: "job" });
    job.again();
  };
  const begin = async (order: Order) => {
    setProblem(null);
    try {
      await api.act(number, order);
      setOpen({ what: "job" });
    } catch (error) {
      setOpen(null);
      setProblem(problemOf(error));
    }
    job.again();
  };
  const lookAgain = () => {
    status.again();
    usage.again();
    history.again();
    activity.again();
    job.again();
    onChange();
  };

  // A change ends in this window, in a closed one, or on another page: look again in every case.
  const refresh = useRef(lookAgain);
  refresh.current = lookAgain;
  const wasRunning = useRef(false);
  useEffect(() => {
    if (wasRunning.current && !running) {
      setEnded(new Date());
      refresh.current();
    }
    wasRunning.current = running;
  }, [running]);

  // The ways out of an update that did not finish: here on the page, and in the window of the change that failed.
  const goesBackTo = last ? (last.kind === "update" ? last.from : last.to) : "";
  const ways =
    mayOperate && unfinished && last && last.kind !== "install" ? (
      <div className={s.actions}>
        {stack.can_update ? (
          <Button tone="main" disabled={held} onClick={() => setOpen({ what: "update" })}>
            Update again…
          </Button>
        ) : null}
        <Button disabled={held} onClick={() => setOpen({ what: "rollback", last })}>
          Go back to {goesBackTo}…
        </Button>
      </div>
    ) : null;
  // After an update that worked, going back is one of the things that can be done next.
  const back =
    mayOperate && last?.kind === "update" && last.ending === "succeeded" && stack.can_update
      ? last
      : null;

  return (
    <div className={s.stack}>
      {firstProblem && firstBuild ? (
        <Callout tone="bad" title="The first version did not start" role="alert">
          <div className={s.said}>
            <p className={s.why}>
              <Sentence>{mayOperate ? firstParagraph(firstProblem) : HIDDEN}</Sentence>
            </p>
            {retryFirstBuild ? null : <p>An owner can build a new version under Code.</p>}
            {mayOperate ? (
              <div className={s.actions}>
                {retryFirstBuild}
                <Button onClick={() => setOpen({ what: "job", only: firstBuild.id })}>
                  See the output
                </Button>
                {/* Why an app stops by itself is mostly in what it wrote, and not in what Orcargo did. */}
                {crashed ? (
                  <Button onClick={() => setOpen({ what: "log", name: crashed })}>
                    See the log of the app
                  </Button>
                ) : null}
              </div>
            ) : null}
          </div>
        </Callout>
      ) : null}
      {!firstProblem && unfinished && !running && last ? (
        <section className={s.trouble} role="alert">
          <h2 className={s.troubleTitle}>
            <IconAlertTriangle size={18} stroke={1.8} aria-hidden />
            The {last.kind === "install" ? "first start" : last.kind} to {last.to} did not finish
          </h2>
          <Flow label="How far it came" stages={attemptStages(last)} />
          <p className={s.why}>
            <Sentence>{last.message || "It was interrupted."}</Sentence>
          </p>
          <p>
            {last.kind === "install" && stack.from_code
              ? "Fix the reported cause, then build a new version under “Code”, or run orcargo build on this machine."
              : last.kind === "install"
                ? "Fix the reported cause, then retry the first deployment from the workspace or run install again on the stack host."
                : mayOperate
                  ? "Review the failure before updating again or going back."
                  : "An operator can review the recovery options."}
          </p>
          {ways}
        </section>
      ) : null}
      <section className={s.now} aria-label="How it is now">
        <div className={s.nowTop}>
          <p className={s.summary} role="status">
            {old || waiting ? (
              <State>Out of date</State>
            ) : report && !firstBuilding ? (
              <Mark outcome={standing(report)} />
            ) : null}
            <strong>
              {firstBuilding
                ? "Building its first version"
                : report && !waiting
                  ? summary(report)
                  : "Checking the stack…"}
            </strong>
          </p>
          <p className={s.facts}>
            {stack.version ? (
              <span>
                Version <strong>{stack.version}</strong>
              </span>
            ) : null}
            {!firstBuilding &&
            report &&
            !old &&
            !waiting &&
            standing(report) !== "runs" &&
            runningOf(report) ? (
              <span>{runningOf(report)}</span>
            ) : null}
            {status.seen ? <LastChecked at={status.seen.at} /> : null}
          </p>
          {addresses.length > 0 ? (
            <ul className={s.addresses} aria-label="Addresses">
              {addresses.map((one) => (
                <li key={one.name}>
                  <AddressLink one={one} />
                </li>
              ))}
            </ul>
          ) : null}
        </div>
        <div className={s.nowActs}>
          <div className={s.actions}>
            {/* An unfinished update offers its own ways out above, and no second one here. */}
            {mayOperate && stack.can_update && !ways && !firstBuilding && !firstProblem ? (
              <Button tone="main" disabled={held} onClick={() => setOpen({ what: "update" })}>
                Update…
              </Button>
            ) : null}
            {mayOperate ? (
              <>
                <Button onClick={() => setOpen({ what: "check" })}>Check</Button>
                <Button
                  onClick={() => void begin({ do: "start_all" })}
                  disabled={!mayStart}
                  aria-describedby={WHY}
                >
                  Start all
                </Button>
              </>
            ) : null}
            <Button tone="quiet" onClick={lookAgain} disabled={status.looking}>
              {status.looking ? "Refreshing…" : "Refresh"}
            </Button>
            {mayOperate ? (
              <span className={s.apart}>
                {back ? (
                  <Button disabled={held} onClick={() => setOpen({ what: "rollback", last: back })}>
                    Go back to {back.from}…
                  </Button>
                ) : null}
                <Button
                  tone="risk"
                  disabled={held}
                  onClick={() =>
                    setOpen({
                      what: "sure",
                      order: { do: "stop_all" },
                      title: `Stop all of ${stack.name}, ${stack.environment}?`,
                      text: "Nobody can use it until you start it again. The containers and their data stay.",
                      yes: "Stop all",
                    })
                  }
                >
                  Stop all
                </Button>
              </span>
            ) : null}
          </div>
          <p id={WHY} className={s.hint}>
            {why ??
              "Check tests the machine and the application and shows a report. Refresh reads this page again."}
          </p>
        </div>
      </section>

      {running && open?.what !== "job" ? (
        <Callout
          title={firstBuilding ? undefined : `${job.seen?.value.title ?? "A change"} is running`}
          action={
            mayOperate ? (
              <Button tone="main" onClick={() => setOpen({ what: "job", only: begun })}>
                Show progress
              </Button>
            ) : undefined
          }
        >
          {firstBuilding && !job.seen?.value.question
            ? "The app starts automatically when the build is done, and you can leave this page."
            : job.seen?.value.question
              ? "It waits for your answer."
              : "It keeps running if you leave this page."}
        </Callout>
      ) : null}
      {old ? (
        <Callout tone="bad" title="This may be out of date" role="alert">
          {status.problem ?? job.problem}
        </Callout>
      ) : null}
      {problem ? (
        <Callout tone="bad" title="Nothing was started" role="alert">
          {problem}
        </Callout>
      ) : null}

      <div className={s.body} data-old={old || waiting || undefined}>
        {services.length > 0 ? (
          <Card title="Services" flush>
            <ul className={s.rows}>
              {servicesForCard(services, mayOperate).map((one) => (
                <ServiceRow
                  key={`${one.service}/${one.container}`}
                  one={one}
                  usage={
                    usage.problem
                      ? undefined
                      : usage.seen?.value.find((u) => u.name === one.container)
                  }
                  notYet={notYet}
                  mayStart={mayStart}
                  mayStop={!held}
                  mayOperate={mayOperate}
                  onLog={() => setOpen({ what: "log", name: one.container })}
                  onAct={(what) => {
                    const name = one.container || one.service;
                    const order: Order = { do: what, name };
                    if (what === "start") return void begin(order);
                    setOpen({
                      what: "sure",
                      order,
                      title: `${what === "stop" ? "Stop" : "Restart"} ${name}?`,
                      text:
                        what === "stop"
                          ? "What depends on it may stop working until you start it again."
                          : "Orcargo waits for the service to come back and checks its health if a check is set.",
                      yes: what === "stop" ? "Stop" : "Restart",
                    });
                  }}
                />
              ))}
            </ul>
          </Card>
        ) : null}
        {report ? (
          <Card title="Machine and application" flush>
            {/* The notice above already says why the last update did not finish. */}
            <Findings
              report={report}
              told={unfinished && !running ? "last update" : undefined}
              diskAt={diskAt}
              notYet={notYet}
            />
          </Card>
        ) : null}
        {mayOperate && stack.versions && history.seen ? (
          <EarlierVersions
            number={number}
            stack={stack}
            changed={[
              stack.version,
              last?.finished,
              history.seen.value.last_backup?.finished,
              history.seen.value.last_restore?.finished,
            ].join()}
            mayRestore={mayRestore}
            running={running}
            held={held}
            onOrder={orderHere}
          />
        ) : null}
        <BackupCard
          stack={stack}
          last={history.seen ? (history.seen.value.last_backup ?? null) : undefined}
          mayOperate={mayOperate}
          held={held}
          onAsk={() => setOpen({ what: "backup" })}
        />
        {mayOperate && history.seen ? (
          <RestorePoints
            number={number}
            stack={stack}
            last={history.seen.value.last_restore ?? null}
            changed={[
              stack.version,
              last?.finished,
              history.seen.value.last_backup?.finished,
              history.seen.value.last_restore?.finished,
            ].join()}
            mayRestore={mayRestore}
            running={running}
            held={held}
            onOrder={orderHere}
          />
        ) : null}
        {afterBackup}
        <Card title={stack.managed ? "Versions and activity" : "Activity"} flush>
          {activity.problem ? <p className={s.empty}>{activity.problem}</p> : null}
          {history.problem ? <p className={s.empty}>{history.problem}</p> : null}
          {changes.length > 0 ? (
            <ChangeList
              changes={changes}
              told={unfinished && !running ? last?.started : undefined}
              onOutput={mayOperate ? (job) => setOpen({ what: "job", only: job }) : undefined}
            />
          ) : activity.seen && history.seen ? (
            <p className={s.empty}>Nothing has been done yet.</p>
          ) : null}
          {moreProblem ? (
            <p className={s.empty} role="alert">
              {moreProblem}
            </p>
          ) : null}
          {more ? (
            <div className={s.note}>
              <div className={s.actions}>
                <Button onClick={() => void loadMore()} disabled={loadingMore}>
                  {loadingMore ? "Loading…" : "Show older changes"}
                </Button>
              </div>
            </div>
          ) : null}
          {stack.can_update ? null : stack.managed ? (
            <p className={s.empty}>
              This app stays at the image it was made with, so no update is offered. That is so for
              an image named by its digest, and for an app made by an earlier version of Orcargo. To
              move to another version, make a new app from the image you want.
            </p>
          ) : (
            <p className={s.empty}>
              Updates are not set up for this environment. Add `update` and `version_setting` to
              orcargo.yaml.
            </p>
          )}
        </Card>
      </div>

      {open?.what === "job" ? (
        <JobWindow
          key={open.only}
          stack={number}
          environment={stack.environment}
          only={open.only}
          buildAddresses={buildAddresses}
          next={
            ways && !running ? (
              <>
                <p>
                  The {last?.kind} to {last?.to} is not finished, and until it is nothing can be
                  started by hand.{" "}
                  {last?.before === null
                    ? "The database was not reached."
                    : "The database may have changed, so Orcargo did not go back by itself."}{" "}
                  Choose what happens next:
                </p>
                {ways}
              </>
            ) : null
          }
          onClose={() => {
            setOpen(null);
            onChangeClosed?.();
          }}
          onEnd={() => {
            // Reading an old one changes nothing.
            if (open.only !== undefined) return;
            setEnded(new Date());
            lookAgain();
          }}
        />
      ) : open?.what === "log" ? (
        <LogWindow stack={number} name={open.name} onClose={() => setOpen(null)} />
      ) : open?.what === "check" ? (
        <CheckWindow number={number} onClose={() => setOpen(null)} />
      ) : open?.what === "update" ? (
        <UpdateWindow
          stack={stack}
          before={versionsOf(attempts, stack.version)}
          onClose={() => setOpen(null)}
          onOrder={begin}
        />
      ) : open?.what === "backup" ? (
        <ActWindow
          title={`Back up ${stack.managed ? stack.name : `${stack.name}, ${stack.environment}`} now?`}
          yes="Back up now"
          onClose={() => setOpen(null)}
          work={() => orderHere({ do: "backup" })}
        >
          {stack.backup_stops_app ? (
            <p>
              <strong>The app stops while the backup is made.</strong> Nobody can use it for that
              time. It starts again afterwards if it was running.
            </p>
          ) : (
            <p>
              Orcargo runs the backup command that is written for this stack.{" "}
              <strong>Whether the app stops meanwhile is not known here:</strong> that command
              decides it, and Orcargo did not write it.
            </p>
          )}
          <p className={s.quiet}>
            The next window shows when it runs and when a backup was made. What the command prints
            is not shown or kept.
          </p>
        </ActWindow>
      ) : open?.what === "rollback" ? (
        <RollbackWindow
          stack={stack}
          mayRestore={mayRestore}
          last={open.last}
          onClose={() => setOpen(null)}
          onOrder={begin}
        />
      ) : open?.what === "sure" ? (
        <Window
          title={open.title}
          onClose={() => setOpen(null)}
          footer={
            <Button tone="danger" onClick={() => void begin(open.order)}>
              {open.yes}
            </Button>
          }
        >
          <p>{open.text}</p>
        </Window>
      ) : null}
    </div>
  );
}

/**
 * The backup of a stack: what is written down about the last one, and the button that makes one now. Nothing
 * here says that a stack has no backup, only what Orcargo itself made and wrote down.
 */
function BackupCard({
  stack,
  last,
  mayOperate,
  held,
  onAsk,
}: {
  stack: Stack;
  /** Undefined while the history was not read yet. */
  last: Backup | null | undefined;
  mayOperate: boolean;
  held: boolean;
  onAsk: () => void;
}) {
  const took = last ? Math.max(0, last.finished - last.started) : 0;
  return (
    <Card title="Backup">
      <div className={s.form}>
        {last ? (
          <p>
            <strong>
              Last backup made here: <When at={last.finished} />.
            </strong>{" "}
            <span className={s.quiet}>
              {last.by ? `Asked for by ${byWhom(last.by)}. ` : ""}
              It took{" "}
              {took < 1
                ? "less than a second"
                : took < 90
                  ? `${took} s`
                  : `${Math.round(took / 60)} min`}
              .
            </span>
          </p>
        ) : last === null && stack.can_backup ? (
          <p>
            <strong>No backup is written down here.</strong>{" "}
            <span className={s.quiet}>
              That does not mean there is none: a backup made by an update, or by a timer of the
              machine, is not written down here.
            </span>
          </p>
        ) : null}
        {stack.can_backup ? (
          <>
            <p className={s.quiet}>
              Listed are backups made with this button, by a schedule of Orcargo, with{" "}
              <code>orcargo backup</code>, before a database is put back, or when an app is removed.
              The line “backup” under “Machine and application” asks the stack itself how old its
              newest backup is.
            </p>
            {mayOperate ? (
              <div className={s.actions}>
                <Button disabled={held} onClick={onAsk}>
                  Back up now…
                </Button>
              </div>
            ) : (
              <p className={s.quiet}>An operator can start a backup.</p>
            )}
          </>
        ) : (
          <>
            <p>
              <strong>Orcargo cannot back up this {stack.managed ? "app" : "stack"}.</strong>{" "}
              {stack.managed ? (
                "It has no backup command for it: it does not know where the app keeps its data. Back up that data yourself."
              ) : (
                <>
                  Its orcargo.yaml names no backup command (<code>backup.command</code>), so there
                  is no “Back up now” here.
                </>
              )}
            </p>
            {last === null ? (
              <p className={s.quiet}>
                A backup made another way, such as by a timer of the machine, is not listed here.
              </p>
            ) : null}
          </>
        )}
      </div>
    </Card>
  );
}

function ServiceRow({
  one,
  usage,
  notYet,
  mayStart,
  mayStop,
  mayOperate,
  onLog,
  onAct,
}: {
  one: Service;
  usage: { cpu: string; memory: string } | undefined;
  /** The app is being built for the first time, or that ended and nothing looked since. */
  notYet: boolean;
  mayStart: boolean;
  mayStop: boolean;
  mayOperate: boolean;
  onLog: () => void;
  onAct: (what: "start" | "stop" | "restart") => void;
}) {
  const name = one.container || one.service;
  // A container that restarts again and again must be possible to stop.
  const up = one.state === "running" || one.state === "restarting";
  return (
    <li className={s.row}>
      <span className={s.mark}>
        {notYet ? (
          <State>{one.container ? "First version starting" : "Waiting for the build"}</State>
        ) : (
          <Mark outcome={standingOf(one)} />
        )}
      </span>
      <span className={s.what}>
        <span className={s.name}>
          {one.service}
          {one.container ? <span className={s.container}> {one.container}</span> : null}
        </span>
        <span className={s.quiet}>
          {[
            one.version,
            one.state,
            one.health === "no check" ? "no health check" : one.health,
            one.since,
          ]
            .filter((w) => w && w !== "-")
            .join(" · ")}
        </span>
        {usage ? (
          <span className={s.quiet}>
            {usage.cpu} of one core · {usage.memory}
          </span>
        ) : null}
      </span>
      <span className={s.actions}>
        {up
          ? one.ports?.map((port) => (
              <a
                key={port}
                className={s.link}
                href={`http://localhost:${port}`}
                target="_blank"
                rel="noreferrer"
              >
                :{port}
                <IconExternalLink size={14} stroke={1.8} aria-hidden />
              </a>
            ))
          : null}
        {one.container && mayOperate ? (
          <Button aria-label={`Log of ${name}`} onClick={onLog}>
            Log
          </Button>
        ) : null}
        {!mayOperate ? null : up ? (
          <>
            <Button
              aria-label={`Restart ${name}`}
              disabled={!mayStart}
              aria-describedby={mayStart ? undefined : WHY}
              onClick={() => onAct("restart")}
            >
              Restart
            </Button>
            <Button
              tone="risk"
              aria-label={`Stop ${name}`}
              disabled={!mayStop}
              onClick={() => onAct("stop")}
            >
              Stop
            </Button>
          </>
        ) : (
          <Button
            aria-label={`Start ${name}`}
            disabled={!mayStart}
            aria-describedby={mayStart ? undefined : WHY}
            onClick={() => onAct("start")}
          >
            Start
          </Button>
        )}
      </span>
      <WhyNot why={one.why} />
    </li>
  );
}

function Findings({
  report,
  told,
  diskAt,
  notYet = false,
}: {
  report: Report;
  told?: string;
  diskAt?: string;
  notYet?: boolean;
}) {
  const say = hiddenOnce();
  return (
    <ul className={s.rows}>
      {report.findings
        .filter((one) => !notYet || one.label !== "application")
        .map((one) => (
          <li key={`${one.label}/${one.detail}`} className={s.row}>
            <span className={s.mark}>
              <Mark outcome={standingOf(one)} />
            </span>
            <span className={s.what}>
              <span className={s.name}>{one.label}</span>
              <span className={s.quiet}>
                {one.label === told ? "See the notice above." : <Detail one={one} say={say} />}
              </span>
              {one.label === "disk" && diskAt ? (
                <a className={s.alertLink} href={diskAt}>
                  What uses the disk
                </a>
              ) : null}
            </span>
          </li>
        ))}
    </ul>
  );
}

/** One thing that was done with the stack: a change of its version, or an order from a page. */
type Change = { at: number } & (
  | { attempt: Attempt; job: number | undefined }
  | { attempt?: undefined; order: JobHead }
);

/**
 * Both lists as one, newest first. An update that a page ordered is in both; it is shown once, as the change of
 * version, with the output of the order.
 */
/** The same change in two answers, also when it has ended in between. */
const keyOf = (one: Attempt) => `${one.started} ${one.kind} ${one.from} ${one.to}`;

/**
 * The changes of version that are shown: the newest ones, which are looked at again and again, and the older
 * ones that were asked for. What moves out of the newest ones while the older are shown stays among these.
 */
function useChanges(number: number, newest: History | undefined) {
  const [older, setOlder] = useState<History | null>(null);
  const [loadingMore, setLoading] = useState(false);
  const [moreProblem, setProblem] = useState<string | null>(null);

  useEffect(() => {
    if (!newest) return;
    setOlder((was) => {
      if (!was) return was;
      const known = new Set(was.attempts.map(keyOf));
      // Nothing in common: more happened than one answer holds, so the older ones are asked for anew.
      if (!newest.attempts.some((one) => known.has(keyOf(one)))) return null;
      return { next: was.next, attempts: merged(was.attempts, newest.attempts) };
    });
  }, [newest]);

  const attempts = older
    ? merged(older.attempts, newest?.attempts ?? [])
    : (newest?.attempts ?? []);
  const next = older ? older.next : newest?.next;
  const loadMore = async () => {
    if (next == null || !newest) return;
    setLoading(true);
    setProblem(null);
    try {
      const page = await api.history(number, next);
      setOlder({ next: page.next, attempts: merged(page.attempts, attempts) });
    } catch (error) {
      setProblem(problemOf(error));
    }
    setLoading(false);
  };
  return { attempts, more: next != null, loadingMore, moreProblem, loadMore };
}

/** Both, oldest first, each change once and as the later list has it. */
function merged(first: Attempt[], later: Attempt[]): Attempt[] {
  const all = new Map([...first, ...later].map((one) => [keyOf(one), one]));
  return [...all.values()].sort((a, b) => a.started - b.started);
}

/**
 * The two lists as one. While older changes of version are not read, the orders from before the oldest one that
 * is read wait for them: one of those may be the order of a change that is not read yet.
 */
function changesOf(attempts: Attempt[], jobs: JobHead[], more: boolean): Change[] {
  const orders = [...jobs];
  const changes: Change[] = attempts.map((attempt) => {
    const found = orders.findIndex(
      (job) =>
        job.by?.kind === attempt.by?.kind &&
        job.started <= attempt.started &&
        (job.finished === null || job.finished >= attempt.started),
    );
    const job = found < 0 ? undefined : orders.splice(found, 1)[0]?.id;
    return { at: attempt.started, attempt, job };
  });
  const from = more ? (attempts[0]?.started ?? 0) : 0;
  changes.push(
    ...orders.filter((one) => one.started >= from).map((order) => ({ at: order.started, order })),
  );
  return changes.sort((a, b) => b.at - a.at);
}

function orderEnding(one: JobHead) {
  if (one.running) return { word: "Running", tone: "accent" } as const;
  if (one.problem === null) return { word: "Worked", tone: "good" } as const;
  return { word: one.finished === null ? "Interrupted" : "Failed", tone: "crit" } as const;
}

function nameOf(one: Attempt): string {
  if (one.kind === "install") return `First start of ${one.to}`;
  if (one.kind === "update") return `Update from ${one.from} to ${one.to}`;
  return `Back from ${one.from} to ${one.to}`;
}

function ChangeList({
  changes,
  told,
  onOutput,
}: {
  changes: Change[];
  /** When the change started whose reason is already said above. */
  told: number | undefined;
  onOutput?: (job: number) => void;
}) {
  const say = hiddenOnce();
  return (
    <ul className={`${s.rows} ${s.timeline}`}>
      {changes.map((change) => {
        const { word, tone } = change.attempt
          ? attemptEnding(change.attempt)
          : orderEnding(change.order);
        const title = change.attempt ? nameOf(change.attempt) : change.order.title;
        const by = change.attempt ? change.attempt.by : change.order.by;
        const job = change.attempt ? change.job : change.order.id;
        const why =
          change.attempt && change.at !== told
            ? change.attempt.proven === false
              ? NOT_VERIFIED
              : say(change.attempt.message, tone !== "good")
            : null;
        return (
          <li key={`${change.at}-${title}`} className={s.row} data-tone={tone}>
            <span className={s.mark}>
              <State tone={tone}>{word}</State>
            </span>
            <span className={s.what}>
              <span className={s.name}>{title}</span>
              <span className={s.quiet}>
                {by ? `${who(by)} · ` : ""}
                <When at={change.at} />
              </span>
              {why ? (
                <span className={s.quiet}>
                  <Sentence>{why}</Sentence>
                </span>
              ) : null}
            </span>
            {onOutput && job !== undefined ? (
              <span className={s.actions}>
                <Button
                  aria-label={`Output of ${title}, ${moment(change.at)}`}
                  onClick={() => onOutput(job)}
                >
                  Output
                </Button>
              </span>
            ) : null}
          </li>
        );
      })}
    </ul>
  );
}

function CheckWindow({ number, onClose }: { number: number; onClose: () => void }) {
  const { seen, problem, looking, again } = useLook(() => api.check(number), null);
  return (
    <Window
      title="Is this machine ready for the stack?"
      onClose={onClose}
      footer={
        <Button onClick={again} disabled={looking}>
          {looking ? "Checking…" : "Check again"}
        </Button>
      }
    >
      {problem ? (
        <Callout tone="bad" title="It could not be checked" role="alert">
          {problem}
        </Callout>
      ) : null}
      {seen && !problem ? (
        <>
          <p className={s.summary}>
            <Mark outcome={seen.value.outcome} />
            <strong>{summary(seen.value)}</strong>
          </p>
          <Findings report={seen.value} />
        </>
      ) : problem ? null : (
        <p className={s.quiet}>Checking…</p>
      )}
    </Window>
  );
}

/** What an update goes through, for who is about to start one. */
const AHEAD: Stage[] = [
  { name: "Check", state: "waiting", word: "Is the machine ready? If not, nothing is changed." },
  {
    name: "Steps",
    state: "waiting",
    word: "The update steps written for this stack run. If one fails before the database can change, the old version starts again by itself.",
  },
  { name: "Wait until healthy", state: "waiting", word: "The new version has to answer well." },
  { name: "New version runs", state: "waiting", word: "Then the update is done." },
];

/** The form of an image tag, as the program accepts it. */
const VERSION = "[A-Za-z0-9_][A-Za-z0-9_.\\-]{0,127}";

/** The versions the history names, newest use first, without the one in use. Nothing says which exist still. */
function versionsOf(attempts: Attempt[], now: string | null): string[] {
  const all = attempts.flatMap((one) => [one.to, one.from]).reverse();
  return [...new Set(all)].filter((one) => one && one !== now).slice(0, 6);
}

function UpdateWindow({
  stack,
  before,
  onClose,
  onOrder,
}: {
  stack: Stack;
  /** Versions this stack was at before, to choose from beside typing. */
  before: string[];
  onClose: () => void;
  onOrder: (order: Order) => Promise<void>;
}) {
  const [version, setVersion] = useState("");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    void onOrder({ do: "update", version: version.trim() });
  };
  return (
    <Window
      title={`Update ${stack.name}, ${stack.environment}`}
      onClose={onClose}
      footer={
        <button type="submit" form="update" className={s.button} data-tone="main">
          Update
        </button>
      }
    >
      <form id="update" onSubmit={submit} className={s.form}>
        <label className={s.field}>
          <span>To version</span>
          <input
            data-first
            value={version}
            onChange={(event) => setVersion(event.target.value)}
            required
            pattern={VERSION}
            title="Letters, digits, dots, dashes and underscores"
            autoComplete="off"
            spellCheck={false}
          />
        </label>
        <p className={s.quiet}>
          {stack.version
            ? `The stack is at ${stack.version} now. Write the new version the way this one is written.`
            : "Write the version as its image names it, for example 1.4.0."}
        </p>
        {before.length > 0 ? (
          <fieldset className={s.choices}>
            <legend>Versions this stack was at before</legend>
            {before.map((one) => (
              <Button key={one} aria-pressed={version === one} onClick={() => setVersion(one)}>
                {one}
              </Button>
            ))}
            <p className={s.quiet}>
              They come from the history of this stack. The page does not know which versions exist
              now, or which is the newest.
            </p>
          </fieldset>
        ) : null}
        <Flow label="What an update does" stages={AHEAD} upright />
        <p>
          The stack may stop meanwhile. Whether the steps make a backup or change the database
          depends on the stack: the page does not know.{" "}
          {stack.can_backup
            ? "A backup command is set, but that alone does not mean this update runs it."
            : "No backup command is set for this stack in Orcargo."}
        </p>
      </form>
    </Window>
  );
}

function RollbackWindow({
  stack,
  mayRestore,
  last,
  onClose,
  onOrder,
}: {
  stack: Stack;
  mayRestore: boolean;
  last: Attempt;
  onClose: () => void;
  onOrder: (order: Order) => Promise<void>;
}) {
  // An unfinished rollback goes on to where it was going.
  const to = last.kind === "rollback" ? last.to : last.from;
  const [without, setWithout] = useState(false);
  const go = (database: "keep" | null) => void onOrder({ do: "rollback", database });
  const restore = () =>
    void onOrder({
      do: "rollback",
      database: "restore",
      ...(without ? { without_backup: true as const } : {}),
    });
  const offered = stack.can_restore && mayRestore;
  return (
    <Window title={`Go back to ${to}`} onClose={onClose}>
      {last.before === null ? (
        <>
          <p>The update never reached the database, so only the version changes.</p>
          <Button tone="danger" onClick={() => go(null)}>
            Go back to {to}
          </Button>
        </>
      ) : (
        <>
          <p>
            Going back changes the program, not the data. The update may have changed the database,
            so choose what happens to it.
          </p>
          <div className={s.choice}>
            <strong>Keep the database as it is now</strong>
            <p>Nothing is lost. Choose this only if {to} can work with the changed database.</p>
            <Button onClick={() => go("keep")}>Go back, keep the data</Button>
          </div>
          <div className={s.choice}>
            <strong>
              Put the database back to <When at={last.before} />
            </strong>
            <p>
              {!stack.can_restore
                ? "Not possible here: orcargo.yaml has no `rollback.restore_database` steps."
                : !mayRestore
                  ? "Only an owner can do this, because everything written since then is lost."
                  : stack.can_backup
                    ? "Orcargo makes a backup first, and changes nothing if that fails. Then everything written since then is lost. Orcargo asks once more."
                    : "Orcargo cannot make a backup first, as no backup command is set. Everything written since then is lost for good. Orcargo asks once more."}
            </p>
            {offered ? (
              <label className={s.check}>
                <input
                  type="checkbox"
                  checked={without}
                  onChange={(event) => setWithout(event.target.checked)}
                />
                <span>
                  {stack.can_backup
                    ? "Go without the backup, because it cannot be made."
                    : "I know that no backup is made first."}
                </span>
              </label>
            ) : null}
            <Button
              tone="danger"
              disabled={!offered || !(stack.can_backup || without)}
              onClick={restore}
            >
              {offered && stack.can_backup && !without
                ? "Back up, then go back"
                : "Go back, lose what is newer"}
            </Button>
          </div>
        </>
      )}
    </Window>
  );
}
