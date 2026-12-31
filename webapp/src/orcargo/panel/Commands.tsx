import { IconCopy, IconSearch } from "@tabler/icons-react";
import { useState } from "react";
import s from "../page.module.css";
import { Button, PageHead, Words } from "../parts";
import list from "./commands.json";

type Command = {
  name: string;
  group: string;
  place: string;
  /** Whether it can change anything. */
  changes: boolean;
  examples: { run: string; about: string }[];
  options: { name: string; about: string }[];
};

/** Made from the command line itself; a test of the program holds the two together. */
const all: Command[] = list;

const GROUPS: Record<string, string> = {
  inspect: "Inspect",
  release: "Release and recovery",
  manage: "Workspace and administration",
  names: "Addresses",
};

/** Where a command is run. */
const PLACES: Record<string, string> = {
  stack: "Run it on the machine of the stack",
  project: "Run it in the project, on your computer",
  panel: "Run it on the machine of the panel",
};

/** The screens that do the same as a command, by its name. */
const SCREENS: Record<string, { panel: string; screen: string }> = {
  "": { panel: "Workspace", screen: "stacks" },
  status: { panel: "Stacks", screen: "stacks" },
  check: { panel: "Stacks", screen: "stacks" },
  history: { panel: "Activity", screen: "activity" },
  disk: { panel: "Disk", screen: "disk" },
  watch: { panel: "Problems", screen: "problems" },
  deploy: { panel: "Workspace", screen: "stacks" },
  stacks: { panel: "Stacks", screen: "stacks" },
  "gateway status": { panel: "Addresses", screen: "addresses" },
};

export function CopyCommand({ command }: { command: string }) {
  const [state, setState] = useState<"ready" | "copied" | "failed">("ready");
  const template = /<[^>]+>/.test(command);
  const words = state === "copied" ? "Copied" : template ? "Copy template" : "Copy";
  async function copy() {
    try {
      await navigator.clipboard.writeText(command);
      setState("copied");
    } catch {
      setState("failed");
    }
  }
  return (
    <div className={s.commandLine}>
      <code>{command}</code>
      <Button onClick={() => void copy()} aria-label={`${words}: ${command}`}>
        <IconCopy size={15} aria-hidden />
        {words}
      </Button>
      <span role="status" className={state === "failed" ? s.quiet : s.hidden}>
        {state === "failed"
          ? "Clipboard unavailable. Select the command to copy it."
          : state === "copied"
            ? "Copied"
            : ""}
      </span>
    </div>
  );
}

export const shellArgument = (value: string) =>
  /^[a-z0-9_.-]+$/i.test(value) ? value : `'${value.replaceAll("'", "'\\''")}'`;

export function Commands({
  environments,
  workspace,
}: {
  /** Those of the workspace, else those of the stacks of the list. */
  environments: string[];
  /** Whether the panel has a workspace to open: a shared one has none. */
  workspace: boolean;
}) {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState("");
  const environment = environments.includes(selected) ? selected : "";
  const terms = query.toLowerCase().trim().split(/\s+/);
  const matches = Object.entries(GROUPS).map(([group, title]) => ({
    title,
    commands: all.filter((one) => {
      const words = [
        title,
        PLACES[one.place],
        ...one.examples.flatMap(({ run, about }) => [`orcargo ${run}`, about]),
        ...one.options.flatMap(({ name, about }) => [name, about]),
      ]
        .join(" ")
        .toLowerCase();
      return one.group === group && terms.every((term) => words.includes(term));
    }),
  }));
  const filled = (run: string) =>
    `orcargo ${environment ? run.replace("<environment>", () => shellArgument(environment)) : run}`.trimEnd();
  return (
    <>
      <PageHead title="Commands" />
      <div className={s.commandFilters}>
        <label className={s.commandSearch}>
          <span>Find a command</span>
          <span>
            <IconSearch size={18} aria-hidden />
            <input type="search" value={query} onChange={(event) => setQuery(event.target.value)} />
          </span>
        </label>
        {environments.length ? (
          <label className={s.field}>
            <span>Environment</span>
            <select value={environment} onChange={(event) => setSelected(event.target.value)}>
              <option value="">Choose an environment</option>
              {environments.map((name) => (
                <option key={name}>{name}</option>
              ))}
            </select>
          </label>
        ) : null}
      </div>
      {matches.every(({ commands }) => commands.length === 0) ? (
        <p role="status">No commands match your search.</p>
      ) : null}
      {matches
        .filter(({ commands }) => commands.length > 0)
        .map(({ title, commands }) => (
          <section className={s.commandGroup} key={title} aria-label={title}>
            <h2>{title}</h2>
            <ul>
              {commands.map(({ name, place, changes, examples, options }) => {
                const link = SCREENS[name];
                return (
                  <li key={name}>
                    {examples.map(({ run, about }) => (
                      <div key={run}>
                        <CopyCommand command={filled(run)} />
                        <p>
                          <Words>{about}</Words>
                        </p>
                      </div>
                    ))}
                    <p className={s.quiet}>
                      {PLACES[place]}
                      {place === "stack" && options.some((option) => option.name === "--server")
                        ? ", or with --server on your computer"
                        : ""}
                      . {changes ? "It can make changes." : "It changes nothing."}
                    </p>
                    {link && (workspace || link.panel !== "Workspace") ? (
                      <a className={s.alertLink} href={`#/${link.screen}`}>
                        Open {link.panel}
                      </a>
                    ) : null}
                    {options.length > 0 ? (
                      <details className={s.more}>
                        <summary>Options of {`orcargo ${name}`}</summary>
                        <dl className={s.commandOptions}>
                          {options.map((option) => (
                            <div key={option.name}>
                              <dt>
                                <code>{option.name}</code>
                              </dt>
                              <dd>
                                <Words>{option.about}</Words>
                              </dd>
                            </div>
                          ))}
                        </dl>
                      </details>
                    ) : null}
                  </li>
                );
              })}
            </ul>
          </section>
        ))}
    </>
  );
}
