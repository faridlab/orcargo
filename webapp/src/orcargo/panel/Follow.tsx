import { Callout } from "@/components/page/Callout";
import { type Stack, send } from "../api";
import s from "../page.module.css";
import { Button, When } from "../parts";
import { ActWindow } from "./ActWindow";
import type { GitNow } from "./Git";

/** Whether new commits of an app go live by themselves. */
export interface Following {
  state: "off" | "on" | "not_yet" | "paused" | "waits";
  /** The version that somebody went back to, and when, while that pauses it. */
  version: string | null;
  since: number | null;
  /** What has to end first. */
  why: string | null;
}

const WHO = "Whoever may push to the branch then decides what runs here.";

/** The choice in the window of a new app. */
export function FollowBox({
  checked,
  onChange,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className={s.pick}>
      <input
        type="checkbox"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
      />
      <span>
        <strong>New commits go live by themselves</strong>
        <span className={s.quiet}>
          Orcargo looks every minute once the first version runs. {WHO}
        </span>
      </span>
    </label>
  );
}

function said({ state, version, since, why }: Following) {
  switch (state) {
    case "on":
      return [
        "New commits go live by themselves.",
        "Orcargo looks every minute. One that does not work is tried once, and shown under Problems.",
      ];
    case "not_yet":
      return [
        "New commits go live by themselves once a first version runs.",
        "Build the newest commit to start it.",
      ];
    case "paused":
      return [
        "New commits wait.",
        <>
          Somebody went back to {version}
          {since === null ? null : (
            <>
              , <When at={since} />
            </>
          )}
          . It goes on when you switch it on again or start a newer version.
        </>,
      ];
    case "waits":
      return ["New commits wait.", why];
    default:
      return [
        "New commits do not go live by themselves.",
        "A new version starts when somebody builds it.",
      ];
  }
}

/** How it is now, on the card of the code. */
export function FollowNow({
  following,
  onChange,
}: {
  following: Following | null;
  onChange: () => void;
}) {
  const [title, more] = following ? said(following) : [];
  return (
    <>
      {following ? (
        <p className={s.keptNow}>
          <strong>{title}</strong>
          <span>{more}</span>
        </p>
      ) : (
        <Callout tone="warn" title="The choice about new commits cannot be read" role="status">
          No commit goes live by itself now. Choose again to set it.
        </Callout>
      )}
      <div className={s.actions}>
        <Button onClick={onChange}>
          {following && isOn(following) ? "Switch this off…" : "Switch this on…"}
        </Button>
      </div>
    </>
  );
}

/** A pause is ended by switching it on, so there it counts as off. */
export const isOn = ({ state }: Following) =>
  state === "on" || state === "not_yet" || state === "waits";

export function FollowWindow({
  stack,
  git,
  onClose,
  onSet,
}: {
  stack: Stack;
  git: GitNow;
  onClose: () => void;
  onSet: () => void;
}) {
  const on = !(git.follow && isOn(git.follow));
  return (
    <ActWindow
      title={
        on
          ? `Let new commits of ${stack.name} go live by themselves?`
          : `Start new versions of ${stack.name} by hand only?`
      }
      yes={on ? "Switch on" : "Switch off"}
      onClose={onClose}
      work={async () => {
        await send(`stacks/${stack.number}/follow`, "POST", { on });
        onSet();
        onClose();
      }}
    >
      {on ? (
        <ul className={s.points}>
          <li>
            Orcargo looks every minute for a new commit on{" "}
            {git.branch ? (
              <>
                the branch <code>{git.branch}</code>
              </>
            ) : (
              "the main branch"
            )}
            , builds it and updates the app. The app may stop for a moment.
          </li>
          <li>
            <strong>{WHO}</strong>
          </li>
          <li>When a new version does not work, the one before starts again.</li>
        </ul>
      ) : (
        <p>This changes nothing that runs. A new version starts when somebody builds it.</p>
      )}
    </ActWindow>
  );
}
