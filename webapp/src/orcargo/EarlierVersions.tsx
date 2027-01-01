import { useEffect, useRef, useState } from "react";
import { Callout } from "@/components/page/Callout";
import { Card } from "@/components/page/Card";
import { api, type EarlierVersion, type Order, type Stack, type VersionSource } from "./api";
import s from "./page.module.css";
import { ActWindow } from "./panel/ActWindow";
import { Field } from "./panel/fields";
import { Button, moment, Sentence, When } from "./parts";
import { useLook } from "./useLook";

/**
 * The last versions of an app made in the panel, and going back to one of them without a build. What becomes of
 * the data is chosen each time; only an owner may put older data in its place, as that loses what is newer.
 */
export function EarlierVersions({
  number,
  stack,
  changed,
  mayRestore,
  running,
  held,
  onOrder,
}: {
  number: number;
  stack: Stack;
  /** Another value after a change of the app ended: another version may be in use. */
  changed: unknown;
  mayRestore: boolean;
  /** A change is under way. It is not settled yet, and that is no problem to tell about. */
  running: boolean;
  /** Nothing can be started now. */
  held: boolean;
  onOrder: (order: Order) => Promise<void>;
}) {
  // The list is the answer of programs, so it is not asked for again and again.
  const look = useLook(() => api.versions(number), null);
  const again = look.again;
  const known = useRef(changed);
  useEffect(() => {
    if (changed === known.current) return;
    known.current = changed;
    again();
  }, [changed, again]);
  const [chosen, setChosen] = useState<EarlierVersion | null>(null);
  const list = look.seen?.value;
  if (!list) {
    // When nobody answers, the page says so already.
    return look.problem && look.status !== null ? (
      <Card title="Earlier versions">
        <p role="alert">The earlier versions could not be listed now. {look.problem}</p>
      </Card>
    ) : null;
  }
  return (
    <Card title="Earlier versions">
      <div className={s.form}>
        {list.source ? (
          <p className={s.quiet}>
            Version {list.version} is in use. <Source one={list.source} />
          </p>
        ) : null}
        {list.earlier.length === 0 ? (
          <p className={s.quiet}>
            No other version ran here yet. After an update, the last five stay here to go back to.
          </p>
        ) : (
          <p className={s.quiet}>
            The app can go back to one of these without a new build.
            {list.source ? null : ` Version ${list.version} is in use.`}
          </p>
        )}
        {list.blocked && list.earlier.length > 0 && !running ? (
          <Callout tone="warn" title="Nobody can go back now" role="status">
            <Sentence>{list.blocked}</Sentence>
          </Callout>
        ) : null}
        {list.earlier.length > 0 ? (
          <ul className={s.restoreRows} aria-label="Earlier versions">
            {list.earlier.map((one) => (
              <li key={one.version}>
                <div>
                  <strong>{one.version}</strong>
                  {one.source ? <Source one={one.source} /> : null}
                  {one.started === null ? null : (
                    <span className={s.quiet}>
                      Last started <When at={one.started} />
                    </span>
                  )}
                  {list.data ? (
                    <span className={s.quiet}>
                      {one.backup === null ? (
                        "No backup from this version"
                      ) : (
                        <>
                          Newest backup from it: <When at={one.backup} />
                        </>
                      )}
                    </span>
                  ) : null}
                  {one.refused && !list.blocked ? (
                    <span className={s.quiet}>
                      Cannot start again: <Sentence>{one.refused}</Sentence>
                    </span>
                  ) : null}
                </div>
                {!one.refused && !list.blocked ? (
                  <Button
                    disabled={held}
                    aria-label={`Go back to version ${one.version}`}
                    onClick={() => setChosen(one)}
                  >
                    Go back…
                  </Button>
                ) : null}
              </li>
            ))}
          </ul>
        ) : null}
        {look.problem ? (
          <p className={s.quiet} role="alert">
            This may be out of date. {look.problem}
          </p>
        ) : null}
      </div>
      {chosen ? (
        <GoBack
          stack={stack}
          now={list.version}
          to={chosen}
          data={list.data}
          mayRestore={mayRestore}
          onClose={() => setChosen(null)}
          onOrder={async (order) => {
            await onOrder(order);
            setChosen(null);
          }}
        />
      ) : null}
    </Card>
  );
}

function Source({ one }: { one: VersionSource }) {
  return (
    <span className={s.quiet}>
      Made from{" "}
      {"commit" in one ? (
        <>
          <code>{one.commit.slice(0, 7)}</code>
          {one.title ? ` ${one.title}` : null}
        </>
      ) : (
        one.file
      )}
    </span>
  );
}

function GoBack({
  stack,
  now,
  to,
  data,
  mayRestore,
  onClose,
  onOrder,
}: {
  stack: Stack;
  now: string;
  to: EarlierVersion;
  data: boolean;
  mayRestore: boolean;
  onClose: () => void;
  onOrder: (order: Order) => Promise<void>;
}) {
  // Nothing is chosen for the person: either answer can be the wrong one.
  const [then, setThen] = useState<"keep" | "restore" | null>(null);
  const [name, setName] = useState("");
  const [without, setWithout] = useState(false);
  const made = to.backup;
  const restores = then === "restore" && made !== null;
  const whyNot =
    made === null
      ? "Not possible: there is no backup from this version."
      : mayRestore
        ? null
        : "Only an owner can do this, because everything written since then is lost.";
  const order = (): Order => {
    if (!data) return { do: "back_to", version: to.version };
    if (!restores) return { do: "back_to", version: to.version, data: "keep" };
    return {
      do: "back_to",
      version: to.version,
      data: { restore: { made, name, ...(without ? { without_backup: true as const } : {}) } },
    };
  };
  return (
    <ActWindow
      title={`Go back to ${to.version}?`}
      yes={
        !restores ? "Go back" : without ? "Go back, lose what is newer" : "Back up, then go back"
      }
      danger
      onClose={onClose}
      work={() => onOrder(order())}
    >
      <p>
        The app stops for a moment, and {to.version} starts in the place of {now}. Nothing is built
        again.
      </p>
      {to.source ? (
        <p className={s.quiet}>
          <Source one={to.source} />
        </p>
      ) : null}
      {data ? (
        <fieldset className={s.choices}>
          <legend>Later versions may have changed the data. What should happen to it?</legend>
          <label className={s.pick}>
            <input
              type="radio"
              name="data"
              checked={then === "keep"}
              onChange={() => setThen("keep")}
              required
            />
            <span>
              <strong>Keep the data as it is now</strong>
              <span className={s.quiet}>
                Nothing is lost. If {to.version} does not work with it, {now} starts again by
                itself.
              </span>
            </span>
          </label>
          <label className={s.pick}>
            <input
              type="radio"
              name="data"
              checked={then === "restore"}
              onChange={() => setThen("restore")}
              disabled={whyNot !== null}
              required
            />
            <span>
              <strong>
                {made === null ? (
                  "Put older data back"
                ) : (
                  <>
                    Put the data of <When at={made} /> back
                  </>
                )}
              </strong>
              <span className={s.quiet}>
                {whyNot ?? "From the newest backup that was made while this version ran."}
              </span>
            </span>
          </label>
        </fieldset>
      ) : (
        <p className={s.quiet}>
          Orcargo makes no backup of this app, so its data stays as it is now. Later versions may
          have changed it. If {to.version} does not work with it, {now} starts again by itself.
        </p>
      )}
      {restores ? (
        <>
          <Callout tone="bad" title={`Everything written since ${moment(made)} is lost`}>
            {without
              ? "No backup of the data as it is now is made first. What is newer is lost for good."
              : "Orcargo first backs up the data as it is now. If that fails, nothing is changed. When the version does not start on the older data, you decide how to go on."}
          </Callout>
          <label className={`${s.check} ${s.pledge}`}>
            <input
              type="checkbox"
              checked={without}
              onChange={(event) => setWithout(event.target.checked)}
            />
            <span>Go without the backup, because it cannot be made.</span>
          </label>
          <Field
            label={`Type ${stack.name} to confirm`}
            value={name}
            onChange={(event) => setName(event.target.value)}
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="off"
            spellCheck={false}
            required
          />
        </>
      ) : null}
    </ActWindow>
  );
}
