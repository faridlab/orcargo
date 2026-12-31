import type { Job } from "../../api";
import type { Finding } from "../../report";
import type { Asker } from "../types";

/** One environment of the workspace, as `GET workspace` lists it. A person who is not the owner gets no target. */
export interface Environment {
  name: string;
  /** The number of the local stack; null for one that is not registered on this machine. */
  stack: number | null;
  server: {
    address: string | null;
    folder: string | null;
    can_install: boolean;
    can_update: boolean;
  } | null;
  deployment: Deployment | null;
}

/** The last deployment that this workspace knows of. An older Orcargo sends only the first five fields. */
export interface Deployment extends JobExtra {
  id: number;
  title: string;
  running: boolean;
  failed: boolean;
  finished?: number | null;
}

export interface Workspace {
  name: string;
  environments: Environment[];
}

export type StageName = "review" | "approval" | "send" | "start" | "server" | "verify";

/** What a release is known by once a deployment has read its review. */
export interface ReleaseRef {
  version: string;
  revision: string;
  /** The id of the review that the deployment computed. */
  review: string;
  /** Left out for somebody who is not the owner. */
  address?: string;
  folder?: string;
  /** What ties the job of the workspace to the entry in the history of the server; empty from an older Orcargo. */
  deployment?: string;
}

/** What a deployment adds to a job. All of it is left out by an older Orcargo. */
export interface JobExtra {
  origin?: "panel" | "terminal" | "schedule" | "commit";
  /** Each stage it reached, with the moment it began, in seconds since 1970. */
  stages?: { stage: StageName; time: number }[];
  release?: ReleaseRef;
  /** Whether the images that run after it are the reviewed ones. */
  artifact?: "matches" | "differs" | "unknown";
  /** Who answered its questions, in order. */
  answered_by?: Asker[];
  /** Its question is answered where it was started, not here. */
  waiting_in_terminal?: boolean;
}

export type DeploymentJob = Job & JobExtra;

export interface ReviewImage {
  service: string;
  reference: string;
  /** What the registry gives now; null when it could not be asked. */
  digest: string | null;
  /** What the service runs now; null when nothing runs or it is not known. */
  running: string | null;
  platform_ok: boolean | null;
  /** Why `digest` is null. */
  reason: string | null;
}

export type Bound = "enforced" | "detected_after" | "not_bound";

export type ChangedField = "image" | "ports" | "mounts" | "variables";

export interface ReviewChanges {
  added: string[];
  removed: string[];
  changed: { service: string; fields: ChangedField[] }[];
  /** What could not be compared. */
  unresolved: { service: string; fields: ChangedField[] }[];
  /** Names only: a value never comes here. */
  variables_added: string[];
  variables_removed: string[];
}

/** What a release would do, as `POST workspace/review` and `orcargo deploy --review --json` give it. */
export interface Review {
  /** Changes when anything that was reviewed changes. */
  id: string;
  observed: number;
  environment: string;
  address: string;
  folder: string;
  version: string;
  tag: string;
  revision: string;
  first: boolean;
  active: string | null;
  platform: string | null;
  images: ReviewImage[];
  changes: ReviewChanges | null;
  changes_reason: string | null;
  /** How many steps of each kind an update runs; null for a first install. */
  steps: { before_migrate: number; migrate: number; after_migrate: number } | null;
  /** A backup command is configured. */
  backup: boolean;
  /**
   * Whether the server will run exactly the reviewed images: `enforced` before the database can change,
   * `detected_after` only once they run, `not_bound` when a digest is not known.
   */
  bound: Bound;
  bound_reason: string | null;
  findings: Finding[];
}

export type Ending =
  | "succeeded"
  | "restored"
  | "failed"
  | "stopped"
  | "running"
  | "interrupted"
  | "unknown";

export type Database = "unchanged" | "may_have_changed" | "unknown";

export interface TimelineEntry {
  /** `deploy`: only the job of this workspace knows of it. */
  kind: "update" | "rollback" | "install" | "backup" | "restore" | "drill" | "deploy";
  from: string | null;
  to: string | null;
  started: number;
  finished: number | null;
  ending: Ending;
  /** Whether something showed that the version works; null when it failed or that is not known. */
  proven: boolean | null;
  message: string | null;
  by: Asker | null;
  origin: "panel" | "terminal" | "server";
  job: number | null;
  database: Database;
  /** What spoke against it, and why it went on; left out when nothing did. */
  let_through?: { reason: string; refusals: string[] };
}

export interface RecoveryOption {
  kind: "retry_install" | "retry_update" | "rollback_code" | "rollback_restore" | "restore";
  command: string;
  /** The machine on which the command is typed, and where on it. */
  runs_on: "server" | "laptop";
  address: string | null;
  folder: string | null;
  /** From when on what was written is lost. */
  loses_since: number | null;
  note: string;
}

export interface Recovery {
  active: string | null;
  /** False: a person must decide how it goes on. */
  settled: boolean | null;
  database: Database;
  /** The moment before the database could change. */
  restore_point: number | null;
  backup: { configured: boolean | null; last: number | null; succeeded: boolean | null };
  /** A null `last` says that no drill is recorded. One may have been done before records were kept. */
  drill: { last: number | null; succeeded: boolean | null };
  options: RecoveryOption[];
}

/** What `POST workspace/timeline` and `orcargo history --server --json` give. */
export interface Timeline {
  observed: number;
  /** Whether the history on the server could be read. */
  server: "read" | "absent" | "unreachable" | "too_old";
  reason: string | null;
  /** Newest first. */
  entries: TimelineEntry[];
  recovery: Recovery | null;
}
