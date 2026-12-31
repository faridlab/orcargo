import { useState } from "react";
import { Callout } from "@/components/page/Callout";
import { type Stack, send } from "../api";
import s from "../page.module.css";
import { Button, Copy, Window, Words } from "../parts";
import { useLook } from "../useLook";
import { ActWindow } from "./ActWindow";
import { SecretField } from "./fields";

interface Reached {
  /** One for each public name of the app. */
  addresses: string[];
  /** What has to be there before a message gets through. */
  missing: string[];
}

type Act = "set" | "secret" | "token" | "off";

/** Where the Git server says that there is a new commit, on the card of the code. */
export function Webhook({ stack, following }: { stack: Stack; following: boolean }) {
  const path = `stacks/${stack.number}/webhook`;
  // What is missing is often mended in a terminal beside this page.
  const look = useLook(() => send<{ webhook: Reached | null }>(path, "GET"), 30_000);
  const [act, setAct] = useState<Act | null>(null);
  const [secret, setSecret] = useState<string | null>(null);
  const close = () => setAct(null);
  if (look.problem) {
    return (
      <Callout tone="warn" title="Its webhook is not known now" role="status">
        {look.problem}
      </Callout>
    );
  }
  if (!look.seen) return null;
  const { webhook } = look.seen.value;
  // Nobody needs one while a commit starts nothing.
  if (!webhook && !following) return null;
  const work = async (body: object) => {
    const made = await send<{ secret: string | null }>(path, "POST", body);
    look.again();
    setSecret(made.secret);
    close();
  };
  return (
    <>
      <p className={s.keptNow}>
        <strong>{webhook ? "It has a webhook." : "It has no webhook."}</strong>
        <span>
          {!webhook
            ? "With one the Git server says when there is a new commit, and Orcargo looks within seconds."
            : following
              ? "Orcargo looks as soon as the Git server says that there is a new commit."
              : "Its messages start nothing while new commits do not go live by themselves."}
        </span>
      </p>
      {webhook ? <Ways webhook={webhook} /> : null}
      <div className={s.actions}>
        {webhook ? (
          <>
            <Button onClick={() => setAct("token")}>Enter a GitLab token…</Button>
            <Button onClick={() => setAct("secret")}>New secret…</Button>
            <Button onClick={() => setAct("off")}>Remove the webhook…</Button>
          </>
        ) : (
          <Button onClick={() => setAct("set")}>Set up a webhook…</Button>
        )}
      </div>
      {act === "token" ? (
        <TokenWindow stack={stack} onClose={close} work={work} />
      ) : act ? (
        <SureWindow act={act} stack={stack} onClose={close} work={work} />
      ) : secret ? (
        <SecretWindow
          stack={stack}
          secret={secret}
          webhook={webhook}
          onClose={() => setSecret(null)}
        />
      ) : null}
    </>
  );
}

function Ways({ webhook }: { webhook: Reached }) {
  return (
    <>
      {webhook.addresses.map((address) => (
        <Copy key={address} label="Address of the webhook" value={address} long />
      ))}
      {webhook.missing.length ? (
        <Callout tone="warn" title="No message gets through yet. It needs:" role="status">
          <ul className={s.points}>
            {webhook.missing.map((one) => (
              <li key={one}>
                <Words>{one}</Words>
              </li>
            ))}
          </ul>
        </Callout>
      ) : null}
    </>
  );
}

interface Asked {
  stack: Stack;
  onClose: () => void;
  work: (body: object) => Promise<void>;
}

function SureWindow({ act, stack, onClose, work }: Asked & { act: Exclude<Act, "token"> }) {
  const [title, yes, about] = {
    set: [
      `Set up a webhook for ${stack.name}?`,
      "Set up",
      "Orcargo makes an address on the public name of the app, and a secret. A message there only makes Orcargo look at the Git server itself: nothing else in it is used.",
    ],
    secret: [
      `Give the webhook of ${stack.name} a new secret?`,
      "Make a new secret",
      "Messages signed with its present secret or token are refused at once. The address stays the same.",
    ],
    off: [
      `Remove the webhook of ${stack.name}?`,
      "Remove",
      "Its address stops answering. Where new commits go live by themselves, Orcargo still looks every minute.",
    ],
  }[act];
  return (
    <ActWindow
      title={title}
      yes={yes}
      danger={act === "off"}
      onClose={onClose}
      work={() => work({ on: act !== "off" })}
    >
      <p>{about}</p>
    </ActWindow>
  );
}

function TokenWindow({ stack, onClose, work }: Asked) {
  const [token, setToken] = useState("");
  return (
    <ActWindow
      title={`Enter the GitLab token of ${stack.name}`}
      yes="Save the token"
      onClose={onClose}
      work={() => work({ on: true, token: token.trim() })}
    >
      <p>
        GitLab 19.0 or newer makes a signing token itself. Add a webhook with the address of this
        app there, for push events, and copy its signing token.
      </p>
      <SecretField
        label="Signing token"
        hint="It begins with whsec_ and replaces the secret that it has now."
        autoComplete="off"
        required
        value={token}
        onChange={(event) => setToken(event.target.value)}
      />
    </ActWindow>
  );
}

function SecretWindow({
  stack,
  secret,
  webhook,
  onClose,
}: {
  stack: Stack;
  secret: string;
  webhook: Reached | null;
  onClose: () => void;
}) {
  return (
    <Window
      title={`The webhook of ${stack.name}`}
      onClose={onClose}
      footer={
        <Button tone="main" onClick={onClose}>
          I have copied it
        </Button>
      }
    >
      <div className={s.form}>
        <Copy label="Secret" value={secret} long />
        <p>
          <strong>The secret is not shown again.</strong>
        </p>
        {webhook ? <Ways webhook={webhook} /> : null}
        <ul className={s.points}>
          <li>
            <strong>GitHub, Gitea or Forgejo:</strong> add a webhook to the repository with the
            address and this secret, for pushes only.
          </li>
          <li>
            <strong>GitLab</strong> makes a token itself. Give it only the address, then enter its
            token here.
          </li>
        </ul>
      </div>
    </Window>
  );
}
