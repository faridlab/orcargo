import { describe, expect, it } from "vitest";
import { attemptStages, stagesOf } from "./flow";

/** What `orcargo update` prints, one entry for each line of the change. */
const UPDATE = [
  "shop  production\n\nok  shop-web-1  running  healthy\n\nEverything is good.",
  "\nshop, production: from 2.4.1 to 2.5.0.",
  "The stack may stop during the update. Go on? yes",
  "\n> scripts/backup.sh",
  "  wrote the backup",
  "\n> docker compose pull",
  "\nBackup made at 2026-12-27 09:14 UTC.",
  "\n> docker compose run --rm web migrate",
  "\nWaiting until 2.5.0 is healthy, at most 2m.",
  "\n2.5.0 runs.",
];
const running = { title: "Update to 2.5.0", running: true, problem: null, asks: false };
const states = (stages: ReturnType<typeof stagesOf>) => stages?.map((one) => one.state);

describe("the stages of a change", () => {
  it("has none for a change that is not an update or going back", () => {
    expect(
      stagesOf({ ...running, title: "Restart shop-web-1" }, ["> docker restart"], 0),
    ).toBeNull();
  });

  it("is at the check until Orcargo says where it goes", () => {
    expect(states(stagesOf(running, UPDATE.slice(0, 1), 0))).toEqual([
      "current",
      "waiting",
      "waiting",
      "waiting",
    ]);
  });

  it("says that it waits for an answer", () => {
    const stages = stagesOf({ ...running, asks: true }, UPDATE.slice(0, 2), 0);
    expect(stages?.[1]).toMatchObject({ state: "current", word: "Waits for your answer" });
  });

  it("names the step that runs, and counts only what was printed", () => {
    const stages = stagesOf(running, UPDATE.slice(0, 8), 0);
    expect(states(stages)).toEqual(["done", "current", "waiting", "waiting"]);
    expect(stages?.[1]).toMatchObject({
      note: "Runs the update steps of this stack, now step 3",
      detail: "docker compose run --rm web migrate",
    });
  });

  it("waits for health, then is done", () => {
    expect(stagesOf(running, UPDATE.slice(0, 9), 0)?.[2]).toMatchObject({
      state: "current",
      note: "At most 2m",
    });
    const done = stagesOf({ ...running, running: false }, UPDATE, 0);
    expect(states(done)).toEqual(["done", "done", "done", "done"]);
    expect(done?.[3]?.note).toBe("2.5.0 runs");
  });

  it("stops where it failed, and what comes after was not reached", () => {
    const stages = stagesOf(
      { ...running, running: false, problem: "`docker compose run --rm web migrate` failed" },
      UPDATE.slice(0, 8),
      0,
    );
    expect(states(stages)).toEqual(["done", "failed", "waiting", "waiting"]);
    expect(stages?.[1]).toMatchObject({
      note: "Stopped in the update steps of this stack, at step 3",
      detail: "docker compose run --rm web migrate",
    });
  });

  it("fails at the check when nothing else was said", () => {
    const stages = stagesOf(
      {
        ...running,
        running: false,
        problem: "the check found something to fix; nothing was changed",
      },
      UPDATE.slice(0, 1),
      0,
    );
    expect(states(stages)).toEqual(["failed", "waiting", "waiting", "waiting"]);
  });

  it("shows a way back after the migration as the same stage", () => {
    const lines = [
      ...UPDATE.slice(0, 6),
      "\nIt broke\n\nIt goes back by itself. Starting 2.4.1 again.",
      "\n> ./restore.sh",
      "\nWaiting until 2.4.1 is healthy, at most 2m.",
    ];
    const stages = stagesOf(running, lines, 0);
    expect(states(stages)).toEqual(["done", "failed", "waiting", "waiting", "current"]);
    expect(stages?.[1]?.detail).toBe("docker compose pull");
  });

  it("shows the old version starting again as a stage of its own", () => {
    const lines = [
      ...UPDATE.slice(0, 6),
      "\n`docker compose pull` failed: not found\n\nThe database was not changed. Starting 2.4.1 again.",
      "\n> docker compose up -d",
      "\nWaiting until 2.4.1 is healthy, at most 2m.",
    ];
    expect(states(stagesOf(running, lines, 0))).toEqual([
      "done",
      "failed",
      "waiting",
      "waiting",
      "current",
    ]);
    const ended = stagesOf(
      {
        ...running,
        running: false,
        problem:
          "`docker compose pull` failed: not found\n\nThe database was not changed. Version 2.4.1 runs again.",
      },
      lines,
      0,
    );
    expect(ended?.[1]?.detail).toBe("docker compose pull");
    expect(ended?.[4]).toMatchObject({ name: "2.4.1 starts again", state: "done" });
    const stuck = stagesOf(
      { ...running, running: false, problem: "then 2.4.1 did not start again" },
      lines,
      0,
    );
    expect(stuck?.[4]?.state).toBe("failed");
  });

  it("never calls done what it cannot tell", () => {
    // The first lines were left out, and nothing that is here says where the change is.
    expect(states(stagesOf(running, ["  a line of a step"], 4000))).toEqual([
      "unknown",
      "unknown",
      "unknown",
      "unknown",
    ]);
    // It ended without a problem, and without the lines that say how far it came.
    expect(states(stagesOf({ ...running, running: false }, UPDATE.slice(0, 2), 0))).toEqual([
      "done",
      "unknown",
      "unknown",
      "unknown",
    ]);
    // With lines left out the steps are not counted.
    expect(stagesOf(running, ["\n> docker compose up -d"], 12)?.[1]).toMatchObject({
      note: "Runs the update steps of this stack, now a step",
      detail: "docker compose up -d",
    });
  });

  it("follows going back", () => {
    const lines = [
      "\nshop, production: back from 2.5.0 to 2.4.1.",
      "\n> docker compose up -d",
      "\nWaiting until 2.4.1 is healthy, at most 2m.",
      "\n2.4.1 runs.",
    ];
    const back = { title: "Go back", running: true, problem: null, asks: false };
    expect(states(stagesOf(back, lines.slice(0, 2), 0))).toEqual(["current", "waiting", "waiting"]);
    expect(states(stagesOf({ ...back, running: false }, lines, 0))).toEqual([
      "done",
      "done",
      "done",
    ]);
  });
});

describe("going back to a version that does not work", () => {
  it("shows that the version before starts again by itself", () => {
    const lines = [
      "\nblog, default: back from 3 to 1.",
      "\n> docker compose up -d app",
      "\nWaiting until 1 is healthy, at most 2m.",
      "\n1 did not become healthy: app is exited\n\nIt goes back by itself. Starting 3 again.",
    ];
    const job = {
      title: "Go back to 1, keep the data",
      running: false,
      problem: "1 did not become healthy\n\nThe data was not put back. Version 3 runs again.",
      asks: false,
    };
    const stages = stagesOf(job, lines, 0);
    expect(states(stages)).toEqual(["done", "failed", "waiting", "done"]);
    expect(stages?.at(-1)?.name).toBe("3 starts again");
  });
});

describe("how far a change of version came", () => {
  const attempt = {
    kind: "update" as const,
    from: "1.8.4",
    to: "1.9.0",
    started: 1_800_000_000,
    before: null,
    finished: 1_800_000_100,
    ending: "failed" as const,
    message: "",
  };

  it("says that the database was not reached", () => {
    const stages = attemptStages(attempt);
    expect(stages.map((one) => one.state)).toEqual(["done", "waiting", "failed"]);
    expect(stages[1]?.word).toBe("Not reached, so not changed");
  });

  it("says that the database may have changed, and that an interrupted change did not end", () => {
    const stages = attemptStages({
      ...attempt,
      before: 1_800_000_050,
      finished: null,
      ending: null,
    });
    expect(stages[1]).toMatchObject({ state: "caution", word: "May have changed" });
    expect(stages[2]).toMatchObject({ state: "failed", word: "Interrupted" });
  });

  it("does not call a version that only runs one that worked", () => {
    const ended = (proven?: boolean) =>
      attemptStages({ ...attempt, ending: "succeeded", proven })[2];
    expect(ended(true)).toMatchObject({ state: "done", word: "Health verified" });
    expect(ended(false)).toMatchObject({ state: "caution", word: "Health not verified" });
    // An older Orcargo did not write it down, so nothing is claimed.
    expect(ended()).toMatchObject({ state: "done", word: "Worked" });
  });
});

const BUILD = { ...running, title: "Build 20270101-110001" };
const RELEASE = "20270101-110001";
const FETCH = [
  "Fetching https://git.example.org/tea/menu.git, branch main.",
  "Commit a1b2c3d000000000000000000000000000000000",
];
const COPY = `Building version ${RELEASE}. Files that go along: 42, 81 kB.`;
const RAILPACK = "No Dockerfile: Orcargo builds this with Railpack 0.46.2. Found: Node.js 26.15.1.";
const IMAGE = `Version ${RELEASE} is built.`;
const CHECK = ["  ok    docker  Docker answers", "Everything is good."];
const FIRST = `menu, default: first start of ${RELEASE}.`;
const NEXT = `menu, default: from 20261230-090000 to ${RELEASE}.`;
const WAIT = `Waiting until ${RELEASE} is healthy, at most 2 minutes.`;
const RUNS = `${RELEASE} runs.`;

describe("the stages of a build", () => {
  it("names the Git source and the language found", () => {
    expect(stagesOf(BUILD, FETCH, 0)?.[0]).toMatchObject({
      name: "Get the code",
      state: "current",
      note: "https://git.example.org/tea/menu.git, branch main",
    });
    expect(stagesOf(BUILD, [...FETCH, COPY, RAILPACK], 0)?.slice(0, 2)).toMatchObject([
      { state: "done", note: "https://git.example.org/tea/menu.git, branch main" },
      { name: "Build", state: "current", note: "Node.js 26.15.1" },
    ]);
  });

  it("ignores BuildKit output and commands before the image is built", () => {
    const lines = [
      COPY,
      RAILPACK,
      "#12 [build 2/3] RUN npm run build",
      `#12 0.230 ${IMAGE}`,
      `#12 0.231 ${FIRST}`,
      "> docker compose up -d",
      WAIT,
      RUNS,
    ];
    expect(states(stagesOf(BUILD, lines, 0))).toEqual([
      "done",
      "current",
      "waiting",
      "waiting",
      "waiting",
    ]);
    expect(states(stagesOf(BUILD, lines, 830))).toEqual([
      "done",
      "current",
      "waiting",
      "waiting",
      "waiting",
    ]);
    expect(states(stagesOf(BUILD, lines.slice(2, 6), 830))).toEqual([
      "unknown",
      "unknown",
      "unknown",
      "unknown",
      "unknown",
    ]);
  });

  it("follows the first start of a zip build", () => {
    const lines = [COPY, IMAGE, ...CHECK, FIRST, "> docker compose up -d", WAIT, RUNS];
    const stages = stagesOf({ ...BUILD, running: false }, lines, 0);
    expect(stages).toMatchObject([
      { name: "Get the code", state: "done", note: "42 files" },
      { name: "Build", state: "done" },
      { name: "Start", state: "done" },
      { name: "Wait until healthy", state: "done" },
      { name: "New version runs", state: "done", note: `${RELEASE} runs` },
    ]);
  });

  it("uses later Orcargo lines when the beginning is missing", () => {
    const memory = "It gets at most 4 GiB of memory and 30 minutes.";
    expect(states(stagesOf(BUILD, [memory, "#12 building"], 830))).toEqual([
      "done",
      "current",
      "waiting",
      "waiting",
      "waiting",
    ]);
    expect(stagesOf(BUILD, [NEXT, "> docker compose up -d", WAIT], 830)).toMatchObject([
      { state: "done" },
      { state: "done" },
      { name: "Update", state: "done" },
      { state: "current", note: "At most 2 minutes" },
      { state: "waiting" },
    ]);
    expect(states(stagesOf({ ...BUILD, running: false }, [WAIT, RUNS], 830))).toEqual([
      "done",
      "done",
      "done",
      "done",
      "done",
    ]);
  });

  it("marks the failed build or first start at the stage it reached", () => {
    const failed = { ...BUILD, running: false, problem: "The command exited with code 1." };
    expect(states(stagesOf(failed, [COPY, "#12 ERROR: process did not complete"], 0))).toEqual([
      "done",
      "failed",
      "waiting",
      "waiting",
      "waiting",
    ]);
    const start = stagesOf(failed, [COPY, IMAGE, ...CHECK, FIRST, "> docker compose up -d"], 0);
    expect(start?.[2]).toMatchObject({ name: "Start", state: "failed" });
    expect(states(start)).toEqual(["done", "done", "failed", "waiting", "waiting"]);
  });

  it("shows the old version starting again after a failed update", () => {
    const failed = {
      ...BUILD,
      running: false,
      problem: "It did not answer.\n\nIt goes back by itself. Version 20261230-090000 runs again.",
    };
    const lines = [
      COPY,
      IMAGE,
      ...CHECK,
      NEXT,
      "> docker compose up -d",
      WAIT,
      "It goes back by itself. Starting 20261230-090000 again.",
      "> docker compose up -d",
      "Waiting until 20261230-090000 is healthy, at most 2 minutes.",
      "20261230-090000 runs.",
    ];
    const stages = stagesOf(failed, lines, 0);
    expect(states(stages)).toEqual(["done", "done", "done", "failed", "waiting", "done"]);
    expect(stages?.at(-1)?.name).toBe("20261230-090000 starts again");
  });
});
