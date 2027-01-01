import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { Callout } from "@/components/page/Callout";
import { Card } from "@/components/page/Card";
import { problemOf, Refused, send } from "../api";
import s from "../page.module.css";
import { Button, When, Window } from "../parts";
import { useLook } from "../useLook";
import { ActWindow } from "./ActWindow";
import { takeGitHubCode } from "./arrival";
import { Field } from "./fields";

export interface Connection {
  number: number;
  account: string;
  install: string;
  settings: string;
  since: number;
  apps: string[];
}

interface Finished {
  number: number;
  account: string;
  install: string;
}

export type GitHubReturn =
  | { kind: "finishing" }
  | { kind: "connected"; app: Finished }
  | { kind: "refused"; sentence: string };

export function connections() {
  return send<{ connections: Connection[] }>("github", "GET");
}

/** Only a link supplied by the panel API may send someone to GitHub. */
export function GitHubLink({
  href,
  button,
  children,
}: {
  href: string;
  button?: boolean;
  children: ReactNode;
}) {
  return href.startsWith("https://github.com/") ? (
    <a className={button ? s.button : s.alertLink} href={href} target="_blank" rel="noreferrer">
      {children}
    </a>
  ) : null;
}

function postManifest(action: string, manifest: string) {
  if (!action.startsWith("https://github.com/")) {
    throw new Refused(400, "Orcargo did not give a GitHub address. Try again.");
  }
  const form = document.createElement("form");
  form.method = "post";
  form.action = action;
  form.target = "_self";
  form.rel = "noreferrer";
  form.hidden = true;
  const input = document.createElement("input");
  input.type = "hidden";
  input.name = "manifest";
  input.value = manifest;
  form.append(input);
  document.body.append(form);
  try {
    form.submit();
  } finally {
    form.remove();
  }
}

/** Finish once after sign-in. The session sender asks for the password when GitHub needs confirmation. */
export function useGitHubReturn(owner: boolean) {
  const [result, setResult] = useState<GitHubReturn>();
  useEffect(() => {
    const code = takeGitHubCode();
    if (!owner || !code) return;
    if (code === "invalid") {
      setResult({ kind: "refused", sentence: "The link back from GitHub is invalid." });
      return;
    }
    setResult({ kind: "finishing" });
    void send<Finished>("github/finish", "POST", code)
      .then((app) => setResult({ kind: "connected", app }))
      .catch((error: unknown) => setResult({ kind: "refused", sentence: problemOf(error) }));
  }, [owner]);
  return [result, () => setResult(undefined)] as const;
}

export function GitHub({
  owner,
  focused,
  returned,
  onClear,
}: {
  owner: boolean;
  focused: boolean;
  returned?: GitHubReturn;
  onClear: () => void;
}) {
  const card = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!focused) return;
    card.current?.focus({ preventScroll: true });
    card.current?.scrollIntoView?.({ block: "start" });
  }, [focused]);

  return (
    <section ref={card} aria-label="GitHub" tabIndex={-1}>
      <Card title="GitHub">
        {owner ? (
          <GitHubOwner returned={returned} onClear={onClear} />
        ) : (
          <p className={s.quiet}>Only an owner can connect GitHub.</p>
        )}
      </Card>
    </section>
  );
}

function GitHubOwner({ returned, onClear }: { returned?: GitHubReturn; onClear: () => void }) {
  const look = useLook(connections, null);
  const again = useRef(look.again);
  again.current = look.again;
  const [connecting, setConnecting] = useState(false);
  const [removing, setRemoving] = useState<Connection>();
  const connected = returned?.kind === "connected" ? returned.app : undefined;
  const all = look.seen?.value.connections;
  useEffect(() => {
    if (connected) again.current();
  }, [connected]);

  return (
    <div className={`${s.form} ${s.githubWords}`}>
      {returned?.kind === "finishing" ? <p role="status">Connecting to GitHub…</p> : null}
      {connected ? (
        <Callout
          title={`Connected to ${connected.account}. One step left: choose the repositories.`}
          role="status"
          action={
            <GitHubLink href={connected.install} button>
              Choose repositories at GitHub
            </GitHubLink>
          }
        />
      ) : null}
      {returned?.kind === "refused" ? (
        <Callout tone="bad" title="GitHub could not be connected" role="alert">
          <p>{returned.sentence}</p>
          <div className={s.actions}>
            <Button onClick={() => setConnecting(true)}>Connect again</Button>
          </div>
        </Callout>
      ) : null}
      {look.problem ? (
        <Callout
          tone="bad"
          title="Could not read the GitHub connections"
          role="alert"
          action={<Button onClick={look.again}>Try again</Button>}
        >
          {look.problem}
        </Callout>
      ) : !all ? (
        <p className={s.quiet} role="status">
          Reading GitHub connections…
        </p>
      ) : (
        <>
          {all.length === 0 ? (
            <p>Connect GitHub to choose repositories for your apps from a list.</p>
          ) : (
            <ul className={s.githubConnections}>
              {all.map((connection) => (
                <li className={s.form} key={connection.number}>
                  <p>
                    <strong>{connection.account}</strong> · Connected <When at={connection.since} />
                  </p>
                  <p className={s.quiet}>
                    {connection.apps.length
                      ? `Used by ${connection.apps.join(", ")}.`
                      : "No apps use this connection."}
                  </p>
                  <div className={s.actions}>
                    {connected?.number !== connection.number ? (
                      <GitHubLink href={connection.install} button>
                        Choose repositories at GitHub
                      </GitHubLink>
                    ) : null}
                    <Button tone="risk" onClick={() => setRemoving(connection)}>
                      Remove…
                    </Button>
                  </div>
                </li>
              ))}
            </ul>
          )}
          {returned?.kind !== "refused" && returned?.kind !== "finishing" ? (
            <div className={s.actions}>
              <Button onClick={() => setConnecting(true)}>
                {all.length ? "Connect another account…" : "Connect GitHub…"}
              </Button>
            </div>
          ) : null}
        </>
      )}
      {connecting ? <ConnectWindow onClose={() => setConnecting(false)} /> : null}
      {removing ? (
        <RemoveWindow
          connection={all?.find((one) => one.number === removing.number) ?? removing}
          onClose={() => setRemoving(undefined)}
          onChange={look.again}
          onRemoved={() => {
            setRemoving(undefined);
            if (connected?.number === removing.number) onClear();
            look.again();
          }}
        />
      ) : null}
    </div>
  );
}

function ConnectWindow({ onClose }: { onClose: () => void }) {
  const [organization, setOrganization] = useState(false);
  const [name, setName] = useState("");
  const group = useId();
  return (
    <ActWindow
      title="Connect GitHub"
      yes="Continue to GitHub"
      onClose={onClose}
      work={async () => {
        const { action, manifest } = await send<{ action: string; manifest: string }>(
          "github/begin",
          "POST",
          { organization: organization ? name.trim() : null, origin: location.origin },
        );
        postManifest(action, manifest);
      }}
    >
      <fieldset className={s.choices}>
        <legend>Where to connect</legend>
        <label className={s.pick}>
          <input
            type="radio"
            name={group}
            checked={!organization}
            onChange={() => setOrganization(false)}
            data-first
          />
          My account
        </label>
        <label className={s.pick}>
          <input
            type="radio"
            name={group}
            checked={organization}
            onChange={() => setOrganization(true)}
          />
          An organization
        </label>
      </fieldset>
      {organization ? (
        <Field
          label="Organization name"
          value={name}
          onChange={(event) => setName(event.target.value)}
          required
        />
      ) : null}
      <div>
        <p>GitHub asks you to create a private App that may only read code.</p>
        <p>Then you choose the repositories it may read.</p>
      </div>
    </ActWindow>
  );
}

function RemoveWindow({
  connection,
  onClose,
  onChange,
  onRemoved,
}: {
  connection: Connection;
  onClose: () => void;
  onChange: () => void;
  onRemoved: () => void;
}) {
  const [conflict, setConflict] = useState<string>();
  const title = `Remove the GitHub connection for ${connection.account}?`;
  const named = (
    <p className={s.githubWords}>
      To delete the App itself, open its{" "}
      <GitHubLink href={connection.settings}>settings at GitHub</GitHubLink> and delete it there.
    </p>
  );
  const used = connection.apps.length ? `Used by ${connection.apps.join(", ")}.` : conflict;
  if (used) {
    return (
      <Window title={title} onClose={onClose}>
        <div className={`${s.form} ${s.githubWords}`}>
          <p>{used}</p>
          <p>Change where these apps get their code before removing this connection.</p>
          {named}
        </div>
      </Window>
    );
  }
  return (
    <ActWindow
      title={title}
      yes="Remove connection"
      danger
      onClose={onClose}
      work={async () => {
        try {
          await send(`github/${connection.number}`, "DELETE");
          onRemoved();
        } catch (error) {
          if (!(error instanceof Refused) || error.status !== 409) throw error;
          setConflict(problemOf(error));
          onChange();
        }
      }}
    >
      {named}
    </ActWindow>
  );
}
