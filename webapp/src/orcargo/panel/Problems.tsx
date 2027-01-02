import { Callout } from "@/components/page/Callout";
import { Card } from "@/components/page/Card";
import s from "../page.module.css";
import { Button, moment, PageHead, Sentence, State, When } from "../parts";
import { faultOf, hiddenOnce } from "../report";
import type { Look } from "../useLook";
import type { Me, Watch } from "./types";

const WATCH = {
  on: "Watched.",
  behind: "Watching is behind: what is shown here may be out of date.",
  paused: "A change is running: alerts wait until it ends.",
  off: "Nobody watches it now, so nothing is known.",
  unset: "Not watched: its orcargo.yaml has no `watch` part.",
};

/** The word for a stack. Only one that was looked at in time and has no problem is well. */
function state(one: Watch): { word: string; tone: "good" | "warn" | "crit" | "neutral" } {
  if (one.problems.length > 0) return { word: "Fix this", tone: "crit" };
  if (one.watch === "behind") return { word: "Out of date", tone: "warn" };
  if (one.watch === "on" && one.looked !== null) return { word: "No problem", tone: "good" };
  if (one.watch === "unset") return { word: "Not watched", tone: "neutral" };
  return { word: "Not known", tone: "neutral" };
}

/** What the alerts see now. */
export function Problems({ me, look }: { me: Me; look: Look<Watch[]> }) {
  const all = look.seen?.value;
  const owner = me.role === "owner";
  // Watched, and no alert is sent: a problem here is seen only by who opens this screen.
  const untold = (all ?? []).filter((one) => one.watch !== "unset" && one.told === false);
  return (
    <>
      <PageHead
        title="Problems"
        lead="What the alerts see now, stack by stack. Only a stack that is watched can show a problem here."
        actions={
          <Button onClick={look.again} disabled={look.looking}>
            {look.looking ? "Refreshing…" : "Refresh"}
          </Button>
        }
      />
      {look.problem ? (
        <Callout tone="bad" title="This may be out of date" role="alert">
          {look.problem}
        </Callout>
      ) : null}
      {untold.length > 0 ? (
        <Callout
          tone="warn"
          title={
            untold.length === 1
              ? `Nobody is told about problems of ${untold[0]?.name}`
              : `Nobody is told about problems of ${untold.length} stacks`
          }
          role="status"
          action={
            owner ? (
              <a className={s.link} href="#/settings">
                Set up alerts
              </a>
            ) : undefined
          }
        >
          {untold.length === 1 ? "It is" : "They are"} watched, but no alert is sent, so a problem
          shows only on this screen.{" "}
          {owner
            ? "For apps made in this panel, set up alerts in Settings."
            : "For apps made in this panel, an owner can set up alerts in Settings."}
        </Callout>
      ) : null}
      {all?.length === 0 ? (
        <Card title="Nothing to watch">
          <p>There are no stacks to watch.</p>
        </Card>
      ) : null}
      {/* What has a problem comes first; the others keep the order of the list. */}
      {[...(all ?? [])]
        .sort((a, b) => Number(b.problems.length > 0) - Number(a.problems.length > 0))
        .map((one) => {
          const { word, tone } = state(one);
          const say = hiddenOnce();
          const kept = say(one.why, one.watch !== "on");
          const why = kept && faultOf(kept).short;
          return (
            <Card
              key={one.number}
              flush
              aria-label={`${one.name} ${one.environment}`}
              title={
                <a className={s.stackLink} href={`#/stacks/${one.number}`}>
                  {one.name} <span className={s.quiet}>{one.environment}</span>
                </a>
              }
              actions={
                <State tone={look.problem ? "neutral" : tone}>
                  {look.problem ? "Out of date" : word}
                </State>
              }
            >
              <div className={s.note}>
                <p>
                  {WATCH[one.watch]}
                  {one.watch === "unset" || one.told === undefined ? null : one.told ? (
                    " An alert is sent when a problem starts and when it is over."
                  ) : (
                    <strong> Nobody is told when it has a problem.</strong>
                  )}
                </p>
                {why ? <p className={`${s.quiet} ${s.why}`}>{why}</p> : null}
                {one.watch !== "unset" ? (
                  <p className={s.quiet}>
                    {one.looked === null
                      ? "Never checked."
                      : `Last checked: ${moment(one.looked)}.`}
                    {one.waiting > 0
                      ? ` ${one.waiting} ${one.waiting === 1 ? "message waits" : "messages wait"} to be sent.`
                      : ""}
                  </p>
                ) : null}
              </div>
              {one.problems.length > 0 ? (
                <ul className={s.rows}>
                  {one.problems.map((problem) => (
                    <li key={problem.label} className={s.row}>
                      <span className={s.what}>
                        <span className={s.name}>{problem.label}</span>
                        <span className={s.quiet}>
                          <Sentence>{say(problem.detail, true) ?? ""}</Sentence>
                        </span>
                        <span className={s.quiet}>
                          Since <When at={problem.since} />
                        </span>
                        {problem.label === "disk" ? (
                          <a className={s.alertLink} href="#/disk">
                            What uses the disk
                          </a>
                        ) : null}
                      </span>
                    </li>
                  ))}
                </ul>
              ) : null}
            </Card>
          );
        })}
      {!all && !look.problem ? (
        <p className={s.quiet} role="status">
          One moment…
        </p>
      ) : null}
    </>
  );
}
