import { useSyncExternalStore } from "react";

/**
 * Where in the panel the page is. It is the part of the address after `#/`, so a reload stays there and the
 * server is not told.
 */
export type Route =
  | { screen: "stacks" }
  | { screen: "stack"; number: number; change?: number }
  | { screen: "settings"; github?: boolean }
  | { screen: "environment"; name: string; part: EnvironmentPart; job?: number }
  | {
      screen: "addresses" | "disk" | "activity" | "problems" | "people" | "account" | "commands";
    };

/** The parts of the page of one environment; each has an address of its own. */
export const ENVIRONMENT_PARTS = ["overview", "services", "releases", "recovery"] as const;
export type EnvironmentPart = (typeof ENVIRONMENT_PARTS)[number] | "deploy";

/** The address of a part of an environment's page, or of one attempt on it. */
export function environmentPath(name: string, part: EnvironmentPart = "overview", job?: number) {
  const base = `environments/${encodeURIComponent(name)}`;
  if (part === "deploy") return `${base}/deploy/${job}`;
  return part === "overview" ? base : `${base}/${part}`;
}

function named(part: string): string | null {
  try {
    return decodeURIComponent(part);
  } catch {
    // Not a name that the page made: there is no such environment.
    return null;
  }
}

export function routeOf(hash: string): Route {
  const [first, second, third, fourth] = hash.replace(/^#\/?/, "").split("/");
  const name = first === "environments" && second ? named(second) : null;
  if (name !== null) {
    if (third === "deploy" && fourth && /^\d+$/.test(fourth)) {
      return { screen: "environment", name, part: "deploy", job: Number(fourth) };
    }
    const part = ENVIRONMENT_PARTS.find((one) => one === third) ?? "overview";
    return { screen: "environment", name, part };
  }
  if (first === "stacks" && second && /^\d+$/.test(second)) {
    const change =
      third === "change" && fourth && /^\d+$/.test(fourth) ? Number(fourth) : undefined;
    return { screen: "stack", number: Number(second), change };
  }
  switch (first) {
    case "settings":
      return second === "github" ? { screen: "settings", github: true } : { screen: "settings" };
    case "addresses":
    case "disk":
    case "activity":
    case "problems":
    case "people":
    case "account":
    case "commands":
      return { screen: first };
    default:
      return { screen: "stacks" };
  }
}

const listen = (changed: () => void) => {
  window.addEventListener("hashchange", changed);
  return () => window.removeEventListener("hashchange", changed);
};

export const useRoute = (): Route => routeOf(useSyncExternalStore(listen, () => location.hash));

export function go(path: string): void {
  location.hash = `#/${path}`;
}
