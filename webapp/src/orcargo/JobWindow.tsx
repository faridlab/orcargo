import type { ReactNode } from "react";
import { Callout } from "@/components/page/Callout";
import { buildVersion, stagesOf, wentBack } from "./flow";
import s from "./page.module.css";
import { AddressLink } from "./panel/AddressLinks";
import { go } from "./panel/route";
import { type Address, href } from "./panel/states";
import { Button, Flow, Lines, Sentence, Window } from "./parts";
import { JOB_EVERY, type JobOf, useJob } from "./useJob";

export { JOB_EVERY };

/**
 * What a change does, while it does it. Closing the window does not stop the change, and stopping Orcargo
 * does not either: it is a program of its own.
 */
export function JobWindow({
  stack,
  remote,
  environment,
  only,
  onClose,
  next,
  buildAddresses,
  onEnd,
}: JobOf & {
  /** Names the folder of the stack that holds the whole output. */
  environment: string;
  /** A change from before; the last one when left out. */
  only?: number;
  /** What can be done after it failed, as buttons; the page of the stack offers the same. */
  next?: ReactNode;
  /** The app's addresses when an owner can manage them and the list is known. */
  buildAddresses?: Address[];
  onClose: () => void;
  onEnd: () => void;
}) {
  const { job, lines, missing, problem, question, reply } = useJob({
    ...(stack === undefined ? { remote } : { stack }),
    only,
    onEnd,
  });

  const stages = job
    ? stagesOf(
        { title: job.title, running: job.running, problem: job.problem, asks: question !== null },
        lines,
        missing,
      )
    : null;
  const back = job?.problem ? wentBack(job.problem) : null;
  const built =
    job && job.finished !== null && !job.running && job.problem === null
      ? buildVersion(job.title)
      : undefined;
  const address = built ? buildAddresses?.find((one) => href(one)) : undefined;
  const builtAt = built ? lines.indexOf(`Version ${built} is built.`) : -1;
  const waited = built
    ? lines.findIndex(
        (line, index) =>
          index > builtAt && line.startsWith(`Waiting until ${built} is healthy, at most `),
      )
    : -1;
  const onlyRuns =
    built &&
    waited >= 0 &&
    stages?.at(-1)?.state === "done" &&
    lines
      .slice(waited + 1)
      .some((line) =>
        line.trimStart().startsWith(`NOT verified that ${built} works, only that it runs: `),
      );

  return (
    <Window
      title={job?.title ?? (remote ? "Preparing deployment…" : "Starting…")}
      wide
      onClose={onClose}
      footer={
        question ? (
          <>
            <p className={s.question}>
              <Sentence>{question.text}</Sentence>
            </p>
            <Button onClick={() => void reply(false)}>No</Button>
            <Button tone="danger" onClick={() => void reply(true)}>
              {remote ? `Deploy to ${remote}` : "Yes, go on"}
            </Button>
          </>
        ) : null
      }
    >
      {stages ? (
        <Flow label="How far it is" stages={stages} live={job?.running && !question} />
      ) : null}
      {missing > 0 && job ? (
        <p className={s.quiet}>
          The first {missing.toLocaleString("en")} {missing === 1 ? "line is" : "lines are"} not
          shown here. The whole output is in {remote ? "this workspace" : "the folder of the stack"}
          :{" "}
          <code>
            .orcargo/{environment}/jobs/{job.id}.jsonl
          </code>
        </p>
      ) : null}
      <Lines label="What it does">
        <pre className={s.output}>{lines.join("\n").trim()}</pre>
        {job?.running && !question ? <p className={s.quiet}>Working…</p> : null}
      </Lines>
      {problem ? (
        <Callout tone="bad" title="No news from the change" role="alert">
          {problem} The change itself may still run.
        </Callout>
      ) : null}
      {job && !job.running ? (
        job.problem ? (
          <Callout tone="bad" title="It did not work" role="alert">
            <div className={s.said}>
              <p className={s.why}>
                <Sentence>{firstParagraph(job.problem)}</Sentence>
              </p>
              {back ? (
                <p>
                  <Sentence>{back}</Sentence>
                </p>
              ) : null}
              {next}
              {next || job.problem.includes("\n\n") ? (
                <details className={s.more}>
                  <summary>Technical details</summary>
                  <pre className={s.output}>{job.problem}</pre>
                </details>
              ) : null}
            </div>
          </Callout>
        ) : (
          <Callout
            title={built ? `${built} runs.` : "Done"}
            role="status"
            action={
              built && buildAddresses ? (
                address ? (
                  <AddressLink one={address}>Open the app</AddressLink>
                ) : (
                  <Button tone="main" onClick={() => go("addresses")}>
                    Give it an address
                  </Button>
                )
              ) : undefined
            }
          >
            {onlyRuns ? (
              <p className={s.quiet}>
                Only running was verified. An owner can set a health page under Code.
              </p>
            ) : null}
          </Callout>
        )
      ) : null}
    </Window>
  );
}

export const firstParagraph = (problem: string) => problem.split("\n\n")[0] ?? "";
