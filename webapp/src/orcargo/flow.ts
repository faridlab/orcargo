import type { Attempt } from "./api";
import { local, moment } from "./parts";

/**
 * Where one stage of a process stands. `waiting` was not reached; `unknown` cannot be told from what the page
 * has, and is never drawn as done. `caution` was passed, and left something that needs care.
 */
export type StageState = "done" | "caution" | "current" | "failed" | "waiting" | "unknown";

export interface Stage {
  name: string;
  state: StageState;
  /** The state in words, when the usual word says too little. */
  word?: string;
  /** One line about it in plain words: which step runs, a time, a limit. */
  note?: string;
  /** The exact technical thing the note is about, such as the command of a step. */
  detail?: string;
}

/** What a change that the page follows is known by. */
export interface Followed {
  title: string;
  running: boolean;
  problem: string | null;
  /** It waits for an answer of the person. */
  asks: boolean;
}

const STARTS = /: (?:from \S+ to|back from \S+ to) \S+\.$/;
const BUILD_STARTS = /^[^#>\s].*, .+: (first start of|from \S+ to) (\S+)\.$/;
const STEP = /^> (.+)$/;
const HEALTH = /^Waiting until (\S+) is healthy, at most (.+)\.$/;
const BACK = /^(?:The database was not changed|It goes back by itself)\. Starting (\S+) again\.$/;
const RUNS = /^(\S+) runs\.$/;

/**
 * The stages of a build, update or going back, read from what the change printed: only what Orcargo itself says
 * (the check passed, a step began, it waits for health, the version runs). Another change, such as a restart,
 * has no stages. `missing` is how many lines before the first one are not here; then what cannot be told is
 * `unknown`.
 */
export function stagesOf(job: Followed, lines: string[], missing: number): Stage[] | null {
  if (job.title === "Back up") return backupStages(job, lines, missing);
  const version = buildVersion(job.title);
  if (version) return buildStages(job, version, lines, missing);
  if (!job.title.startsWith("Update to ") && !job.title.startsWith("Go back")) return null;
  return startStages(
    job,
    lines.flatMap((line) => line.split("\n")),
    missing,
  );
}

/** The version a build job was asked to make. */
export const buildVersion = (title: string) => /^Build (\S+)$/.exec(title)?.[1];

const FETCHING = /^Fetching (.+)\.$/;
const COMMIT = /^Commit (?:[\da-f]{40}|[\da-f]{64})$/i;
const COPIED = /^Building version (\S+)\. Files that go along: ([\d,]+), .+\.$/;
const MEMORY = /^It gets at most .+ of memory and 30 minutes\.$/;
const FOUND = /^No Dockerfile: Orcargo builds this with Railpack \S+\. Found: (.+)\.$/;
const START_OR_UPDATE = "Start or update";
const WAIT_FOR_HEALTH = "Wait until healthy";
const NEW_VERSION_RUNS = "New version runs";

function buildStart(line: string, version: string) {
  const heading = BUILD_STARTS.exec(line);
  if (heading?.[2] !== version) return undefined;
  return heading[1] === "first start of" ? "Start" : "Update";
}

function buildStages(job: Followed, version: string, lines: string[], missing: number): Stage[] {
  const all = lines.flatMap((line) => line.split("\n").map((part) => part.trimEnd()));
  const built = all.indexOf(`Version ${version} is built.`);
  let source: string | undefined;
  let found: string | undefined;
  let getting = false;
  let building = false;
  for (const line of all.slice(0, built < 0 ? undefined : built)) {
    const fetching = FETCHING.exec(line);
    const copied = COPIED.exec(line);
    const railpack = FOUND.exec(line);
    if (fetching || COMMIT.test(line)) getting = true;
    if (fetching && !building) source = fetching[1];
    if (copied?.[1] === version) {
      source ??= `${copied[2]} ${copied[2] === "1" ? "file" : "files"}`;
      building = true;
    }
    if (MEMORY.test(line) || railpack) building = true;
    if (railpack) found = railpack[1];
  }

  // If a truncated answer contains a line from before the image was built,
  // the boundary would be visible too. A command or a bare "runs" never gives that boundary.
  const after =
    built >= 0
      ? built + 1
      : missing > 0 && !getting && !building
        ? all.findIndex(
            (line) => buildStart(line, version) !== undefined || HEALTH.exec(line)?.[1] === version,
          )
        : -1;
  const starts = [START_OR_UPDATE, WAIT_FOR_HEALTH, NEW_VERSION_RUNS];
  if (after >= 0) {
    return [
      { name: "Get the code", state: "done", note: source },
      { name: "Build", state: "done", note: found },
      ...startStages(job, all.slice(after), missing, version),
    ];
  }

  const active = job.running ? "current" : job.problem !== null ? "failed" : "unknown";
  const beforeBuild = !building && (missing === 0 || getting);
  const later = active === "unknown" || (!building && !beforeBuild) ? "unknown" : "waiting";
  return [
    {
      name: "Get the code",
      state: building ? "done" : beforeBuild ? active : "unknown",
      note: source,
    },
    { name: "Build", state: building ? active : later, note: found },
    ...starts.map((name): Stage => ({ name, state: later })),
  ];
}

function startStages(
  job: Followed,
  lines: string[],
  missing: number,
  builtVersion?: string,
): Stage[] {
  const starting = builtVersion
    ? (lines.map((line) => buildStart(line, builtVersion)).find(Boolean) ?? START_OR_UPDATE)
    : "Steps";
  const update = job.title.startsWith("Update to ");
  const names = [
    ...(update ? ["Check"] : []),
    starting,
    WAIT_FOR_HEALTH,
    update || builtVersion ? NEW_VERSION_RUNS : "Old version runs",
  ];
  const steps = update ? 1 : 0;
  // The stage that is under way; past the last one when all are done.
  let at = 0;
  let seen = false;
  let count = 0;
  let command = "";
  let limit = "";
  let version = "";
  // An update can start the old version again by itself: always before the database could change, and later when
  // the settings of the stack ask for it.
  let back: { from: number; version: string; step: string } | null = null;
  const reach = (stage: number) => {
    seen = true;
    at = Math.max(at, stage);
  };
  for (const line of lines) {
    const text = line.trimEnd();
    const step = STEP.exec(text);
    const again = BACK.exec(text);
    const starts = builtVersion ? buildStart(text, builtVersion) : STARTS.test(text);
    const health = HEALTH.exec(text);
    const runs = RUNS.exec(text)?.[1];
    if (again) {
      back = { from: at, version: again[1] ?? "", step: command };
    } else if (back) {
      // What follows belongs to the old version: it is one stage of its own.
    } else if (starts) {
      reach(steps);
    } else if (step) {
      reach(steps);
      count += 1;
      command = step[1] ?? "";
    } else if (health && (!builtVersion || health[1] === builtVersion)) {
      limit = health[2] ?? "";
      reach(steps + 1);
    } else if (runs && (!builtVersion || runs === builtVersion) && at === steps + 1) {
      version = runs;
      reach(names.length);
    }
  }
  const failed = back ? back.from : !job.running && job.problem !== null ? at : -1;
  // With lines left out, a change that is nowhere to be found may be anywhere.
  const lost = !builtVersion && missing > 0 && !seen && (job.running || job.problem !== null);
  const numbered = missing === 0 && count > 0;
  // What the stack's own steps do is said in plain words; the command itself is the detail.
  const whose =
    starting === "Start"
      ? "the first start"
      : starting === "Update" || update
        ? "the update steps of this stack"
        : builtVersion
          ? "the steps of this change"
          : "the steps of this stack that go back";
  const stepOf = (running: boolean): Pick<Stage, "note" | "detail"> => {
    const shown = back ? back.step : command;
    if (!shown) return running && !job.asks ? { note: "Starting" } : {};
    const where = numbered ? `step ${count}` : "a step";
    return {
      note: running ? `Runs ${whose}, now ${where}` : `Stopped in ${whose}, at ${where}`,
      detail: shown,
    };
  };
  const stages = names.map((name, place): Stage => {
    if (lost) return { name, state: "unknown" };
    if (place === failed) {
      return { name, state: "failed", ...(place === steps ? stepOf(false) : {}) };
    }
    if (place < at) {
      const note =
        place === steps && numbered
          ? `${count} ${count === 1 ? "step" : "steps"} ran`
          : place === names.length - 1 && version
            ? `${version} runs`
            : undefined;
      return { name, state: "done", note };
    }
    if (failed >= 0) return { name, state: "waiting" };
    if (!job.running) return { name, state: "unknown" };
    if (place > at) return { name, state: "waiting" };
    if (job.asks) return { name, state: "current", word: "Waits for your answer" };
    if (place === steps) return { name, state: "current", ...stepOf(true) };
    return { name, state: "current", note: place === steps + 1 ? `At most ${limit}` : undefined };
  });
  if (back) {
    const runs = job.problem?.trimEnd().endsWith(`Version ${back.version} runs again.`) ?? false;
    stages.push({
      name: `${back.version} starts again`,
      state: job.running ? "current" : runs ? "done" : "failed",
      word: job.running ? undefined : runs ? "Runs again" : "Did not start",
    });
  }
  return stages;
}

/**
 * How things stand after a failed change that went back by itself: the end of its message, such as "The database
 * was not changed. Version 1.4.0 runs again." Null when no version runs again.
 */
export function wentBack(problem: string): string | null {
  const last = problem.trimEnd().split("\n\n").slice(1).pop();
  return last && /Version \S+ runs again\.$/.test(last) ? last : null;
}

const MADE = /^Backup made at (.+)\.$/;

/**
 * The two things a backup says of itself: that the command of the stack runs, and that a backup was made. What
 * the command prints is not kept, so there is nothing between the two to show.
 */
function backupStages(job: Followed, lines: string[], missing: number): Stage[] {
  const all = lines.join("\n").split("\n");
  const began = missing > 0 || all.some((line) => line.trimEnd() === "Making a backup.");
  const made = all.map((line) => MADE.exec(line.trimEnd())?.[1]).find((at) => at !== undefined);
  const command = "Backup command of the stack";
  if (made !== undefined) {
    return [
      { name: command, state: "done", word: "Ran" },
      { name: "Backup made", state: "done", word: "Made", note: local(made) },
    ];
  }
  if (job.running) {
    return [
      began
        ? { name: command, state: "current", note: "What it prints is not shown or kept" }
        : { name: command, state: "current", word: "Starting" },
      { name: "Backup made", state: "waiting" },
    ];
  }
  // It ended and names no backup. With a problem, the command failed or what it made could not be confirmed:
  // the message below says which, so neither is claimed here.
  return job.problem !== null
    ? [
        { name: command, state: "unknown", word: "Ended, see below" },
        { name: "Backup made", state: "failed", word: "Not confirmed" },
      ]
    : [
        { name: command, state: "unknown" },
        { name: "Backup made", state: "unknown" },
      ];
}

/**
 * How far a change of version came, from what the history holds: that it started, whether the database could
 * change, and how it ended. Anybody may see these; they hold no text of a program.
 */
export function attemptStages(one: Attempt): Stage[] {
  const end: Stage =
    one.ending === "succeeded"
      ? one.proven === false
        ? { name: "Ended", state: "caution", word: "Health not verified" }
        : { name: "Ended", state: "done", word: one.proven ? "Health verified" : "Worked" }
      : one.ending === "restored"
        ? { name: "Ended", state: "done", word: `${one.from} runs again` }
        : one.ending === "failed"
          ? { name: "Ended", state: "failed", word: "Failed" }
          : { name: "Ended", state: "failed", word: "Interrupted" };
  if (one.finished !== null) end.note = moment(one.finished);
  return [
    { name: "Started", state: "done", word: moment(one.started) },
    one.before === null
      ? { name: "Database", state: "waiting", word: "Not reached, so not changed" }
      : {
          name: "Database",
          state: "caution",
          word: "May have changed",
          note: `From ${moment(one.before)} on`,
        },
    end,
  ];
}

const ENDINGS = {
  succeeded: { word: "Worked", tone: "good" },
  restored: { word: "Taken back", tone: "warn" },
  failed: { word: "Failed", tone: "crit" },
  open: { word: "Not finished", tone: "crit" },
} as const;

/** How a change of the version ended. One that only runs, and was not seen to work, does not count as good. */
export function attemptEnding(one: Pick<Attempt, "ending" | "proven">) {
  if (one.ending !== "succeeded" || typeof one.proven !== "boolean") {
    return ENDINGS[one.ending ?? "open"];
  }
  return one.proven
    ? ({ word: "Verified", tone: "good" } as const)
    : ({ word: "Not verified", tone: "warn" } as const);
}

/** Said beside a version that runs without anything that shows it works. */
export const NOT_VERIFIED =
  "It runs. Nothing showed that it works: the stack has no health check for it.";
