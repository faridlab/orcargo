import { useEffect, useRef, useState } from "react";
import { Callout } from "@/components/page/Callout";
import { Refused, send } from "../api";
import s from "../page.module.css";
import type { Following } from "./Follow";
import { Field, SecretField } from "./fields";

/** Where an app takes its code from. Never a token or the private half of its key. */
export interface GitNow {
  address: string;
  /** Null for the main one. */
  branch: string | null;
  /** The public half of the key of the app, for an address with SSH. */
  key: string | null;
  token: boolean;
  /** Whether new commits go live by themselves; null when that cannot be read. */
  follow: Following | null;
}

interface ServerKey {
  kind: string;
  fingerprint: string;
}

const PLAIN = {
  autoComplete: "off",
  autoCorrect: "off",
  autoCapitalize: "off",
  "data-1p-ignore": true,
  "data-lpignore": "true",
} as const;

/** The Git server of a window. A server with SSH shows its key first, and is used once the person agreed to it. */
export function useGit(now?: GitNow | null) {
  const [address, setAddress] = useState(now?.address ?? "");
  const [branch, setBranch] = useState(now?.branch ?? "");
  const [token, setToken] = useState("");
  const [seen, setSeen] = useState<{ address: string; key: ServerKey } | null>(null);
  const place = address.trim();
  const ssh = place !== "" && !/^https?:/i.test(place);
  const key = ssh && seen?.address === place ? seen.key : null;
  /** Does it with this place, or shows the key of the server and does nothing yet. */
  const use = async (what: (git: object) => Promise<void>) => {
    if (ssh && !key) {
      const { server } = await send<{ server: ServerKey | null }>("git/look", "POST", {
        address: place,
      });
      if (server) {
        setSeen({ address: place, key: server });
        return;
      }
    }
    try {
      await what({
        address: place,
        branch: branch.trim() || null,
        token: (!ssh && token.trim()) || null,
        fingerprint: key?.fingerprint ?? null,
      });
    } catch (error) {
      // The server may show another key by now: the next try looks at it again.
      if (error instanceof Refused && error.status === 409) setSeen(null);
      throw error;
    }
  };
  const keeps = now?.token === true && now.address === place;
  return { address, setAddress, branch, setBranch, token, setToken, ssh, key, keeps, use };
}

/** What the button of the window says. */
export const gitButton = (git: ReturnType<typeof useGit>, yes: string) =>
  git.ssh ? (git.key ? "Yes, it is the same" : "Look at the server") : yes;

export function GitFields({ git, first }: { git: ReturnType<typeof useGit>; first?: boolean }) {
  const shown = useRef<HTMLDivElement>(null);
  const fingerprint = git.key?.fingerprint;
  useEffect(() => {
    if (fingerprint) shown.current?.scrollIntoView?.({ block: "nearest" });
  }, [fingerprint]);
  return (
    <>
      <Field
        {...PLAIN}
        label="Address of the repository"
        value={git.address}
        onChange={(event) => git.setAddress(event.target.value)}
        hint="Such as git@git.example.com:team/blog.git or https://git.example.com/team/blog.git. Without a Dockerfile, Orcargo builds Node.js, Python, Go and static sites."
        maxLength={1000}
        required
        data-first={first}
      />
      <Field
        {...PLAIN}
        label="Branch (optional)"
        value={git.branch}
        onChange={(event) => git.setBranch(event.target.value)}
        hint="Empty for the main one."
        maxLength={1000}
      />
      {git.ssh ? (
        <p className={s.quiet}>
          The app gets a key of its own. If it is new, you add its public half to the repository
          afterwards.
        </p>
      ) : (
        <SecretField
          {...PLAIN}
          label="Token (optional)"
          value={git.token}
          onChange={(event) => git.setToken(event.target.value)}
          hint={
            git.keeps
              ? "Leave it empty to keep the one that the app has."
              : "Only for a private repository. Make one that may only read this repository."
          }
        />
      )}
      <p className={s.quiet}>
        Env files such as <code>.env</code> are left out of the build, and submodules are not
        fetched. Build only code that you trust.
      </p>
      <div ref={shown}>
        {git.key ? (
          <Callout tone="warn" title="Is this the right server?" role="status">
            It shows this {git.key.kind} key: <code>{git.key.fingerprint}</code>. Compare it with
            what the owner of the server says. GitHub, GitLab and others publish theirs.
          </Callout>
        ) : null}
      </div>
    </>
  );
}
