import { IconMail, IconSend, IconWebhook } from "@tabler/icons-react";
import { useId, useState } from "react";
import { Callout } from "@/components/page/Callout";
import { Card } from "@/components/page/Card";
import { send } from "../api";
import s from "../page.module.css";
import { Button, moment, State } from "../parts";
import { useLook } from "../useLook";
import { ActWindow } from "./ActWindow";
import { AlertWebhookWindow, ChatWindow, EmailWindow, TestResult, useTest } from "./AlertWindows";
import type { Me } from "./types";

interface DestinationNow {
  set: boolean;
  since?: number;
}

/** Which destinations are set, without their addresses or secrets. */
export interface AlertsNow extends DestinationNow {
  kind?: string;
  /** False when the stored chat cannot be opened with the key of this panel. */
  readable?: boolean;
  webhook?: DestinationNow;
  email?: DestinationNow;
}

const DESTINATIONS = [
  {
    name: "Telegram chat",
    Icon: IconSend,
    kind: "telegram",
    path: "alerts",
    success:
      "Look in the chat: a message from your bot that begins with “Orcargo” should be there now.",
    remove: "Remove the chat of the alerts?",
    stored: "The stored token and chat are deleted.",
    Setup: ChatWindow,
  },
  {
    name: "Webhook",
    Icon: IconWebhook,
    kind: "webhook",
    path: "alerts/webhook",
    success: "Look for the message in your receiver.",
    remove: "Remove the webhook of the alerts?",
    stored: "The stored address and secret are deleted.",
    Setup: AlertWebhookWindow,
  },
  {
    name: "Email",
    Icon: IconMail,
    kind: "email",
    path: "alerts/email",
    success: "Look for the message in the inbox.",
    remove: "Remove email alerts?",
    stored: "The stored email settings are deleted.",
    Setup: EmailWindow,
  },
] as const;

function Row({
  destination,
  now,
  broken,
  owner,
  othersSet,
  onChange,
}: {
  destination: (typeof DESTINATIONS)[number];
  now: DestinationNow | undefined;
  broken: boolean;
  owner: boolean;
  othersSet: boolean;
  onChange: () => void;
}) {
  const [open, setOpen] = useState<"set" | "remove" | null>(null);
  const heading = useId();
  const { name, Icon, path, success, remove, stored, Setup } = destination;
  const test = useTest(`${path}/test`);
  const close = () => setOpen(null);
  const refresh = () => {
    test.clear();
    onChange();
  };
  const set = now?.set === true;
  const works = set && !broken;
  const state = broken ? "broken" : set ? "set" : "unset";
  return (
    // biome-ignore lint/a11y/useSemanticElements: the heading names the destination and its actions
    <div className={s.destination} data-state={state} role="group" aria-labelledby={heading}>
      <span className={s.destinationIcon} aria-hidden>
        <Icon size={18} stroke={1.7} />
      </span>
      <div className={s.destinationWhat}>
        <h3 className={s.name} id={heading}>
          {name}
        </h3>
        <p className={s.destinationState}>
          {broken
            ? "Stored, but cannot be read"
            : !set
              ? "Not set"
              : now?.since === undefined
                ? "Is told"
                : `Is told since ${moment(now.since)}`}
        </p>
      </div>
      {owner ? (
        <div className={s.destinationActions}>
          {works ? (
            <Button aria-disabled={test.off} onClick={test.run}>
              {test.sending ? "Sending…" : "Send a test message"}
            </Button>
          ) : null}
          <Button tone={broken ? "main" : works ? "quiet" : "plain"} onClick={() => setOpen("set")}>
            {broken ? "Set them again…" : set ? "Replace…" : "Set up…"}
          </Button>
          {set ? (
            <Button tone="risk" onClick={() => setOpen("remove")}>
              Remove…
            </Button>
          ) : null}
        </div>
      ) : null}
      {/* What a test answered, and what is wrong, take the whole width under the row. */}
      <div className={s.destinationSays}>
        {broken ? (
          <Callout tone="bad" title="Nobody is told now" role="alert">
            A bot and a chat are stored, but they cannot be opened with the key of this panel.
            {owner ? " Set them again to repair it." : null}
          </Callout>
        ) : null}
        {owner && works && open !== "set" ? <TestResult test={test} success={success} /> : null}
      </div>
      {owner && open === "set" ? (
        <Setup replaces={set} onClose={close} onSet={refresh} test={test} success={success} />
      ) : null}
      {owner && open === "remove" ? (
        <ActWindow
          title={remove}
          yes="Remove"
          danger
          onClose={close}
          work={async () => {
            await send(path, "DELETE");
            close();
            refresh();
          }}
        >
          <p>
            {othersSet
              ? "The other alert settings stay as they are."
              : "The apps are watched on and Problems keeps showing what is wrong, but nobody is told any more."}{" "}
            {stored}
          </p>
        </ActWindow>
      ) : null}
    </div>
  );
}

/** The destinations told of problems and changes in the apps made here. */
export function Alerts({ me }: { me: Me }) {
  const look = useLook(() => send<AlertsNow>("alerts", "GET"), 30_000);
  const now = look.seen?.value;
  const owner = me.role === "owner";
  const broken = now?.set === true && now.readable === false;
  const states = { telegram: now, webhook: now?.webhook, email: now?.email };
  const count = Object.values(states).filter((one) => one?.set).length;
  return (
    <Card
      title="Alerts"
      actions={
        now ? (
          <State tone={broken ? "crit" : count ? "good" : "neutral"}>
            {broken
              ? "Cannot be read"
              : count === 0
                ? "Nobody is told"
                : count === 1
                  ? "1 destination is told"
                  : `${count} destinations are told`}
          </State>
        ) : undefined
      }
    >
      <div className={s.form}>
        <p>
          Orcargo looks at every app that was made in this panel once a minute. It tells the
          destinations set here when a problem starts, when it is over, and when a change ends.
        </p>
        {look.problem ? (
          <Callout tone="bad" title="This may be out of date" role="alert">
            {look.problem}
          </Callout>
        ) : null}
        {now ? (
          <>
            {!count ? (
              <p>
                <strong>Nobody is told.</strong> The apps are watched all the same: the screen{" "}
                <a className={s.alertLink} href="#/problems">
                  Problems
                </a>{" "}
                shows what is wrong.
              </p>
            ) : null}
            <div className={s.destinations}>
              {DESTINATIONS.map((destination) => (
                <Row
                  key={destination.path}
                  destination={destination}
                  now={states[destination.kind]}
                  broken={destination.kind === "telegram" && broken}
                  owner={owner}
                  othersSet={count > 1}
                  onChange={look.again}
                />
              ))}
            </div>
            {!owner ? <p className={s.quiet}>An owner can set this.</p> : null}
          </>
        ) : look.problem ? null : (
          <p className={s.quiet} role="status">
            One moment…
          </p>
        )}
        <ul className={s.points}>
          <li>
            A problem that already existed when a destination was set is not sent there later. Only
            what starts after that is.
          </li>
          <li>
            A stack that was added in a terminal never uses these destinations: it has its own
            alerts, in the <code>watch</code> part of its orcargo.yaml.
          </li>
        </ul>
      </div>
    </Card>
  );
}
