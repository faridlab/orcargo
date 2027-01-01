import { useEffect, useRef, useState } from "react";
import { Callout } from "@/components/page/Callout";
import { Card } from "@/components/page/Card";
import { api, Refused, type Stack, send } from "../api";
import s from "../page.module.css";
import { Button, Copy } from "../parts";
import { useLook } from "../useLook";
import { ActWindow } from "./ActWindow";
import {
  askEntries,
  type Entries,
  EntriesWindow,
  FinishWindow,
  SaidOfItself,
  UntilItIsBuilt,
} from "./Entries";
import { FollowNow, FollowWindow, isOn } from "./Follow";
import { Field } from "./fields";
import { GitFields, type GitNow, gitButton, gitHubRepositoryName, useGit } from "./Git";
import { go } from "./route";
import { Webhook } from "./Webhook";

/** The most that the server takes. */
const MOST = 200_000_000;

const inMegabytes = (bytes: number) => `${Math.max(1, Math.ceil(bytes / 1_000_000))} MB`;

/** The zip file of a window, which is sent once, also when what comes after it is refused and tried again. */
export function useZip() {
  const [file, setFile] = useState<File>();
  const [sending, setSending] = useState(false);
  const sent = useRef<{ file: File; upload: string } | null>(null);
  /** Sends the file when it was not sent yet, and then does what is done with it. */
  const use = async <T,>(
    what: (source: { upload: string; file: string }) => Promise<T>,
  ): Promise<T> => {
    if (!file) throw new Error("no file was chosen");
    if (sent.current?.file !== file) {
      setSending(true);
      try {
        const { upload } = await send<{ upload: string }>("uploads", "POST", file);
        sent.current = { file, upload };
      } finally {
        setSending(false);
      }
    }
    try {
      return await what({ upload: sent.current.upload, file: file.name });
    } catch (error) {
      // It is not there any more, so the next try sends it again.
      if (error instanceof Refused && error.status === 410) sent.current = null;
      throw error;
    }
  };
  return { file, setFile, sending, use };
}

export function ZipField({ zip, first }: { zip: ReturnType<typeof useZip>; first?: boolean }) {
  return (
    <>
      <Field
        label="Zip file with the code"
        type="file"
        accept=".zip,application/zip"
        onChange={(event) => {
          const file = event.target.files?.[0];
          event.target.setCustomValidity(
            file && file.size > MOST
              ? `This file has ${inMegabytes(file.size)}. At most ${inMegabytes(MOST)} can be sent.`
              : "",
          );
          zip.setFile(file);
        }}
        hint={`Put the code at the top or in the zip’s only folder. Without a Dockerfile, Orcargo builds Node.js, Python, Go and static sites. At most ${inMegabytes(MOST)}.`}
        required
        data-first={first}
      />
      <p className={s.quiet}>
        Env files such as <code>.env</code>, and what <code>.gitignore</code> names, are left out of
        the build. Build only code that you trust.
      </p>
      {zip.sending && zip.file ? (
        <p className={s.quiet} role="status">
          Sending {inMegabytes(zip.file.size)}. Keep this page open.
        </p>
      ) : null}
    </>
  );
}

/** Waits until the list has this stack: the panel reads its list again every few seconds. */
export async function listed(number: number, pause = 1_000): Promise<void> {
  for (let tries = 0; tries < 15; tries += 1) {
    const all = await api.stacks().catch(() => []);
    if (all.some((one) => one.number === number)) return;
    await new Promise((resolve) => setTimeout(resolve, pause));
  }
}

/** The Code card and the actions that can also be opened from a failed first build. */
export function useCode({
  number,
  enabled,
  changes,
  change,
}: {
  number: number;
  enabled: boolean;
  /** Rises when a change that this page followed ended. */
  changes: number;
  /** The change that is shown now. One that ended at once is seen only by its window being closed. */
  change?: number;
}) {
  const [open, setOpen] = useState<
    "zip" | "git" | "build" | "firstZip" | "firstGit" | "follow" | "entries" | "finish" | null
  >(null);
  const said = useLook(() => askEntries(number), null, !enabled);
  const entries = said.problem ? undefined : said.seen?.value;
  const look = useLook(
    () => send<{ git: GitNow | null }>(`stacks/${number}/git`, "GET"),
    null,
    !enabled,
  );
  const again = () => {
    said.again();
    look.again();
  };
  const now = `${changes}/${change ?? ""}`;
  const known = useRef(now);
  const reads = useRef(again);
  reads.current = again;
  useEffect(() => {
    if (now === known.current) return;
    known.current = now;
    if (enabled) reads.current();
  }, [now, enabled]);
  const git = look.seen?.value.git;
  return { open, setOpen, said, entries, look, git };
}

export function Code({
  stack,
  code: { open, setOpen, said, entries, look, git },
}: {
  stack: Stack;
  code: ReturnType<typeof useCode>;
}) {
  const close = () => setOpen(null);
  const begun = (id: number) => go(`stacks/${stack.number}/change/${id}`);
  return (
    <Card title="Code">
      <div className={s.form}>
        {git?.github ? (
          <p className={s.githubWords}>
            Orcargo builds this app from <code>{gitHubRepositoryName(git.address)}</code> at GitHub,{" "}
            {git.branch ? (
              <>
                branch <code>{git.branch}</code>
              </>
            ) : (
              "the main branch"
            )}
            , through the connection of {git.github.account}.
          </p>
        ) : git ? (
          <p>
            Orcargo builds this app from <code>{git.address}</code>,{" "}
            {git.branch ? (
              <>
                branch <code>{git.branch}</code>
              </>
            ) : (
              "the main branch"
            )}
            .
          </p>
        ) : (
          <p>Orcargo builds this app from its code. Send the code again to make a new version.</p>
        )}
        {look.problem ? (
          <Callout tone="warn" title="Its Git server is not known now" role="status">
            {look.problem}
          </Callout>
        ) : null}
        {git?.key && !git.github ? (
          <>
            <Copy label="Public key of this app" value={git.key} long />
            <p className={s.quiet}>
              Add it to the repository as a deploy key that may only read, before the first build.
              The private half stays on this machine.
            </p>
          </>
        ) : null}
        {git ? (
          <>
            <FollowNow following={git.follow} onChange={() => setOpen("follow")} />
            <Webhook stack={stack} following={git.follow ? isOn(git.follow) : false} />
          </>
        ) : null}
        <div className={s.actions}>
          {git ? (
            <Button tone="main" onClick={() => setOpen("build")}>
              Build the newest commit…
            </Button>
          ) : null}
          <Button onClick={() => setOpen("zip")}>New version from a zip file…</Button>
          {look.seen || look.problem ? (
            <Button onClick={() => setOpen("git")}>
              {git ? "Change the Git server…" : "Take the code from Git…"}
            </Button>
          ) : null}
        </div>
        <SaidOfItself
          look={said}
          onChange={() => setOpen("entries")}
          onFinish={() => setOpen("finish")}
        />
      </div>
      {open === "zip" || open === "firstZip" ? (
        <NewVersionWindow
          stack={stack}
          entries={entries}
          first={open === "firstZip"}
          onClose={close}
        />
      ) : open === "build" || open === "firstGit" ? (
        <BuildWindow stack={stack} entries={entries} first={open === "firstGit"} onClose={close} />
      ) : open === "follow" && git ? (
        <FollowWindow stack={stack} git={git} onClose={close} onSet={look.again} />
      ) : open === "entries" ? (
        <EntriesWindow number={stack.number} name={stack.name} onClose={close} onBegun={begun} />
      ) : open === "finish" && entries ? (
        <FinishWindow
          number={stack.number}
          name={stack.name}
          now={entries}
          onClose={close}
          onBegun={begun}
        />
      ) : open === "git" ? (
        <GitWindow stack={stack} now={git} onClose={close} onSet={look.again} />
      ) : null}
    </Card>
  );
}

interface NewVersion {
  stack: Stack;
  entries?: Entries;
  first?: boolean;
  onClose: () => void;
}

/** Begins to build the newest commit, and gives the number of the change. */
export const buildFromGit = async (number: number) =>
  (await send<{ id: number }>(`stacks/${number}/build`, "POST", {})).id;

function BuildWindow({ stack, entries, first, onClose }: NewVersion) {
  return (
    <ActWindow
      title={`Build the newest commit of ${stack.name}?`}
      yes={first ? "Build and start" : "Build and update"}
      onClose={onClose}
      work={async () => {
        const id = await buildFromGit(stack.number);
        onClose();
        go(`stacks/${stack.number}/change/${id}`);
      }}
    >
      {first ? (
        <p className={s.quiet}>The app starts automatically when the build is done.</p>
      ) : (
        <UntilItIsBuilt entries={entries} />
      )}
    </ActWindow>
  );
}

function GitWindow({
  stack,
  now,
  onClose,
  onSet,
}: {
  stack: Stack;
  now?: GitNow | null;
  onClose: () => void;
  onSet: () => void;
}) {
  const git = useGit(now);
  return (
    <ActWindow
      title={`Git server of ${stack.name}`}
      yes={gitButton(git, "Save")}
      disabled={git.fromGitHub && !git.picked}
      onClose={onClose}
      work={() =>
        git.use(async (place) => {
          await send(`stacks/${stack.number}/git`, "POST", place);
          onSet();
          onClose();
        })
      }
    >
      <GitFields git={git} first />
      <p className={s.quiet}>
        This changes nothing that runs. The next build takes the code from there.
      </p>
    </ActWindow>
  );
}

function NewVersionWindow({ stack, entries, first, onClose }: NewVersion) {
  const zip = useZip();
  return (
    <ActWindow
      title={`New version of ${stack.name}`}
      yes={first ? "Build and start" : "Build and update"}
      onClose={onClose}
      work={async () => {
        const { id } = await zip.use((source) =>
          send<{ id: number }>(`stacks/${stack.number}/build`, "POST", source),
        );
        onClose();
        go(`stacks/${stack.number}/change/${id}`);
      }}
    >
      <ZipField zip={zip} first />
      {first ? (
        <p className={s.quiet}>The app starts automatically when the build is done.</p>
      ) : (
        <UntilItIsBuilt entries={entries} />
      )}
    </ActWindow>
  );
}
