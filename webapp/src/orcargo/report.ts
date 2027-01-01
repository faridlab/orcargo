import type { DeskTone } from "@/components/desk/ToneChip";

/** How one thing stands, as `orcargo status --json` says it. */
export type Outcome = "ok" | "unknown" | "warn" | "fail";

export interface Service {
  service: string;
  /** Empty when the service has no container. */
  container: string;
  version: string;
  state: string;
  health: string;
  since: string;
  /** The ports of the machine it holds; left out when there are none. */
  ports?: number[];
  outcome: Outcome;
  why?: {
    reason: string;
    exit_code?: number;
    out_of_memory?: boolean;
    restarts?: number;
    check?: string;
    lines?: string;
  };
}

export interface Finding {
  label: string;
  outcome: Outcome;
  detail: string;
  /** The moment it is about, such as that of the last backup. */
  time?: number;
  /** How full the disk is, in a finding about one. */
  disk?: { used_percent: number; free: number };
  /** Nothing is set that could tell; left out when something is. */
  no_check?: boolean;
}

/** What `status --json` and `check --json` print. `services` is left out when there are none. */
export interface Report {
  name: string;
  environment: string;
  outcome: Outcome;
  services?: Service[];
  findings: Finding[];
}

/** The word and the colour of an outcome. What could not be checked never looks good. */
export const OUTCOMES: Record<Outcome, { word: string; tone: DeskTone }> = {
  ok: { word: "Good", tone: "good" },
  unknown: { word: "Not checked", tone: "neutral" },
  warn: { word: "Look at this", tone: "warn" },
  fail: { word: "Fix this", tone: "crit" },
};

/**
 * How something stands on the page. `no_check` and `runs` are both "unknown" to Orcargo, because nothing is set
 * that could tell; only what could not be asked is called "Not checked".
 */
export type Standing = Outcome | "no_check" | "runs";

export function standingOf(one: Service | Finding): Standing {
  if (one.outcome !== "unknown") return one.outcome;
  if ("service" in one) {
    return one.state === "running" && one.health === "no check" ? "runs" : "unknown";
  }
  return one.no_check ? "no_check" : "unknown";
}

const all = (report: Report) => [...(report.services ?? []), ...report.findings];

/** How a whole stack stands: `runs` when all that is not known is what nothing is set for. */
export function standing(report: Report): Standing {
  if (report.outcome !== "unknown" || all(report).length === 0) return report.outcome;
  return all(report).some((one) => standingOf(one) === "unknown") ? "unknown" : "runs";
}

/** What nothing is set for, in a few words; null when there is no such thing. */
function unset(report: Report): string | null {
  const services = (report.services ?? []).filter((one) => standingOf(one) === "runs").length;
  const labels = report.findings
    .filter((one) => standingOf(one) === "no_check")
    .map((one) => one.label);
  const parts = [
    services > 0 ? `${services} without a health check` : null,
    labels.length > 0 ? `no check for ${labels.join(", ")}` : null,
  ].filter(Boolean);
  return parts.length > 0 ? parts.join(" · ") : null;
}

/** What the server writes in place of the text of a program, for who may only look. */
export const HIDDEN = "The details are for operators.";

/**
 * For one card: its texts, with the line in place of a hidden one only where something is not good, and only once.
 */
export function hiddenOnce(): (text: string | null | undefined, bad: boolean) => string | null {
  let said = false;
  return (text, bad) => {
    if (text !== HIDDEN) return text || null;
    if (!bad || said) return null;
    said = true;
    return text;
  };
}

/** The reasons in a service list share one notice for text hidden from viewers. */
export function servicesForCard(services: Service[], mayReadText = true): Service[] {
  const say = hiddenOnce();
  const programText = (value?: string) =>
    say(mayReadText || !value ? value : HIDDEN, true) ?? undefined;
  return services.map((one) => {
    if (!one.why) return one;
    const { check, lines } = one.why;
    return {
      ...one,
      why: {
        ...one.why,
        check: programText(check),
        lines: programText(lines),
      },
    };
  });
}

/**
 * Why a stack cannot be used, in one line. An error in its settings file comes with the lines around it: `rest` is
 * all of that, to be shown with fixed letters where there is room.
 */
export function faultOf(text: string): { short: string; rest: string | null } {
  const [first = "", ...more] = text.split("\n");
  const [, file, line, what] =
    /([^/\\]+) is not valid: error: line (\d+) column \d+: (.*?)(?:, expected one of .*)?$/.exec(
      first,
    ) ?? [];
  return {
    short: file ? `${file}, line ${line}: ${what}` : first,
    rest: more.length > 0 ? text : null,
  };
}

const STATES: Record<string, string> = {
  exited: "has stopped",
  dead: "has stopped",
  restarting: "keeps restarting",
  paused: "is paused",
  created: "has not started",
  "not started": "has not started",
};

/** How many of the services that should run do. One that finished its work and ended well is not counted. */
export function running(report: Report): string | null {
  const meant = (report.services ?? []).filter(
    (one) => one.state === "running" || one.outcome !== "ok",
  );
  if (meant.length === 0) return null;
  const up = meant.filter((one) => one.state === "running").length;
  return `${up} of ${meant.length} ${meant.length === 1 ? "service is running" : "services are running"}`;
}

/** The labels of findings that name more than one thing. */
const MANY = new Set(["services", "settings", "backup archives", "other changes"]);

/** What is not good, by name. */
export function wrong(report: Report): string {
  if (!(report.services?.length || report.findings.length)) return "Nothing was checked.";
  const bad = (outcome: Outcome) => outcome === "fail" || outcome === "warn";
  const services = (report.services ?? [])
    .filter((one) => bad(one.outcome))
    .map((one) => {
      if (one.state !== "running")
        return `${one.service} ${STATES[one.state] ?? `is ${one.state}`}`;
      const unwell = one.health === "unhealthy" || one.health === "starting";
      return `${one.service} ${unwell ? `is ${one.health}` : "needs a look"}`;
    });
  const findings = report.findings
    .filter((one) => bad(one.outcome))
    .map((one) => {
      const needs = MANY.has(one.label) ? "need" : "needs";
      return `${one.label} ${needs} ${one.outcome === "fail" ? "fixing" : "a look"}`;
    });
  const named = [...new Set([...services, ...findings])];
  const unknown = all(report).filter((one) => standingOf(one) === "unknown");
  const more = named.length > 3 ? [`and ${named.length - 3} more`] : [];
  if (named.length > 0) return [...named.slice(0, 3), ...more].join(", ");
  if (unknown.length > 0) return `${unknown.length} not checked`;
  return unset(report) ?? "Everything is good.";
}

/** All of it in one line: what is wrong or could not be asked, else what runs and what nothing is set for. */
export function summary(report: Report): string {
  const count = (outcome: Outcome) =>
    all(report).filter((one) => standingOf(one) === outcome).length;
  const parts = [
    [count("fail"), "to fix"],
    [count("warn"), "to look at"],
    [count("unknown"), "not checked"],
  ]
    .filter(([number]) => number !== 0)
    .map(([number, words]) => `${number} ${words}`);
  if (!(report.services?.length || report.findings.length)) return "Nothing was checked.";
  if (parts.length > 0) return `${parts.join(", ")}.`;
  const left = unset(report);
  if (!left) return "Everything is good.";
  const up = running(report);
  return up ? `${up} · ${left}` : left;
}
