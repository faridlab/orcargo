/** A link that works once, and brought somebody here. */
export interface Arrival {
  kind: "setup" | "link";
  code: string;
}

let arrival: Arrival | null = null;

interface GitHubCode {
  code: string;
  state: string;
}

let githubCode: GitHubCode | "invalid" | null = null;
const GITHUB_PARAMS = ["code", "state", "github", "installation_id", "setup_action"];
const GITHUB_CODE = /^[A-Za-z0-9_-]{1,200}$/;

/** GitHub returns in the same tab. Sign-in uses this page, so the code can stay in memory. */
function takeGitHub(): void {
  const query = new URLSearchParams(location.search);
  if (!GITHUB_PARAMS.some((param) => query.has(param))) return;
  const [code] = query.getAll("code");
  const [state] = query.getAll("state");
  const callback = code !== undefined || state !== undefined;
  const installed = query.get("github") === "installed";
  githubCode =
    code &&
    state &&
    query.getAll("code").length === 1 &&
    query.getAll("state").length === 1 &&
    GITHUB_CODE.test(code) &&
    GITHUB_CODE.test(state)
      ? { code, state }
      : callback
        ? "invalid"
        : null;
  for (const param of GITHUB_PARAMS) query.delete(param);
  const rest = query.toString();
  const hash = callback || installed ? "#/settings/github" : location.hash;
  history.replaceState(null, "", `${location.pathname}${rest ? `?${rest}` : ""}${hash}`);
}

export function takeGitHubCode(): GitHubCode | "invalid" | null {
  const code = githubCode;
  githubCode = null;
  return code;
}

/**
 * Takes the code of a link out of the address at once, where a screenshot or the history of the browser would
 * keep it. It is held by the page only, and stored nowhere: the tab remembers only that such a form was open.
 */
export function takeCode(): void {
  takeGitHub();
  const given = new URLSearchParams(location.hash.slice(1));
  for (const kind of ["setup", "link"] as const) {
    const code = given.get(kind);
    if (code === null) continue;
    arrival = { kind, code };
    keepUnsent(kind);
    history.replaceState(null, "", location.pathname);
    return;
  }
}

export const arrived = () => arrival;

export function forgetArrival(): void {
  arrival = null;
  githubCode = null;
}

/** For the life of the tab, without the code: the kind of a link whose form was not sent. */
const UNSENT = "orcargo.unsent-link";

export function keepUnsent(kind: Arrival["kind"]): void {
  try {
    sessionStorage.setItem(UNSENT, kind);
  } catch {
    // A browser that keeps nothing shows the ordinary words after a reload.
  }
}

/** When the form was sent, or the link turned out not to work. */
export function dropUnsent(): void {
  try {
    sessionStorage.removeItem(UNSENT);
  } catch {
    // As above.
  }
}

export function unsentLink(): Arrival["kind"] | null {
  try {
    const kind = sessionStorage.getItem(UNSENT);
    return kind === "setup" || kind === "link" ? kind : null;
  } catch {
    return null;
  }
}
