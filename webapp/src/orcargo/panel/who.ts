import type { Asker } from "./types";

/** Who did something, in words. */
export function who(by: Asker | null): string {
  switch (by?.kind) {
    case "person":
      return by.name;
    case "key":
      return `The key “${by.name}” of ${by.person}`;
    case "terminal":
      return by.key ? `The deploy key “${by.key}”` : `${by.user}, in a terminal`;
    case "web_key":
      return "The page of orcargo web";
    case "schedule":
      return "The schedule";
    case "commit":
      return "A new commit";
    default:
      return "Somebody unknown";
  }
}

/** The same inside a sentence: the name of a person stays as it is written. */
export function byWhom(by: Asker | null): string {
  const words = who(by);
  const named = by?.kind === "person" || (by?.kind === "terminal" && !by.key);
  return named ? words : words.charAt(0).toLowerCase() + words.slice(1);
}
