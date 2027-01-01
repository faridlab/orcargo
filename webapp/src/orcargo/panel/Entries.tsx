import { useState } from "react";
import { Callout } from "@/components/page/Callout";
import { send } from "../api";
import s from "../page.module.css";
import { Button, Window } from "../parts";
import { type Look, useLook } from "../useLook";
import { ActWindow } from "./ActWindow";
import { Field } from "./fields";

/** What an app from code says about itself; null is not said. */
export interface Entries {
  data: string | null;
  before: string | null;
  health: string | null;
}

const PLAIN = { autoComplete: "off", autoCorrect: "off", autoCapitalize: "off" } as const;

/** The three answers of a window. */
export function useEntries(now?: Entries) {
  const [data, setData] = useState(now?.data ?? "");
  const [before, setBefore] = useState(now?.before ?? "");
  const [health, setHealth] = useState(now?.health ?? "");
  const said: Entries = {
    data: data.trim() || null,
    before: before.trim() || null,
    health: health.trim() || null,
  };
  return { data, setData, before, setBefore, health, setHealth, said, had: now };
}

export function EntryFields({
  entries,
  first,
  code,
}: {
  entries: ReturnType<typeof useEntries>;
  first?: boolean;
  code?: Said["code"];
}) {
  const keeps = Boolean(entries.had?.data);
  const codeWins =
    " The code of this version gives its own and wins. Yours is used when the code gives none.";
  return (
    <>
      <Field
        {...PLAIN}
        label={keeps ? "Data folder" : "Data folder (optional)"}
        value={entries.data}
        onChange={(event) => entries.setData(event.target.value)}
        placeholder="/data"
        hint="A folder in the container that holds only data. Orcargo keeps it in a volume, with a backup before every new version. Without it there is no backup, and the data is gone with every new version."
        maxLength={200}
        required={keeps}
        data-first={first}
      />
      <Field
        {...PLAIN}
        label="Command before a start (optional)"
        value={entries.before}
        onChange={(event) => entries.setBefore(event.target.value)}
        placeholder="./migrate"
        hint={
          "Runs in the new version before it starts, such as a migration. Write no secret in it: use a variable of the app." +
          (code?.before ? codeWins : "")
        }
        maxLength={1000}
      />
      <Field
        {...PLAIN}
        label="Health page (optional)"
        value={entries.health}
        onChange={(event) => entries.setHealth(event.target.value)}
        placeholder="3000/health"
        hint={
          "The port and path of a page that answers while the app works." +
          (code?.health ? codeWins : "")
        }
        maxLength={210}
      />
    </>
  );
}

/** What happens to the version that runs, once a new one is built. */
export function UntilItIsBuilt({ entries }: { entries?: Entries }) {
  return (
    <p className={s.quiet}>
      The version before goes on until the build is done.{" "}
      {!entries
        ? "Then Orcargo updates to the new one."
        : entries.data
          ? "Then Orcargo makes a backup and updates to the new one. If that fails, the version before runs again with the data of this backup."
          : "Then Orcargo updates to the new one, without a backup: it does not know where the app keeps its data. If that fails, the version before runs again."}
    </p>
  );
}

/** What the page shows of it. */
export interface Said extends Entries {
  /** What a move of the data was bringing when it was cut off. */
  moving: Entries | null;
  /** The answers of this version, or null when they could not be read. */
  code: { start: string | null; before: string | null; health: string | null } | null;
}

export const askEntries = (number: number) => send<Said>(`stacks/${number}/entries`, "GET");

const only = ({ data, before, health }: Entries): Entries => ({ data, before, health });

/** Begins to set them, and gives the number of the change. */
const setEntries = async (number: number, entries: Entries, was: Entries) =>
  (
    await send<{ id: number }>(`stacks/${number}/entries`, "POST", {
      entries: only(entries),
      was: only(was),
    })
  ).id;

function Answer({
  name,
  owner,
  code,
  none,
}: {
  name: string;
  owner?: string | null;
  code?: string | null;
  none?: string;
}) {
  const value = code ?? owner;
  return (
    <div>
      <dt>{name}</dt>
      <dd>
        {value ? <code>{value}</code> : none}
        {code ? <div className={s.quiet}>From the code</div> : null}
        {code && owner && owner !== code ? (
          <div className={s.quiet}>
            Yours, not used now: <code>{owner}</code>
          </div>
        ) : null}
      </dd>
    </div>
  );
}

/** What the app says about itself, on its page. */
export function SaidOfItself({
  look,
  onChange,
  onFinish,
}: {
  look: Look<Said>;
  onChange: () => void;
  onFinish: () => void;
}) {
  // What was seen before a look that failed can be old. Files that were changed by hand are said here too.
  if (look.problem) return <p className={s.quiet}>{look.problem}</p>;
  const now = look.seen?.value;
  if (!now) return null;
  if (now.moving) {
    return (
      <>
        <Callout tone="warn" title="The move of the data was cut off" role="status">
          The data of this app was on its way to a volume for <code>{now.moving.data}</code>. The
          app does not start until that is finished.
        </Callout>
        <div className={s.actions}>
          <Button tone="main" onClick={onFinish}>
            Finish the move…
          </Button>
        </div>
      </>
    );
  }
  return (
    <>
      <dl className={s.answers}>
        <Answer name="Data folder" owner={now.data} none="Not set: no backup is made" />
        {now.code?.start ? <Answer name="Start command" code={now.code.start} /> : null}
        <Answer
          name="Command before a start"
          owner={now.before}
          code={now.code?.before}
          none="None"
        />
        <Answer
          name="Health page"
          owner={now.health}
          code={now.code?.health}
          none="None: running is enough"
        />
      </dl>
      {now.code === null ? (
        <p className={s.quiet}>
          What the code says is not known: it is read from the built version, which is not here or
          cannot be read.
        </p>
      ) : null}
      <div className={s.actions}>
        <Button onClick={onChange}>{now.data ? "Change these…" : "Make new versions safe…"}</Button>
      </div>
    </>
  );
}

interface AWindow {
  number: number;
  name: string;
  onClose: () => void;
  onBegun: (id: number) => void;
}

export function FinishWindow({ number, name, now, onClose, onBegun }: AWindow & { now: Said }) {
  return (
    <ActWindow
      title={`Finish moving the data of ${name}?`}
      yes="Finish the move"
      onClose={onClose}
      work={async () => {
        const id = await setEntries(number, now.moving ?? now, now);
        onClose();
        onBegun(id);
      }}
    >
      <p>
        Orcargo looks where the data is now, brings it into the volume, and starts the app again if
        it ran before.
      </p>
    </ActWindow>
  );
}

/** Changes them. They are read when it opens, so it never begins with old ones. */
export function EntriesWindow(props: AWindow) {
  const look = useLook(() => askEntries(props.number), null);
  if (look.seen) return <EntriesForm {...props} now={look.seen.value} />;
  return (
    <Window title={`New versions of ${props.name}`} onClose={props.onClose}>
      <p className={s.quiet} role="status">
        {look.problem ?? "One moment…"}
      </p>
    </Window>
  );
}

function EntriesForm({ number, name, now, onClose, onBegun }: AWindow & { now: Said }) {
  // What the fields began with, also when it is read again while the window is open.
  const [was] = useState(now);
  const entries = useEntries(was);
  const { data, health } = entries.said;
  const moves = data !== null && data !== was.data;
  const asks = health !== null && health !== was.health && !now.code?.health;
  return (
    <ActWindow
      title={`New versions of ${name}`}
      yes="Save"
      onClose={onClose}
      work={async () => {
        const id = await setEntries(number, entries.said, was);
        onClose();
        onBegun(id);
      }}
    >
      <EntryFields entries={entries} code={now.code} first />
      {moves ? (
        <p className={s.quiet}>
          {was.data
            ? "The app is made anew with its volume at the new folder, so it stops for a moment."
            : "The app stops while its data moves into the volume, and starts again if it ran."}{" "}
          Orcargo asks before other files that the app wrote in its container go.
        </p>
      ) : null}
      {asks ? (
        <p className={s.quiet}>
          {now.code === null
            ? "If the code gives no health page, Orcargo asks for yours from now on, also of the version that runs."
            : "Orcargo asks for the health page from now on, also of the version that runs."}{" "}
          If this page is used and only the next version has it, the app shows as not healthy until
          then.
        </p>
      ) : null}
      {moves || asks ? null : (
        <p className={s.quiet}>
          The next version uses these where its code gives none. Nothing that runs stops now.
        </p>
      )}
    </ActWindow>
  );
}
