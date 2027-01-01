import { useEffect, useId, useRef, useState } from "react";
import { Callout } from "@/components/page/Callout";
import { send } from "../api";
import s from "../page.module.css";
import { Button, State } from "../parts";
import { useLook } from "../useLook";
import { ago } from "./Disk";
import { Field } from "./fields";
import { type Connection, GitHubLink } from "./GitHub";

export interface Repository {
  id: number;
  name: string;
  private: boolean;
  branch: string;
  pushed: number | null;
}

interface Repositories {
  installed: boolean;
  repositories: Repository[];
  more: boolean;
}

const SHOWN = 50;

export function GitHubRepositories({
  connection,
  selected,
  onPick,
  onMissing,
}: {
  connection: Connection;
  selected: Repository | null;
  onPick: (repository: Repository) => void;
  onMissing: (repository: null) => void;
}) {
  const look = useLook(
    () => send<Repositories>(`github/${connection.number}/repositories`, "GET"),
    null,
  );
  const latest = useRef(look.again);
  latest.current = look.again;
  useEffect(() => {
    const refresh = () => latest.current();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, []);

  const [search, setSearch] = useState("");
  const group = useId();
  const answer = look.seen?.value;
  useEffect(() => {
    if (
      selected &&
      (look.problem ||
        (answer &&
          (!answer.installed || !answer.repositories.some((repo) => repo.id === selected.id))))
    ) {
      onMissing(null);
    }
  }, [answer, look.problem, onMissing, selected]);

  if (look.problem) {
    return (
      <Callout
        tone="bad"
        title="Could not read the repositories"
        role="alert"
        action={<Button onClick={look.again}>Try again</Button>}
      >
        <p>{look.problem}</p>
        {look.status === 404 || look.status === 422 ? (
          <p>
            <GitHubLink href={connection.install}>Choose repositories at GitHub</GitHubLink>
          </p>
        ) : null}
      </Callout>
    );
  }
  if (!answer)
    return (
      <p className={s.quiet} role="status">
        Reading repositories…
      </p>
    );
  if (!answer.installed) {
    return (
      <Callout tone="warn" title="The GitHub App is not installed yet" role="status">
        <GitHubLink href={connection.install}>Choose repositories at GitHub</GitHubLink>
      </Callout>
    );
  }
  const matching = answer.repositories.filter((repo) =>
    repo.name.toLowerCase().includes(search.trim().toLowerCase()),
  );
  const shown = matching.slice(0, SHOWN);
  return (
    <>
      <Field
        label="Find a repository"
        type="search"
        autoComplete="off"
        value={search}
        onChange={(event) => setSearch(event.target.value)}
      />
      {shown.length ? (
        <fieldset className={`${s.choices} ${s.githubWords}`}>
          <legend>Repository</legend>
          <div className={s.githubRepositories}>
            {shown.map((repo) => (
              <label key={repo.id} className={s.pick}>
                <input
                  type="radio"
                  name={group}
                  aria-labelledby={`${group}-repo-${repo.id}`}
                  aria-describedby={`${group}-pushed-${repo.id}`}
                  checked={selected?.id === repo.id}
                  onChange={() => onPick(repo)}
                />
                <span>
                  <strong id={`${group}-repo-${repo.id}`}>{repo.name}</strong>
                  <span className={s.quiet} id={`${group}-pushed-${repo.id}`}>
                    {repo.private ? <State>private</State> : null}{" "}
                    {repo.pushed === null
                      ? "No push date"
                      : `Pushed ${ago(Date.now() / 1000 - repo.pushed)}`}
                  </span>
                </span>
              </label>
            ))}
          </div>
        </fieldset>
      ) : (
        <p className={s.quiet} role="status">
          No repositories found.
        </p>
      )}
      {matching.length > SHOWN ? (
        <p className={s.quiet} role="status">
          Showing the first 50. Type to find others.
        </p>
      ) : null}
      {selected && !shown.some((repo) => repo.id === selected.id) ? (
        <p className={s.quiet} role="status">
          Selected repository: {selected.name}
        </p>
      ) : null}
      {answer.more ? (
        <p className={s.quiet}>GitHub has more repositories than this list can show.</p>
      ) : null}
      <p className={s.quiet}>
        <GitHubLink href={connection.install}>Repository not here?</GitHubLink>
      </p>
    </>
  );
}
