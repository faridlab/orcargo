import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AT_ONCE, request, sendWith } from "../api";
import { Root } from "../Root";
import { deed } from "./Activity";
import { Alerts } from "./Alerts";
import { arrived, forgetArrival, takeCode, takeGitHubCode } from "./arrival";
import { ME_EVERY } from "./Panel";
import { routeOf } from "./route";
import { tagOf } from "./Stacks";
import type { Role } from "./session";

type Give = unknown | ((body: unknown) => unknown);
let server: Record<string, Give>;
let asked: { what: string; body: unknown; bearer: string | undefined }[];

const refused = (status: number, text: string, headers?: Record<string, string>) => () =>
  new Response(text, { status, headers });

const me = (role: Role, more: object = {}) => ({
  id: 1,
  name: "ann",
  role,
  authenticator: false,
  must_set_up: false,
  terminal_link_until: null,
  sessions: [{ id: 1, made: 100, seen: 100, current: true }],
  ...more,
});

const STACK = {
  number: 3,
  name: "shop",
  environment: "dev",
  version: "1.4.0",
  can_update: true,
  can_restore: false,
};
const REPORT = {
  name: "shop",
  environment: "dev",
  outcome: "ok",
  services: [
    {
      service: "app",
      container: "shop-app-1",
      version: "1.4.0",
      state: "running",
      health: "healthy",
      since: "Up 3 days",
      outcome: "ok",
    },
  ],
  findings: [],
};
const PEOPLE = [
  {
    id: 1,
    name: "ann",
    role: "admin",
    authenticator: false,
    invited: false,
    shut_out: false,
    seen: 100,
  },
  {
    id: 2,
    name: "bob",
    role: "owner",
    authenticator: true,
    invited: false,
    shut_out: false,
    seen: 100,
  },
  {
    id: 3,
    name: "cat",
    role: "operator",
    authenticator: false,
    invited: false,
    shut_out: false,
    seen: 100,
  },
  {
    id: 4,
    name: "new.one",
    role: "viewer",
    authenticator: false,
    invited: true,
    shut_out: false,
    seen: null,
  },
];

beforeEach(() => {
  // jsdom knows the element, not how it opens.
  HTMLDialogElement.prototype.showModal ??= function show(this: HTMLDialogElement) {
    this.open = true;
  };
  asked = [];
  server = {
    "GET hello": { mode: "people", setup: false },
    "GET me": me("viewer"),
    "GET stacks": [STACK],
    "GET stacks/3/status": REPORT,
    "GET stacks/3/usage": [],
    "GET stacks/3/history": { attempts: [] },
    "GET stacks/3/jobs": [],
    "GET stacks/3/job": {
      id: 0,
      title: "",
      started: 0,
      finished: null,
      running: false,
      question: null,
      lines: [],
      next: 0,
      problem: null,
    },
    "GET problems": [],
    "GET workspace": null,
    "GET activity": { entries: [], next: null, unread: [] },
    "GET people": PEOPLE,
    "GET keys": [],
    "GET alerts": { set: false },
    "GET copies": { set: false },
    "GET settings": { authenticator_required: false, would_stop: { people: 2, keys: 1 } },
    "GET github": { connections: [] },
  };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init: RequestInit) => {
      const path = url.replace("api/v1/", "").split("?")[0] ?? "";
      const what = `${init.method} ${path}`;
      const headers = init.headers as Record<string, string>;
      const file = init.body instanceof Blob;
      if (init.method !== "GET")
        expect(headers["Content-Type"]).toBe(file ? "application/zip" : "application/json");
      const body = file ? init.body : init.body ? JSON.parse(String(init.body)) : undefined;
      asked.push({ what, body, bearer: headers.Authorization?.replace("Bearer ", "") });
      const give = server[what];
      if (give === undefined) return new Response("there is nothing here", { status: 404 });
      const value = typeof give === "function" ? await give(body) : give;
      return value instanceof Response ? value : new Response(JSON.stringify(value));
    }),
  );
});

it("lists the environments of the workspace in short and leads into the page of each", async () => {
  server["GET workspace"] = {
    name: "Shop workspace",
    environments: [
      { name: "dev", stack: 3, server: null },
      {
        name: "production",
        stack: null,
        server: {
          address: "shop-server",
          folder: "/srv/shop",
          can_install: true,
          can_update: true,
        },
        deployment: { id: 45, title: "Deploy 1.2.0", running: false, failed: true },
      },
    ],
  };
  server["POST workspace/status"] = null;
  server["POST workspace/timeline"] = {
    observed: 1,
    server: "absent",
    reason: null,
    entries: [],
    recovery: null,
  };
  await signedIn("owner");
  const environments = await screen.findByRole("region", { name: "Workspace environments" });
  expect(within(environments).getByText("dev")).toBeTruthy();
  expect(within(environments).getByText("shop-server")).toBeTruthy();
  expect(within(environments).getByText("Server status not checked")).toBeTruthy();
  expect(within(environments).getByText(/Last deployment did not complete/)).toBeTruthy();
  expect(
    within(environments).getByRole("link", { name: "Open services" }).getAttribute("href"),
  ).toBe("#/stacks/3");
  // The card only links in: what was a row of buttons is the page of the environment.
  expect(within(environments).queryByRole("button")).toBeNull();
  expect(sent("POST workspace/status")).toHaveLength(0);
  fireEvent.click(within(environments).getByRole("link", { name: "Open production" }));
  await screen.findByRole("heading", { level: 1, name: "production" });
  expect(sent("POST workspace/status")).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "Check the server" }));
  const facts = within(await screen.findByLabelText("How production stands"));
  await waitFor(() => expect(facts.getAllByText("Nothing deployed").length).toBeGreaterThan(0));
  expect(sent("POST workspace/status")[0]?.body).toEqual({ environment: "production" });
  await screen.findByText("The server holds no history yet");

  // The readiness check of the files on the server is one click away, in its own window.
  server["POST workspace/check"] = {
    name: "shop",
    environment: "production",
    outcome: "warn",
    findings: [{ label: "ports", outcome: "warn", detail: "UDP ports could not be checked" }],
  };
  fireEvent.click(screen.getByRole("link", { name: "Services" }));
  fireEvent.click(await screen.findByRole("button", { name: "Run the readiness check" }));
  const check = await screen.findByRole("dialog", { name: "Deployment readiness" });
  await within(check).findByText("UDP ports could not be checked");
  expect(sent("POST workspace/check")[0]?.body).toEqual({ environment: "production" });
  expect(sent("POST workspace/deploy")).toHaveLength(0);
});

it("finds a terminal command and links to the matching panel screen", async () => {
  server["GET workspace"] = {
    name: "Shop workspace",
    environments: [{ name: "production", stack: null, server: null }],
  };
  await signedIn("owner", "#/commands");
  await screen.findByRole("heading", { name: "Commands" });
  fireEvent.change(screen.getByRole("searchbox", { name: "Find a command" }), {
    target: { value: "deploy follow" },
  });
  expect(screen.getByText("orcargo deploy --follow -e <environment>")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Open Workspace" }).getAttribute("href")).toBe(
    "#/stacks",
  );
  expect(screen.queryByText("orcargo status -e <environment>")).toBeNull();
  fireEvent.change(await screen.findByRole("combobox", { name: "Environment" }), {
    target: { value: "production" },
  });
  expect(screen.getByText("orcargo deploy --follow -e production")).toBeTruthy();
});

it("says where a command is run, whether it changes anything, and its options", async () => {
  await signedIn("owner", "#/commands");
  await screen.findByRole("heading", { name: "Commands" });
  fireEvent.change(screen.getByRole("searchbox", { name: "Find a command" }), {
    target: { value: "logs around" },
  });
  const logs = screen.getByText("Options of orcargo logs").closest("li") as HTMLElement;
  expect(logs.textContent).toContain(
    "Run it on the machine of the stack, or with --server on your computer. It changes nothing.",
  );
  expect(within(logs).getByText("--since <time>")).toBeTruthy();
  expect(within(logs).getByText("update").tagName).toBe("CODE");
  expect(screen.queryByText("Options of orcargo update")).toBeNull();
});

afterEach(() => {
  cleanup();
  forgetArrival();
  sendWith(null);
  localStorage.clear();
  history.replaceState(null, "", "/");
  vi.unstubAllGlobals();
  vi.useRealTimers();
  // A test that fails must not leave the next one with its hidden tab.
  vi.restoreAllMocks();
});

const button = (name: string | RegExp) => screen.getByRole("button", { name }) as HTMLButtonElement;
const click = (name: string | RegExp) => fireEvent.click(button(name));
const none = (name: string | RegExp) => expect(screen.queryByRole("button", { name })).toBeNull();
const type = (
  label: string | RegExp,
  value: string,
  within_ = screen as Pick<typeof screen, "getByLabelText">,
) => fireEvent.change(within_.getByLabelText(label), { target: { value } });
const sent = (what: string) => asked.filter((one) => one.what === what);
const dialog = () => within(screen.getAllByRole("dialog").at(-1) as HTMLElement);

const TEAM = {
  number: 7,
  account: "example-team",
  organization: true,
  app: "orcargo-example",
  since: 1_700_000_000,
  install: "https://github.com/apps/orcargo-example/installations/new",
  settings: "https://github.com/organizations/example-team/settings/apps/orcargo-example",
  apps: [],
};

describe("GitHub", () => {
  it("takes both callback fields at once and opens Settings on installation", () => {
    history.replaceState(null, "", "/?code=code_-123&state=state_-123&other=keep");
    takeCode();
    expect(location.search).toBe("?other=keep");
    expect(location.hash).toBe("#/settings/github");
    expect(takeGitHubCode()).toEqual({ code: "code_-123", state: "state_-123" });
    expect(takeGitHubCode()).toBeNull();
    history.replaceState(null, "", "/?github=installed&installation_id=123&setup_action=install");
    takeCode();
    expect(location.search).toBe("");
    expect(location.hash).toBe("#/settings/github");
    expect(takeGitHubCode()).toBeNull();
  });

  it.each([
    "code=one",
    "code=one&state=bad%0A",
    "code=one&state=two&state=three",
    `code=${"a".repeat(201)}&state=two`,
  ])("cleans a malformed callback and takes no code (%s)", (query) => {
    history.replaceState(null, "", `/?${query}`);
    takeCode();
    expect(location.search).toBe("");
    expect(takeGitHubCode()).toBe("invalid");
  });

  it("posts the API manifest as a real form in the same tab", async () => {
    const action = "https://github.com/organizations/example-team/settings/apps/new?state=one";
    const manifest = '{"name":"orcargo-example"}';
    server["POST github/begin"] = { action, manifest };
    const submitted = vi.spyOn(HTMLFormElement.prototype, "submit").mockImplementation(function (
      this: HTMLFormElement,
    ) {
      expect(this.isConnected).toBe(true);
      expect(this.method).toBe("post");
      expect(this.target).toBe("_self");
      expect(this.rel).toBe("noreferrer");
      expect(this.action).toBe(action);
      expect([...new FormData(this)]).toEqual([["manifest", manifest]]);
    });
    await signedIn("owner", "#/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Connect GitHub…" }));
    expect(dialog().getByRole<HTMLInputElement>("radio", { name: "My account" }).checked).toBe(
      true,
    );
    fireEvent.click(dialog().getByRole("radio", { name: "An organization" }));
    type("Organization name", "example-team", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Continue to GitHub" }));
    await waitFor(() => expect(submitted).toHaveBeenCalledOnce());
    expect(sent("POST github/begin")[0]?.body).toEqual({
      organization: "example-team",
      origin: location.origin,
    });
    server["POST github/begin"] = { action: "https://github.com.example.test/", manifest };
    fireEvent.click(dialog().getByRole("button", { name: "Continue to GitHub" }));
    await screen.findByText("Orcargo did not give a GitHub address. Try again.");
    expect(submitted).toHaveBeenCalledOnce();
  });

  it("signs in before finishing and gives the password again when asked", async () => {
    server["GET me"] = me("owner");
    server["POST session"] = { token: "s1", device: "d1" };
    let confirmed = false;
    server["POST github/finish"] = () =>
      confirmed ? TEAM : new Response('{"needs":"confirm"}', { status: 403 });
    server["POST me/confirm"] = () => {
      confirmed = true;
      return {};
    };
    history.replaceState(null, "", "/?state=state_2&code=code-1");
    takeCode();
    render(<Root />);
    await screen.findByLabelText("Name");
    expect(location.search).toBe("");
    expect(sent("POST github/finish")).toEqual([]);
    type("Name", "ann");
    type("Password", "an invented password");
    click("Sign in");
    await screen.findByRole("dialog", { name: "Give your password again" });
    type("Password", "an invented password", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Continue" }));
    await screen.findByText("Connected to example-team. One step left: choose the repositories.");
    expect(sent("POST github/finish").map((one) => one.body)).toEqual([
      { code: "code-1", state: "state_2" },
      { code: "code-1", state: "state_2" },
    ]);
    const install = screen.getByRole("link", { name: "Choose repositories at GitHub" });
    expect(install.getAttribute("href")).toBe(TEAM.install);
    expect(install.getAttribute("rel")).toBe("noreferrer");
  });

  it("offers to connect again after GitHub refuses the code", async () => {
    server["POST github/finish"] = refused(409, "GitHub refused the App. Start again.");
    history.replaceState(null, "", "/?code=expired&state=state");
    takeCode();
    await signedIn("owner", "#/settings/github");
    await screen.findByText("GitHub refused the App. Start again.");
    click("Connect again");
    await screen.findByRole("dialog", { name: "Connect GitHub" });
  });

  it("does not ask for connections or show actions to a viewer", async () => {
    await signedIn("viewer", "#/settings/github");
    await screen.findByText("Only an owner can connect GitHub.");
    none("Connect GitHub…");
    none("Remove…");
    expect(screen.queryByRole("link", { name: "Choose repositories at GitHub" })).toBeNull();
    expect(sent("GET github")).toEqual([]);
  });

  it("names apps when removal is refused and shows where to delete the App", async () => {
    server["GET github"] = { connections: [TEAM] };
    server["DELETE github/7"] = () => {
      server["GET github"] = { connections: [{ ...TEAM, apps: ["example-blog"] }] };
      return new Response("Used by example-blog.", { status: 409 });
    };
    await signedIn("owner", "#/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Remove…" }));
    expect(dialog().getByRole("link", { name: "settings at GitHub" }).getAttribute("href")).toBe(
      TEAM.settings,
    );
    fireEvent.click(dialog().getByRole("button", { name: "Remove connection" }));
    await waitFor(() => expect(dialog().getByText("Used by example-blog.")).toBeTruthy());
    expect(dialog().queryByRole("button", { name: "Remove connection" })).toBeNull();
    click("Close");
    await screen.findByText("Used by example-blog.");
    click("Remove…");
    expect(dialog().getByText("Used by example-blog.")).toBeTruthy();
    expect(dialog().queryByRole("button", { name: "Remove connection" })).toBeNull();
    expect(sent("DELETE github/7")).toHaveLength(1);
  });

  const openPicker = async () => {
    await signedIn("owner");
    fireEvent.click(await screen.findByRole("button", { name: "New app from code" }));
    fireEvent.click(dialog().getByRole("radio", { name: /A Git server/ }));
  };

  it("filters beyond the first 50, suggests a name, and sends only the GitHub source and branch", async () => {
    server["GET github"] = { connections: [TEAM] };
    server["GET github/7/repositories"] = {
      installed: true,
      more: true,
      repositories: [
        ...Array.from({ length: 50 }, (_, id) => ({
          id,
          name: `example-team/site-${id}`,
          private: false,
          branch: "main",
          pushed: null,
        })),
        {
          id: 51,
          name: "example-team/example.blog",
          private: true,
          branch: "trunk",
          pushed: 1_700_000_000,
        },
      ],
    };
    server["POST apps/git"] = { number: 3, key: null };
    server["POST stacks/3/build"] = { id: 1 };
    await openPicker();
    await dialog().findByText("Showing the first 50. Type to find others.");
    expect(dialog().getByRole<HTMLInputElement>("radio", { name: "From GitHub" }).checked).toBe(
      true,
    );
    expect(dialog().queryByLabelText("GitHub account")).toBeNull();
    expect(dialog().getAllByRole("radio", { name: /example-team\/site-/ })).toHaveLength(50);
    expect(
      dialog().getByText("GitHub has more repositories than this list can show."),
    ).toBeTruthy();
    type("Find a repository", "missing", dialog());
    expect(dialog().getByText("No repositories found.")).toBeTruthy();
    type("Find a repository", "BLOG", dialog());
    const repo = dialog().getByRole("radio", {
      name: "example-team/example.blog",
      description: /private Pushed/,
    });
    fireEvent.click(repo);
    expect(dialog().getByLabelText<HTMLInputElement>("App name").value).toBe("example-blog");
    expect(dialog().getByText("Empty uses the repository's default branch (trunk).")).toBeTruthy();
    fireEvent.click(dialog().getByRole("button", { name: "Build and start" }));
    await waitFor(() => expect(location.hash).toBe("#/stacks/3/change/1"));
    expect(sent("POST git/look")).toEqual([]);
    expect(sent("POST apps/git")[0]?.body).toEqual({
      name: "example-blog",
      git: { github: { connection: 7, repository: 51 }, branch: null },
      entries: { data: null, before: null, health: null },
      follow: true,
    });
  });

  it("shows the installation link and reads the repositories again on focus", async () => {
    server["GET github"] = { connections: [TEAM] };
    server["GET github/7/repositories"] = { installed: false, repositories: [], more: false };
    await openPicker();
    const install = await dialog().findByRole("link", { name: "Choose repositories at GitHub" });
    expect(install.getAttribute("href")).toBe(TEAM.install);
    expect(
      dialog().getByRole<HTMLButtonElement>("button", { name: "Build and start" }).disabled,
    ).toBe(true);
    server["GET github/7/repositories"] = { installed: true, repositories: [], more: false };
    fireEvent(window, new Event("focus"));
    await dialog().findByText("No repositories found.");
    expect(sent("GET github/7/repositories")).toHaveLength(2);
  });

  it("keeps the address of an app that is not from GitHub when its window opens", async () => {
    const address = "https://git.example.com/team/blog.git";
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = {
      git: { address, branch: null, github: null, token: true, key: null, follow: null },
    };
    server["GET github"] = { connections: [TEAM] };
    await signedIn("owner", "#/stacks/3");
    fireEvent.click(await screen.findByRole("button", { name: "Change the Git server…" }));
    const other = await dialog().findByLabelText("Another address");
    expect((other as HTMLInputElement).checked).toBe(true);
    expect(dialog().getByLabelText<HTMLInputElement>("Address of the repository").value).toBe(
      address,
    );
  });

  it("changes a GitHub app to a repository on another connection and saves its branch", async () => {
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = {
      git: {
        address: "https://github.com/example-team/example-blog.git",
        branch: null,
        github: { connection: TEAM.number, account: TEAM.account },
        token: false,
        key: null,
        follow: null,
      },
    };
    server["GET github"] = {
      connections: [TEAM, { ...TEAM, number: 8, account: "example-studio" }],
    };
    server["GET github/8/repositories"] = refused(404, "Add repositories at GitHub.");
    server["POST stacks/3/git"] = {};
    await signedIn("owner", "#/stacks/3");
    const repository = await screen.findByText("example-team/example-blog");
    expect(repository.parentElement?.textContent).toBe(
      "Orcargo builds this app from example-team/example-blog at GitHub, the main branch, through the connection of example-team.",
    );
    expect(screen.queryByText("Public key of this app")).toBeNull();
    click("Change the Git server…");
    const account = await dialog().findByLabelText("GitHub account");
    fireEvent.change(account, { target: { value: "8" } });
    await dialog().findByText("Add repositories at GitHub.");
    server["GET github/8/repositories"] = {
      installed: true,
      repositories: [
        {
          id: 5,
          name: "example-studio/example-notes",
          private: true,
          branch: "main",
          pushed: null,
        },
      ],
      more: false,
    };
    fireEvent.click(dialog().getByRole("button", { name: "Try again" }));
    fireEvent.click(await dialog().findByRole("radio", { name: "example-studio/example-notes" }));
    type("Branch (optional)", "next", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(sent("POST stacks/3/git")[0]?.body).toEqual({
        github: { connection: 8, repository: 5 },
        branch: "next",
      }),
    );
    expect(sent("POST git/look")).toEqual([]);
  });

  it("keeps the address fields when there are no connections", async () => {
    await openPicker();
    const link = await dialog().findByRole("link", {
      name: "Connect GitHub to choose from a list",
    });
    expect(link.getAttribute("href")).toBe("#/settings/github");
    expect(dialog().getByLabelText("Address of the repository")).toBeTruthy();
    expect(dialog().getByLabelText("Token (optional)")).toBeTruthy();
    expect(dialog().queryByRole("radio", { name: "From GitHub" })).toBeNull();
  });
});

/** The page of somebody who signed in before, at an address. */
async function signedIn(role: Role, at = "", more: object = {}) {
  localStorage.setItem("orcargo.session", "s1");
  server["GET me"] = me(role, more);
  history.replaceState(null, "", `/${at}`);
  render(<Root />);
  await screen.findByRole("navigation", { name: "Menu" });
}

describe("which page", () => {
  it("is the one with a key for orcargo web", async () => {
    server["GET hello"] = { mode: "key", setup: false };
    server["GET stacks"] = refused(401, "401 Unauthorized");
    render(<Root />);
    await screen.findByLabelText("Link or key");
  });

  it("asks to sign in for a panel, and says what to run when nobody has an account", async () => {
    render(<Root />);
    await screen.findByRole("button", { name: "Sign in" });
    cleanup();
    server["GET hello"] = { mode: "people", setup: true };
    render(<Root />);
    await screen.findByText("orcargo setup-link");
    none("Sign in");
  });
});

describe("signing in", () => {
  const signIn = async () => {
    render(<Root />);
    await screen.findByLabelText("Name");
    type("Name", "ann");
    type("Password", "a long password");
    click("Sign in");
  };

  it("asks for a code only when the server does, and keeps the session and the browser token", async () => {
    server["POST session"] = (body: unknown) =>
      (body as { code?: string }).code ? { token: "s1", device: "d1" } : { needs: "code" };
    await signIn();
    fireEvent.change(await screen.findByLabelText(/Code from/), { target: { value: "123 456" } });
    click("Sign in");
    await screen.findByRole("navigation", { name: "Menu" });
    expect(sent("POST session")[1]?.body).toEqual({
      name: "ann",
      password: "a long password",
      code: "123456",
    });
    expect({ ...localStorage }).toEqual({ "orcargo.session": "s1", "orcargo.device": "d1" });
    expect(sent("GET me")[0]?.bearer).toBe("s1");
  });

  it("sends the browser token it kept", async () => {
    localStorage.setItem("orcargo.device", "d0");
    server["POST session"] = refused(401, "the name, the password or the code is wrong");
    await signIn();
    await screen.findByText("The name, the password or the code is wrong.");
    expect(sent("POST session")[0]?.body).toMatchObject({ device: "d0" });
  });

  it("counts down the time to wait", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    server["POST session"] = refused(429, "wait 3 seconds, then try again", { "Retry-After": "3" });
    await signIn();
    await screen.findByText(/Try again in 3 seconds/);
    expect(button("Sign in").disabled).toBe(true);
    const pass = async (times: number) => {
      for (let step = 0; step < times; step += 1) {
        await act(() => vi.advanceTimersByTimeAsync(300));
      }
    };
    await pass(7);
    expect(screen.getByText(/Try again in 1 second\./)).toBeTruthy();
    await pass(5);
    expect(button("Sign in").disabled).toBe(false);
  });

  it("tries again by itself while the panel is busy, and tells that apart from a wrong password", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    server["POST session"] = refused(503, "too many");
    await signIn();
    await screen.findByText("The panel is busy. Trying again…");
    for (let step = 0; step < 20; step += 1) {
      await act(() => vi.advanceTimersByTimeAsync(1000));
    }
    await screen.findByText(/Nothing was wrong with what you typed/);
    expect(sent("POST session").length).toBeGreaterThan(3);
    expect(screen.queryByText(/is wrong\./)).toBeNull();
  });

  it("is let in when the panel stops being busy", async () => {
    let tries = 0;
    server["POST session"] = () => {
      tries += 1;
      return tries < 2 ? new Response("busy", { status: 503 }) : { token: "s1", device: "d1" };
    };
    await signIn();
    await screen.findByRole("navigation", { name: "Menu" }, { timeout: 4000 });
  });
});

describe("a link", () => {
  const arriveWith = async (hash: string) => {
    history.replaceState(null, "", `/${hash}`);
    takeCode();
    expect(location.hash).toBe("");
    render(<Root />);
  };

  it("makes the first account", async () => {
    server["GET hello"] = { mode: "people", setup: true };
    server["POST link/look"] = { kind: "first_owner", name: null, role: "owner" };
    server["POST setup"] = { token: "s1", device: "d1" };
    server["GET me"] = me("owner");
    await arriveWith("#setup=abc");
    await screen.findByRole("heading", { name: "Make the first account" });
    type("Name", "ann");
    type("Password", "a long password");
    type("Password, once more", "a long password");
    click("Make the account");
    await screen.findByRole("navigation", { name: "Menu" });
    expect(sent("POST setup")[0]?.body).toEqual({
      code: "abc",
      name: "ann",
      password: "a long password",
    });
    expect(arrived()).toBeNull();
    expect(JSON.stringify({ ...localStorage })).not.toContain("abc");
  });

  it("starts at the password, and after it at the screen", async () => {
    server["POST link/look"] = { kind: "invitation", name: "olga", role: "operator" };
    server["POST link"] = { token: "s2", device: "d2" };
    history.replaceState(null, "", "/#link=c0de");
    takeCode();
    render(<Root />);
    const password = await screen.findByLabelText("Password");
    expect(document.activeElement).toBe(password);
    type("Password", "a passphrase of words");
    type("Password, once more", "a passphrase of words");
    click("Save and sign in");
    await screen.findByRole("heading", { name: "Stacks" });
    // The page moves the keyboard just after it shows the screen.
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("main")));
  });

  it("lets an invited person choose a password, twice the same", async () => {
    server["POST link/look"] = { kind: "invitation", name: "vic", role: "viewer" };
    server["POST link"] = { token: "s2", device: "d2" };
    await arriveWith("#link=xyz");
    await screen.findByText(/invited as vic, with the role of viewer/);
    type("Password", "a long password");
    type("Password, once more", "another long one!");
    const again = screen.getByLabelText("Password, once more") as HTMLInputElement;
    expect(again.validity.customError).toBe(true);
    type("Password, once more", "a long password");
    expect(again.validity.customError).toBe(false);
    click("Save and sign in");
    await screen.findByRole("navigation", { name: "Menu" });
    expect(sent("POST link")[0]?.body).toEqual({ code: "xyz", password: "a long password" });
  });

  it("says what a reset ends", async () => {
    server["POST link/look"] = { kind: "reset", name: "cat", role: "operator" };
    await arriveWith("#link=xyz");
    await screen.findByRole("heading", { name: "Choose a new password" });
    expect(screen.getByText(/It ends your old password/)).toBeTruthy();
  });

  it("that was used by an answer which got lost says the password may be set", async () => {
    server["POST link/look"] = { kind: "invitation", name: "vic", role: "viewer" };
    server["POST link"] = refused(410, "this link does not work any more");
    await arriveWith("#link=xyz");
    await screen.findByLabelText("Password");
    type("Password", "a long password");
    type("Password, once more", "a long password");
    click("Save and sign in");
    await screen.findByText(/it may be set already/);
    click("Go to sign-in");
    await screen.findByRole("button", { name: "Sign in" });
  });

  it("that is dead says so and what to do", async () => {
    server["POST link/look"] = refused(410, "this link does not work any more");
    await arriveWith("#link=old");
    await screen.findByRole("heading", { name: "This link does not work" });
    expect(screen.getByText("orcargo reset-password")).toBeTruthy();
    click("Go to sign-in");
    await screen.findByRole("button", { name: "Sign in" });
    cleanup();
    await arriveWith("#setup=old");
    await screen.findByText("orcargo setup-link");
  });
});

describe("a form of a link that was left before it was sent", () => {
  const AGAIN = "Open your link again";
  beforeEach(() => sessionStorage.clear());

  /** What the browser does on a reload: the page starts anew, in the same tab. */
  const reload = () => {
    cleanup();
    forgetArrival();
    render(<Root />);
  };
  const open = async (hash: string) => {
    history.replaceState(null, "", `/${hash}`);
    takeCode();
    render(<Root />);
    await screen.findByLabelText("Password");
  };
  const send = (button: string) => {
    type("Password", "a long password");
    type("Password, once more", "a long password");
    click(button);
  };

  it("says to open the first account's link again, and keeps no code", async () => {
    server["GET hello"] = { mode: "people", setup: true };
    server["POST link/look"] = { kind: "first_owner", name: null, role: "owner" };
    await open("#setup=s3cret");
    reload();
    await screen.findByText(AGAIN);
    screen.getByRole("heading", { name: "Nobody has an account yet" });
    expect(JSON.stringify([{ ...sessionStorage }, { ...localStorage }])).not.toContain("s3cret");
  });

  it("says nothing of a link to who never had one", async () => {
    server["GET hello"] = { mode: "people", setup: true };
    render(<Root />);
    await screen.findByRole("heading", { name: "Nobody has an account yet" });
    expect(screen.queryByText(AGAIN)).toBeNull();
  });

  it("says it at sign-in after an invitation or a reset", async () => {
    server["POST link/look"] = { kind: "invitation", name: "vic", role: "viewer" };
    await open("#link=xyz");
    reload();
    await screen.findByRole("button", { name: "Sign in" });
    screen.getByText(AGAIN);
  });

  it("does not say it of the first link once there is an account", async () => {
    server["POST link/look"] = { kind: "first_owner", name: null, role: "owner" };
    await open("#setup=abc");
    reload();
    await screen.findByRole("button", { name: "Sign in" });
    expect(screen.queryByText(AGAIN)).toBeNull();
  });

  it("forgets it once the form was sent", async () => {
    server["POST link/look"] = { kind: "invitation", name: "vic", role: "viewer" };
    server["POST link"] = { token: "s2", device: "d2" };
    server["GET me"] = me("viewer");
    await open("#link=xyz");
    send("Save and sign in");
    await screen.findByRole("navigation", { name: "Menu" });
    expect(sessionStorage.length).toBe(0);
  });

  it("forgets it when the link turns out bad", async () => {
    server["POST link/look"] = refused(410, "this link does not work any more");
    history.replaceState(null, "", "/#link=old");
    takeCode();
    render(<Root />);
    await screen.findByRole("heading", { name: "This link does not work" });
    expect(sessionStorage.length).toBe(0);
  });

  it("keeps it when the program refused the form, so the link is unused", async () => {
    server["POST link/look"] = { kind: "invitation", name: "vic", role: "viewer" };
    server["POST link"] = refused(400, "that password is too common");
    await open("#link=xyz");
    send("Save and sign in");
    await screen.findByText("That password is too common.");
    expect(sessionStorage.length).toBe(1);
  });

  it("forgets it when no answer came back, because the link may be used", async () => {
    server["POST link/look"] = { kind: "invitation", name: "vic", role: "viewer" };
    server["POST link"] = () => {
      throw new TypeError("no answer");
    };
    await open("#link=xyz");
    send("Save and sign in");
    await waitFor(() => expect(sent("POST link")).not.toHaveLength(0));
    expect(sessionStorage.length).toBe(0);
    // It is tried again after a second. That must not reach the requests of the next test.
    server["POST link"] = { token: "s2", device: "d2" };
    await waitFor(() => expect(localStorage.getItem("orcargo.session")).toBe("s2"), {
      timeout: 5_000,
    });
  });
});

describe("the menu and the roles", () => {
  it.each([
    ["viewer", false],
    ["operator", false],
    ["admin", true],
    ["owner", true],
  ] as const)("offers to a %s what it may", async (role, admin) => {
    await signedIn(role);
    const menu = within(screen.getByRole("navigation", { name: "Menu" }));
    for (const name of ["Stacks", "Activity", "Problems", "My account"]) {
      expect(menu.getByRole("link", { name })).toBeTruthy();
    }
    for (const name of ["People", "Settings"]) {
      expect(menu.queryByRole("link", { name }) !== null).toBe(admin);
    }
    expect(screen.getByText(role)).toBeTruthy();
    // The rarest act is not on the list, only on the page of the stack.
    fireEvent.click(await screen.findByRole("link", { name: "shop dev" }));
    none(/from this list/);
    act(() => {
      location.hash = "#/stacks/3";
    });
    await screen.findByRole("heading", { name: "shop, dev" });
    expect(screen.queryByRole("button", { name: /from this list/ }) !== null).toBe(admin);
  });

  it("does not open the people of others for an operator", async () => {
    await signedIn("operator", "#/people");
    await screen.findByText("Your role does not allow this");
    expect(sent("GET people")).toEqual([]);
    expect(screen.getByRole("heading", { name: "People", level: 1 })).toBeTruthy();
    expect(screen.getByText(/Your role is operator/)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Go to Stacks" }).getAttribute("href")).toBe(
      "#/stacks",
    );
  });

  it("keeps the keyboard and the finger in the menu while it lies over the screen", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query.includes("max-width"),
      addEventListener() {},
      removeEventListener() {},
    }));
    await signedIn("viewer", "#/stacks");
    const main = screen.getByRole("main", { hidden: true });
    expect(main.hasAttribute("inert")).toBe(false);
    click("Menu");
    expect(main.hasAttribute("inert")).toBe(true);
    fireEvent.pointerDown(document.body);
    expect(main.hasAttribute("inert")).toBe(false);
  });

  it("keeps the menu open for who opens it as soon as the page is there", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query.includes("max-width"),
      addEventListener() {},
      removeEventListener() {},
    }));
    const pressed = new Promise<void>((done) => {
      const watch = new MutationObserver(() => {
        const menu = document.querySelector<HTMLElement>('[aria-controls="menu"]');
        if (!menu) return;
        watch.disconnect();
        // Without waiting for what React still does after the first drawing.
        menu.click();
        done();
      });
      watch.observe(document.body, { childList: true, subtree: true });
    });
    await signedIn("viewer", "#/stacks");
    await pressed;
    await act(async () => {});
    expect(button("Menu").getAttribute("aria-expanded")).toBe("true");
  });

  it("starts with a way past the menu", async () => {
    await signedIn("viewer", "#/stacks");
    expect(document.querySelector("button, a")?.textContent).toBe("Skip to content");
    click("Skip to content");
    expect(document.activeElement).toBe(screen.getByRole("main"));
  });

  it("offers the environments of the list and no workspace where there is none", async () => {
    server["GET workspace"] = null;
    await signedIn("viewer", "#/commands");
    fireEvent.change(await screen.findByRole("combobox", { name: "Environment" }), {
      target: { value: "dev" },
    });
    expect(screen.getByText("orcargo status -e dev")).toBeTruthy();
    expect(button("Copy: orcargo status -e dev")).toBeTruthy();
    expect(screen.queryByRole("link", { name: "Open Workspace" })).toBeNull();
    expect(screen.getAllByRole("link", { name: "Open Stacks" }).length).toBeGreaterThan(0);
  });

  it("gives a viewer no button that changes a stack, and no logs", async () => {
    server["GET stacks/3/jobs"] = [
      {
        id: 2,
        title: "Stop everything",
        started: 100,
        finished: null,
        running: true,
        problem: null,
      },
    ];
    await signedIn("viewer", "#/stacks/3/change/2");
    await screen.findByText("shop-app-1");
    await screen.findByText("Stop everything is running");
    for (const name of [
      "Start all",
      "Stop all",
      "Update…",
      "Check",
      "Show progress",
      "Log of shop-app-1",
      "Stop shop-app-1",
      "Restart shop-app-1",
      /^Output of/,
    ]) {
      none(name);
    }
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(sent("GET stacks/3/job")).toEqual([]);
  });

  it("gives an operator the buttons of a stack", async () => {
    await signedIn("operator", "#/stacks/3");
    await screen.findByText("shop-app-1");
    for (const name of ["Start all", "Stop all", "Update…", "Check", "Log of shop-app-1"]) {
      expect(button(name)).toBeTruthy();
    }
  });

  it("takes the buttons away when the role is lowered", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    await signedIn("operator", "#/stacks/3");
    await screen.findByText("shop-app-1");
    server["GET me"] = me("viewer");
    await act(() => vi.advanceTimersByTimeAsync(ME_EVERY));
    await waitFor(() => none("Stop all"));
    expect(screen.getByText("viewer")).toBeTruthy();
  });

  it("keeps the session when the panel cannot say who asks", async () => {
    await signedIn("operator", "#/activity");
    server["GET activity"] = refused(503, "the panel cannot say who you are at the moment");
    click("Refresh");
    await screen.findByText("the panel cannot say who you are at the moment");
    expect(localStorage.getItem("orcargo.session")).toBe("s1");
    expect(screen.getByRole("navigation", { name: "Menu" })).toBeTruthy();
  });

  it("waits as told before it asks again", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    await signedIn("viewer");
    server["GET me"] = refused(429, "too many at once", { "Retry-After": "40" });
    const before = sent("GET me").length;
    await act(() => vi.advanceTimersByTimeAsync(ME_EVERY));
    expect(sent("GET me")).toHaveLength(before + 1);
    await act(() => vi.advanceTimersByTimeAsync(ME_EVERY));
    expect(sent("GET me")).toHaveLength(before + 1);
    expect(screen.getByRole("navigation", { name: "Menu" })).toBeTruthy();
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(sent("GET me").length).toBeGreaterThan(before + 1);
  });

  it("asks nothing while its tab is hidden", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    await signedIn("operator", "#/stacks/3");
    await screen.findByText("shop-app-1");
    // The last of the first questions: it is asked once the history is there.
    await waitFor(() => expect(sent("GET stacks/3/restore-points")).toHaveLength(1));
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
    const before = asked.length;
    await act(() => vi.advanceTimersByTimeAsync(90_000));
    expect(asked.slice(before).map((one) => one.what)).toEqual([]);
    hidden.mockRestore();
  });

  it("returns to sign-in when the session ends, and then to where the person was", async () => {
    await signedIn("operator", "#/activity");
    server["GET activity"] = refused(401, "401 Unauthorized");
    click("Refresh");
    await screen.findByText("You are signed out");
    expect(localStorage.getItem("orcargo.session")).toBeNull();
    server["GET activity"] = { entries: [], next: null, unread: [] };
    server["POST session"] = { token: "s2", device: "d2" };
    type("Name", "ann");
    type("Password", "a long password");
    click("Sign in");
    await screen.findByRole("heading", { name: "Activity" });
    expect(location.hash).toBe("#/activity");
  });

  it("signs out", async () => {
    server["DELETE session"] = {};
    await signedIn("viewer");
    click("Sign out");
    await screen.findByRole("button", { name: "Sign in" });
    expect(sent("DELETE session")[0]?.bearer).toBe("s1");
    expect(localStorage.getItem("orcargo.session")).toBeNull();
  });
});

describe("an important act", () => {
  const takeOff = async (authenticator = false) => {
    let confirmed = false;
    server["DELETE stacks/3"] = () =>
      confirmed ? {} : new Response('{"needs":"confirm"}', { status: 403 });
    server["POST me/confirm"] = (body: unknown) => {
      const given = body as { password: string; code?: string };
      if (given.password !== "right password") return new Response("wrong", { status: 403 });
      confirmed = true;
      return {};
    };
    await signedIn("admin", "#/stacks/3", { authenticator });
    fireEvent.click(await screen.findByRole("button", { name: "Remove from this list…" }));
    expect(dialog().getByText(/Nothing of the stack is touched/)).toBeTruthy();
    fireEvent.click(dialog().getByRole("button", { name: "Remove from the list" }));
    await screen.findByRole("dialog", { name: "Give your password again" });
  };

  it("asks for the password, and the code, and then does it once more", async () => {
    await takeOff(true);
    type("Password", "wrong password", dialog());
    type(/Code from/, "123456", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Continue" }));
    await screen.findByText("Wrong.");
    type("Password", "right password", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Continue" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent("DELETE stacks/3")).toHaveLength(2);
    expect(sent("POST me/confirm")[1]?.body).toEqual({
      password: "right password",
      code: "123456",
    });
  });

  it("is not done when the person closes the question", async () => {
    await takeOff();
    fireEvent.click(dialog().getByRole("button", { name: "Close" }));
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Give your password again" })).toBeNull(),
    );
    expect(sent("DELETE stacks/3")).toHaveLength(1);
  });

  it("signs out when too many wrong ones ended the session", async () => {
    await takeOff();
    server["POST me/confirm"] = refused(401, "sign in again");
    type("Password", "wrong password", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Continue" }));
    await screen.findByText("You are signed out");
  });

  it("counts down the wait", async () => {
    await takeOff();
    server["POST me/confirm"] = refused(429, "wait", { "Retry-After": "8" });
    type("Password", "right password", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Continue" }));
    await screen.findByText(/Try again in 8 seconds/);
  });
});

describe("many things to ask", () => {
  it("are asked a few at a time", async () => {
    let now = 0;
    let most = 0;
    const slow = async () => {
      now += 1;
      most = Math.max(most, now);
      await new Promise((done) => setTimeout(done, 5));
      now -= 1;
      return new Response("{}");
    };
    vi.stubGlobal("fetch", vi.fn(slow));
    await Promise.all(Array.from({ length: 20 }, () => request("me", "GET", "s1")));
    expect(most).toBe(AT_ONCE);
  });

  it("asks what runs programs of a stack in two rows, so a log does not wait for what is used", async () => {
    const sent: string[] = [];
    const done: (() => void)[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        sent.push(url.replace("api/v1/stacks/3/", ""));
        await new Promise<void>((go) => done.push(go));
        return new Response("{}");
      }),
    );
    const all = ["status", "usage", "history", "logs?name=a", "check"].map((what) =>
      request(`stacks/3/${what}`, "GET", "s1"),
    );
    await waitFor(() => expect(sent).toHaveLength(3));
    // How it is comes first; one of each row, and what reads only files beside them.
    expect([...sent].sort()).toEqual(["history", "logs?name=a", "status"]);
    while (sent.length < 5 || done.length > 0) {
      done.shift()?.();
      await new Promise((go) => setTimeout(go, 1));
    }
    await Promise.all(all);
    expect(sent.indexOf("usage")).toBeGreaterThan(sent.indexOf("status"));
    expect(sent.indexOf("check")).toBeGreaterThan(sent.indexOf("logs?name=a"));
  });
});

describe("a required authenticator app", () => {
  it("is all that can be done until it is set up", async () => {
    server["POST me/authenticator"] = (body: unknown) => {
      if (!(body as { code?: string }).code) {
        return { secret: "ABCDEFGHIJKLMNOP", address: "otpauth://totp/orcargo:ann?secret=ABCD" };
      }
      server["GET me"] = me("admin", { authenticator: true });
      return {};
    };
    localStorage.setItem("orcargo.session", "s1");
    server["GET me"] = me("admin", { must_set_up: true });
    render(<Root />);
    await screen.findByRole("heading", { name: "Set up an authenticator app" });
    expect(screen.queryByRole("navigation", { name: "Menu" })).toBeNull();
    expect(sent("GET stacks")).toEqual([]);
    click("Set up an authenticator app");
    await screen.findByRole("img", { name: "Picture for your authenticator app" });
    expect(screen.getByText("ABCD EFGH IJKL MNOP")).toBeTruthy();
    type(/Code from/, "123456");
    click("Finish");
    await screen.findByRole("navigation", { name: "Menu" });
    expect(sent("POST me/authenticator")[1]?.body).toEqual({ code: "123456" });
  });

  it("is led to when an answer says so", async () => {
    await signedIn("viewer", "#/activity");
    server["GET me"] = me("viewer", { must_set_up: true });
    server["GET activity"] = refused(403, '{"needs":"authenticator"}');
    click("Refresh");
    await screen.findByRole("heading", { name: "Set up an authenticator app" });
  });
});

describe("people", () => {
  it("offers to an admin only what it may, and nothing about themselves", async () => {
    await signedIn("admin", "#/people");
    await screen.findByRole("listitem", { name: "cat" });
    for (const name of ["ann", "bob"]) {
      expect(within(screen.getByRole("listitem", { name })).queryByRole("button")).toBeNull();
    }
    expect(
      within(screen.getByRole("listitem", { name: "cat" })).getAllByRole("button"),
      // Four for a wide screen, and the one that stands for them on a narrow one.
    ).toHaveLength(5);
    expect(button("New link for new.one")).toBeTruthy();
    click("Manage cat");
    const manage = dialog();
    expect(manage.getAllByRole("button").map((one) => one.textContent)).toEqual([
      "Close",
      "Role…",
      "Reset link…",
      "Block…",
      "Remove…",
    ]);
    fireEvent.click(manage.getByRole("button", { name: "Close" }));
    click("Change the role of cat");
    expect(
      dialog()
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["viewer", "operator"]);
  });

  it("offers to an owner every role for every other person", async () => {
    server["GET me"] = me("owner");
    await signedIn("owner", "#/people");
    await screen.findByRole("listitem", { name: "bob" });
    expect(button("Remove bob")).toBeTruthy();
    click("Change the role of bob");
    expect(dialog().getAllByRole("option")).toHaveLength(4);
  });

  it("invites, and shows the link once", async () => {
    server["POST people"] = { id: 5, code: "c0de" };
    await signedIn("admin", "#/people");
    click("Invite somebody…");
    type("Name", "vic", dialog());
    type("Role", "operator", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Invite" }));
    const link = (await screen.findByLabelText("Link")) as HTMLInputElement;
    expect(link.value).toBe(`${location.origin}/#link=c0de`);
    expect(screen.getByText(/works once, for 3 days/)).toBeTruthy();
    expect(sent("POST people")[0]?.body).toEqual({ name: "vic", role: "operator" });
    fireEvent.click(dialog().getByRole("button", { name: "Close" }));
    expect(screen.queryByLabelText("Link")).toBeNull();
    expect(JSON.stringify({ ...localStorage })).not.toContain("c0de");
  });

  it("changes a role, makes a reset link, blocks and removes", async () => {
    server["PATCH people/3"] = {};
    server["POST people/3/link"] = { code: "r3set" };
    server["POST people/3/shut-out"] = {};
    server["DELETE people/3"] = {};
    await signedIn("admin", "#/people");
    await screen.findByRole("listitem", { name: "cat" });
    const go = async (open: string, yes: string, what: string) => {
      click(open);
      fireEvent.click(dialog().getByRole("button", { name: yes }));
      await waitFor(() => expect(sent(what)).toHaveLength(1));
    };
    await go("Change the role of cat", "Change", "PATCH people/3");
    await go("Reset link for cat", "Make the link", "POST people/3/link");
    expect(await screen.findByText(/for 30 minutes, and is shown only now/)).toBeTruthy();
    fireEvent.click(dialog().getByRole("button", { name: "Close" }));
    click("Block cat");
    // What it does is said before it is done.
    expect(dialog().getByText("cat cannot sign in any more, from this moment.")).toBeTruthy();
    fireEvent.click(dialog().getByRole("button", { name: "Close" }));
    await go("Block cat", "Block", "POST people/3/shut-out");
    await go("Remove cat", "Remove", "DELETE people/3");
  });
});

describe("my account", () => {
  const KEY = {
    id: 9,
    person: 1,
    person_name: "ann",
    name: "ci",
    role: "viewer",
    made: 1,
    ends: 2,
    used: null,
  };

  it("changes the password and offers to end the keys that stay", async () => {
    server["POST me/password"] = { keys: [KEY] };
    server["GET keys"] = [KEY];
    server["DELETE keys/9"] = {};
    await signedIn("operator", "#/account");
    type("Current password", "the old password");
    type("New password", "a new long password");
    type("New password, once more", "a new long password");
    click("Change the password");
    await screen.findByText(/Your key still works: ci/);
    expect(sent("POST me/password")[0]?.body).toEqual({
      old: "the old password",
      new: "a new long password",
    });
    click("End the key ci of ann");
    fireEvent.click(dialog().getByRole("button", { name: "End it" }));
    await waitFor(() => expect(sent("DELETE keys/9")).toHaveLength(1));
  });

  it("makes a key that is shown once, and lets a viewer make none", async () => {
    server["POST keys"] = { id: 9, key: "orc_secret", ends: 1802592000 };
    await signedIn("operator", "#/account");
    click("Make a key…");
    type("Name", "ci", dialog());
    type("Role", "operator", dialog());
    type("Valid for (days)", "30", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Make it" }));
    expect(((await screen.findByLabelText("Key")) as HTMLInputElement).value).toBe("orc_secret");
    expect(sent("POST keys")[0]?.body).toEqual({ name: "ci", role: "operator", days: 30 });
    cleanup();
    await signedIn("viewer", "#/account");
    await screen.findByText("A viewer cannot make keys.");
    none("Make a key…");
  });

  it("signs out elsewhere, and tells of a link made in the terminal", async () => {
    server["DELETE me/sessions"] = {};
    await signedIn("viewer", "#/account", {
      terminal_link_until: 1800000000,
      sessions: [
        { id: 1, made: 1, seen: 1, current: true },
        { id: 2, made: 1, seen: 1, current: false },
      ],
    });
    expect(screen.getByText("A link made in a terminal for you still works")).toBeTruthy();
    click("Sign out everywhere else");
    fireEvent.click(dialog().getByRole("button", { name: "Sign out" }));
    await waitFor(() => expect(sent("DELETE me/sessions")).toHaveLength(1));
  });

  it("takes the authenticator app away", async () => {
    server["DELETE me/authenticator"] = {};
    await signedIn("viewer", "#/account", { authenticator: true });
    click("Turn off…");
    fireEvent.click(dialog().getByRole("button", { name: "Turn off" }));
    await waitFor(() => expect(sent("DELETE me/authenticator")).toHaveLength(1));
  });
});

describe("settings", () => {
  it("says first how many an authenticator requirement stops", async () => {
    server["PATCH settings"] = { stopped: { people: 2, keys: 1 } };
    await signedIn("owner", "#/settings", { authenticator: true });
    await screen.findByText(/Requiring one stops 2 people and 1 key/);
    click("Require it…");
    expect(sent("PATCH settings")).toEqual([]);
    expect(dialog().getByText(/This stops 2 people and 1 key at once/)).toBeTruthy();
    fireEvent.click(dialog().getByRole("button", { name: "Require it" }));
    await waitFor(() =>
      expect(sent("PATCH settings")[0]?.body).toEqual({ authenticator_required: true }),
    );
  });

  it("can only be read by an admin, and not be required by an owner without an app", async () => {
    await signedIn("admin", "#/settings");
    await screen.findByText("Only an owner can change this.");
    none("Require it…");
    cleanup();
    await signedIn("owner", "#/settings");
    await screen.findByText(/requiring one would stop you too/);
    expect(button("Require it…").disabled).toBe(true);
  });
});

describe("problems and activity", () => {
  it("says that a name went with its app, and names nobody for it", async () => {
    server["GET activity"] = {
      entries: [
        {
          source: "panel",
          at: 99,
          by: null,
          what: "address_released",
          about: "shop.localhost",
          person: "",
        },
      ],
      next: null,
      unread: [],
    };
    await signedIn("viewer", "#/activity");
    await screen.findByText("The address shop.localhost is free again, as its app was removed");
    expect(screen.queryByText(/Somebody unknown/)).toBeNull();
  });

  it("says in words which backups somebody chose to keep", () => {
    expect(deed("backups_kept", "5: store default, the newest 3", "")).toBe(
      "chose to keep the newest 3 backups of store default",
    );
    expect(deed("backups_kept", "5: store default, all", "")).toBe(
      "chose to keep all backups of store default",
    );
    expect(deed("backups_kept", "something else", "")).toBe(
      "chose which backups of something else stay",
    );
  });

  it("says in words when somebody chose to back up", () => {
    expect(deed("backup_times", "5: store default, 02:30 14:00", "")).toBe(
      "chose to back up store default every day at 02:30, 14:00 UTC",
    );
    expect(deed("backup_times", "5: store default, none", "")).toBe(
      "chose that no backup of store default is made by itself",
    );
  });

  const watch = (more: object) => ({
    number: 3,
    name: "shop",
    environment: "dev",
    watch: "on",
    looked: 100,
    waiting: 0,
    problems: [],
    ...more,
  });

  it("marks the menu, and says since when and what waits", async () => {
    server["GET problems"] = [
      watch({ waiting: 2, problems: [{ label: "jobs", since: 100, detail: "not running" }] }),
    ];
    await signedIn("viewer", "#/problems");
    await screen.findByText("not running");
    expect(screen.getByRole("link", { name: /Problems.*1.*problem/ })).toBeTruthy();
    expect(screen.getByText(/2 messages wait/)).toBeTruthy();
    expect(screen.getByText("Fix this")).toBeTruthy();
  });

  it.each([
    [{ watch: "off" }, "Not known"],
    [{ watch: "unset", looked: null }, "Not watched"],
    [{ watch: "behind" }, "Out of date"],
    [{ watch: "paused" }, "Not known"],
    [{ looked: null }, "Not known"],
    [{}, "No problem"],
  ])("never shows the unknown as well: %o", async (more, word) => {
    server["GET problems"] = [watch(more)];
    await signedIn("viewer", "#/problems");
    await screen.findByText(word);
    if (word !== "No problem") expect(screen.queryByText("No problem")).toBeNull();
  });

  const job = {
    source: "job",
    at: 100,
    by: { kind: "person", id: 1, name: "ann" },
    stack: 3,
    name: "shop",
    environment: "dev",
    job: 7,
    title: "Start everything",
    finished: 101,
    running: false,
    problem: null,
  };

  it("tells who did what on which stack, opens the change, and loads more", async () => {
    server["GET activity"] = {
      entries: [
        job,
        {
          source: "panel",
          at: 99,
          by: null,
          what: "wrong_try",
          about: "a name nobody has",
          person: "",
        },
      ],
      next: "99.0.0.1",
      unread: [],
    };
    await signedIn("operator", "#/activity");
    await screen.findByText("Somebody unknown gave a wrong password or code for a name nobody has");
    expect(screen.getByRole("link", { name: /^Open Start everything/ }).getAttribute("href")).toBe(
      "#/stacks/3/change/7",
    );
    server["GET activity"] = {
      entries: [
        {
          source: "version",
          at: 50,
          by: { kind: "key", id: 1, name: "ci", person_id: 1, person: "ann" },
          stack: 3,
          name: "shop",
          environment: "dev",
          change: "update",
          from: "1.0",
          to: "1.1",
          finished: 60,
          ending: "failed",
          message: "it broke",
          job: null,
        },
      ],
      next: null,
      unread: [],
    };
    click("Show older");
    await screen.findByText("Update from 1.0 to 1.1");
    expect(screen.getByText(/The key “ci” of ann/)).toBeTruthy();
    expect(screen.getByText("it broke")).toBeTruthy();
    expect(screen.getByText("Start everything")).toBeTruthy();
    none("Show older");
  });

  it("puts equal entries together, and filters what is loaded", async () => {
    const wrongTry = {
      source: "panel",
      by: null,
      what: "wrong_try",
      about: "a name nobody has",
      person: "",
    };
    server["GET activity"] = {
      entries: [{ ...wrongTry, at: 99 }, { ...wrongTry, at: 98 }, job],
      next: null,
      unread: [],
    };
    await signedIn("admin", "#/activity");
    await screen.findByText(/^2 times, last at/);
    expect(screen.getAllByText(/gave a wrong password/)).toHaveLength(1);
    click("Changes of stacks");
    expect(screen.queryByText(/gave a wrong password/)).toBeNull();
    expect(screen.getByText("Start everything")).toBeTruthy();
    expect(screen.getByText(/Only what is loaded here is filtered/)).toBeTruthy();
    click("People and sign-ins");
    expect(screen.queryByText("Start everything")).toBeNull();
    expect(button("People and sign-ins").getAttribute("aria-pressed")).toBe("true");
  });

  it("offers no choice of kinds to who gets no entries about people", async () => {
    server["GET activity"] = { entries: [job], next: null, unread: [] };
    await signedIn("operator", "#/activity");
    await screen.findByText("Start everything");
    none("People and sign-ins");
    none("Changes of stacks");
  });

  it("says in the menu whether a change runs now", async () => {
    await signedIn("viewer");
    const menu = within(screen.getByRole("navigation", { name: "Menu" }));
    await menu.findByText("Nothing is running");
    cleanup();
    server["GET activity"] = {
      entries: [{ ...job, finished: null, running: true }],
      next: null,
      unread: [],
    };
    await signedIn("viewer");
    await within(screen.getByRole("navigation", { name: "Menu" })).findByText(
      "A change is running",
    );
  });

  it("opens no output for a viewer", async () => {
    server["GET activity"] = { entries: [job], next: null, unread: [] };
    await signedIn("viewer", "#/activity");
    await screen.findByText("Start everything");
    expect(screen.queryByRole("link", { name: /^Open/ })).toBeNull();
  });

  it("opens a change at its address", async () => {
    server["GET stacks/3/job"] = {
      id: 7,
      title: "Start everything",
      started: 100,
      finished: 101,
      running: false,
      question: null,
      lines: ["done it"],
      next: 1,
      problem: null,
    };
    await signedIn("operator", "#/stacks/3/change/7");
    await screen.findByRole("dialog", { name: "Start everything" });
    await screen.findByText("done it");
  });
});

describe("a backup now", () => {
  const RUNS = {
    id: 5,
    title: "Back up",
    started: 100,
    finished: null,
    running: true,
    question: null,
    lines: ["Making a backup."],
    next: 1,
    problem: null,
  };

  const askBackup = async () => {
    await waitFor(() => expect(button("Back up now…").disabled).toBe(false));
    click("Back up now…");
  };

  it("says that the app stops, sends only the order, and shows what the change reports", async () => {
    server["GET stacks"] = [{ ...STACK, can_backup: true, backup_stops_app: true }];
    server["POST stacks/3/act"] = () => {
      server["GET stacks/3/job"] = RUNS;
      return { id: 5 };
    };
    await signedIn("operator", "#/stacks/3");
    await askBackup();
    expect(sent("POST stacks/3/act")).toEqual([]);
    expect(dialog().getByText("The app stops while the backup is made.")).toBeTruthy();
    fireEvent.click(dialog().getByRole("button", { name: "Back up now" }));
    await waitFor(() => expect(sent("POST stacks/3/act")[0]?.body).toEqual({ do: "backup" }));
    const far = within(await screen.findByRole("list", { name: "How far it is" }));
    expect(far.getByText("Backup command of the stack")).toBeTruthy();
    expect(far.getByText("Not reached")).toBeTruthy();
    // It ends with the time the program names, and with nothing the page made up.
    server["GET stacks/3/job"] = {
      ...RUNS,
      running: false,
      finished: 130,
      lines: ["Backup made at 2026-12-27 09:14 UTC."],
      next: 2,
    };
    await screen.findByText("2026-12-27 09:14 UTC", undefined, { timeout: 4000 });
    expect(dialog().getByText("Made")).toBeTruthy();
  });

  it("says that it is not known whether the app stops when the stack's own command does it", async () => {
    server["GET stacks"] = [{ ...STACK, can_backup: true }];
    await signedIn("operator", "#/stacks/3");
    await askBackup();
    expect(dialog().getByText(/Whether the app stops meanwhile is not known here/)).toBeTruthy();
    expect(dialog().queryByText(/The app stops while/)).toBeNull();
  });

  it("says when another change runs, and stays open", async () => {
    server["GET stacks"] = [{ ...STACK, can_backup: true }];
    server["POST stacks/3/act"] = refused(409, '"Update to 2" still runs');
    await signedIn("operator", "#/stacks/3");
    await askBackup();
    fireEvent.click(dialog().getByRole("button", { name: "Back up now" }));
    expect(await dialog().findByText(/"Update to 2" still runs/)).toBeTruthy();
  });

  it("shows a failed one as not confirmed, and claims no more", async () => {
    server["GET stacks"] = [{ ...STACK, can_backup: true }];
    server["GET stacks/3/job"] = {
      ...RUNS,
      running: false,
      finished: 120,
      problem: "the backup command failed",
    };
    await signedIn("operator", "#/stacks/3/change/5");
    const far = within(await screen.findByRole("list", { name: "How far it is" }));
    expect(far.getByText("Not confirmed")).toBeTruthy();
    expect(screen.queryByText("Made")).toBeNull();
  });

  it("says what is written down, and never that there is no backup", async () => {
    server["GET stacks"] = [{ ...STACK, can_backup: true }];
    server["GET stacks/3/history"] = { attempts: [], last_backup: null };
    await signedIn("viewer", "#/stacks/3");
    await screen.findByText("No backup is written down here.");
    expect(screen.getByText(/That does not mean there is none/)).toBeTruthy();
    // A viewer starts none, and is told who can.
    none("Back up now…");
    expect(screen.getByText("An operator can start a backup.")).toBeTruthy();
    cleanup();
    server["GET stacks/3/history"] = {
      attempts: [],
      last_backup: {
        started: 1_800_000_000,
        finished: 1_800_000_042,
        succeeded: true,
        by: { kind: "person", id: 2, name: "olga" },
      },
    };
    await signedIn("viewer", "#/stacks/3");
    await screen.findByText(/^Last backup made here: /);
    expect(screen.getByText(/Asked for by olga\. It took 42 s\./)).toBeTruthy();
  });

  it("says why there is no button when the stack has no backup command", async () => {
    await signedIn("operator", "#/stacks/3");
    await screen.findByText("Orcargo cannot back up this stack.");
    none("Back up now…");
    cleanup();
    server["GET stacks"] = [{ ...STACK, managed: true, can_update: false }];
    server["GET stacks/3/variables"] = [];
    await signedIn("operator", "#/stacks/3");
    await screen.findByText("Orcargo cannot back up this app.");
    none("Back up now…");
  });
});

describe("alerts", () => {
  const SET = { set: true, kind: "telegram", since: 1_800_000_000, readable: true };
  const TOKEN = "123456:invented-token";
  const NAMES = ["Telegram chat", "Webhook", "Email"] as const;
  const row = async (name: (typeof NAMES)[number]) =>
    within(await screen.findByRole("group", { name }));
  const openSetup = async (name: (typeof NAMES)[number]) =>
    fireEvent.click((await row(name)).getByRole("button", { name: "Set up…" }));
  const fill = () => {
    const field = dialog().getByLabelText("Bot token") as HTMLInputElement;
    // Hidden as it is typed or pasted, until the person asks to see it, and hidden again on the next press.
    expect(field.type).toBe("password");
    fireEvent.click(dialog().getByRole("button", { name: "Show the bot token" }));
    expect(field.type).toBe("text");
    fireEvent.click(dialog().getByRole("button", { name: "Hide the bot token" }));
    expect(field.type).toBe("password");
    type("Bot token", TOKEN, dialog());
    type("Chat number", "-1001234567890", dialog());
  };

  it("shows an admin how it stands, and gives only an owner the buttons", async () => {
    server["GET alerts"] = SET;
    await signedIn("admin", "#/settings");
    await (await row("Telegram chat")).findByText(/^Is told since /);
    expect(screen.getByText("An owner can set this.")).toBeTruthy();
    for (const name of ["Send a test message", "Replace…", "Remove…", "Set up…"]) none(name);
    cleanup();
    server["GET alerts"] = { set: false };
    await signedIn("owner", "#/settings");
    await screen.findByText("Nobody is told.", { selector: "strong" });
    expect((await row("Telegram chat")).getByRole("button", { name: "Set up…" })).toBeTruthy();
    none("Send a test message");
    none("Remove…");
  });

  it("sets a chat, keeps nothing of the token, and offers the test at once", async () => {
    server["POST alerts"] = () => {
      server["GET alerts"] = SET;
      return {};
    };
    server["POST alerts/test"] = {
      sent: false,
      reason: "not_started",
      advice: "The bot may not write first. Open the bot in Telegram and test again.",
    };
    await signedIn("owner", "#/settings");
    await openSetup("Telegram chat");
    // The way to a token and a chat number is on the page, for who never made a bot.
    expect(dialog().getByRole("link", { name: "@BotFather" })).toBeTruthy();
    expect(dialog().getByText(/getUpdates/)).toBeTruthy();
    const token = dialog().getByLabelText("Bot token") as HTMLInputElement;
    expect(token.autocomplete).toBe("off");
    fill();
    fireEvent.click(dialog().getByRole("button", { name: "Save" }));
    await screen.findByRole("dialog", { name: "The chat is set" });
    expect(sent("POST alerts")[0]?.body).toEqual({ token: TOKEN, chat: "-1001234567890" });
    expect(dialog().getByText("Nothing was sent yet.")).toBeTruthy();
    expect(dialog().getByText(/existed before now are not sent/)).toBeTruthy();
    expect(document.body.innerHTML).not.toContain(TOKEN);
    expect(sent("POST alerts/test")).toEqual([]);
    fireEvent.click(dialog().getByRole("button", { name: "Send a test message" }));
    // What the program advises is shown as it comes.
    await screen.findByText(
      "The bot may not write first. Open the bot in Telegram and test again.",
    );
    expect(dialog().getByText("The test message did not arrive")).toBeTruthy();
    server["POST alerts/test"] = { sent: true };
    fireEvent.click(dialog().getByRole("button", { name: "Send another test message" }));
    await screen.findByText("The test message was sent");
    fireEvent.click(dialog().getByRole("button", { name: "Done" }));
    await (await row("Telegram chat")).findByText(/^Is told since /);
  });

  it("empties the token field when the answer is no, and says which part is wrong", async () => {
    server["POST alerts"] = refused(400, "That cannot be a chat.");
    await signedIn("owner", "#/settings");
    await openSetup("Telegram chat");
    fill();
    fireEvent.click(dialog().getByRole("button", { name: "Save" }));
    await screen.findByText("That cannot be a chat.");
    expect((dialog().getByLabelText("Bot token") as HTMLInputElement).value).toBe("");
    expect((dialog().getByLabelText("Chat number") as HTMLInputElement).value).toBe(
      "-1001234567890",
    );
    expect(dialog().getByText(/The token field was emptied/)).toBeTruthy();
    expect(document.body.innerHTML).not.toContain(TOKEN);
  });

  it("asks for the password again, and sends the token once more only then", async () => {
    let confirmed = false;
    server["POST alerts"] = () =>
      confirmed ? {} : new Response('{"needs":"confirm"}', { status: 403 });
    server["POST me/confirm"] = () => {
      confirmed = true;
      return {};
    };
    await signedIn("owner", "#/settings");
    await openSetup("Telegram chat");
    fill();
    fireEvent.click(dialog().getByRole("button", { name: "Save" }));
    await screen.findByRole("dialog", { name: "Give your password again" });
    type("Password", "right password", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Continue" }));
    await screen.findByRole("dialog", { name: "The chat is set" });
    expect(sent("POST alerts")).toHaveLength(2);
    expect(document.body.innerHTML).not.toContain(TOKEN);
  });

  it("says that nobody is told when what is kept cannot be read", async () => {
    server["GET alerts"] = { ...SET, readable: false };
    await signedIn("owner", "#/settings");
    await screen.findByText("Nobody is told now");
    expect(screen.getByText("Cannot be read")).toBeTruthy();
    expect(button("Set them again…")).toBeTruthy();
    // A test cannot arrive, so none is offered before it is repaired.
    none("Send a test message");
    expect((await row("Telegram chat")).queryByText(/^Is told since /)).toBeNull();
  });

  it("counts down the wait between two tests", async () => {
    server["GET alerts"] = SET;
    server["POST alerts/test"] = refused(429, "wait", { "Retry-After": "21" });
    await signedIn("owner", "#/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Send a test message" }));
    await screen.findByText(/once in 30 seconds\. Try again in 21 seconds/);
    // Off, and still a button the keyboard is on: pressing it again sends nothing.
    expect(button("Send a test message").getAttribute("aria-disabled")).toBe("true");
    expect(button("Send a test message").disabled).toBe(false);
    click("Send a test message");
    expect(sent("POST alerts/test")).toHaveLength(1);
  });

  it("removes the chat after asking", async () => {
    server["GET alerts"] = SET;
    server["DELETE alerts"] = () => {
      server["GET alerts"] = { set: false };
      return {};
    };
    await signedIn("owner", "#/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Remove…" }));
    expect(sent("DELETE alerts")).toEqual([]);
    expect(dialog().getByText(/nobody is told\s+any more/)).toBeTruthy();
    fireEvent.click(dialog().getByRole("button", { name: "Remove" }));
    await screen.findByText("Nobody is told.", { selector: "strong" });
    expect(sent("DELETE alerts")).toHaveLength(1);
  });

  it("says on Problems that a watched app tells nobody, and leads only an owner to the settings", async () => {
    const watched = {
      number: 3,
      name: "shop",
      environment: "apps",
      watch: "on",
      looked: 100,
      waiting: 0,
      problems: [],
    };
    server["GET problems"] = [{ ...watched, told: false }];
    await signedIn("owner", "#/problems");
    await screen.findByText("Nobody is told about problems of shop");
    expect(screen.getByText("Nobody is told when it has a problem.")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Set up alerts" }).getAttribute("href")).toBe(
      "#/settings",
    );
    cleanup();
    await signedIn("viewer", "#/problems");
    await screen.findByText("Nobody is told about problems of shop");
    expect(screen.queryByRole("link", { name: "Set up alerts" })).toBeNull();
    expect(screen.getByText(/an owner can set up alerts in Settings/)).toBeTruthy();
    cleanup();
    server["GET problems"] = [{ ...watched, told: true }];
    await signedIn("viewer", "#/problems");
    await screen.findByText(/An alert is sent when a problem starts/);
    expect(screen.queryByText(/Nobody is told/)).toBeNull();
  });

  it.each(["viewer", "operator", "admin"] as const)(
    "shows %s the three destinations without controls or addresses",
    async (role) => {
      server["GET alerts"] = { ...SET, webhook: { set: true }, email: { set: false } };
      if (role === "admin") {
        await signedIn(role, "#/settings");
      } else {
        render(<Alerts me={me(role)} />);
      }
      await screen.findByText("2 destinations are told");
      if (role !== "admin") {
        expect(sent("GET settings")).toEqual([]);
      }
      expect((await row("Telegram chat")).getByText(/^Is told since /)).toBeTruthy();
      expect((await row("Webhook")).getByText("Is told")).toBeTruthy();
      expect((await row("Email")).getByText("Not set")).toBeTruthy();
      expect(screen.getAllByText("An owner can set this.")).toHaveLength(1);
      for (const name of NAMES) {
        const group = await screen.findByRole("group", { name });
        expect(within(group).queryByRole("button")).toBeNull();
        expect(group.querySelector("input, textarea, select, a")).toBeNull();
      }
    },
  );

  it.each([SET, { set: false }])(
    "shows an owner all rows on an older server (%j)",
    async (state) => {
      server["GET alerts"] = state;
      await signedIn("owner", "#/settings");
      await screen.findByText(state.set ? "1 destination is told" : "Nobody is told");
      const chat = await row("Telegram chat");
      expect(chat.getByText(state.set ? /^Is told since / : "Not set")).toBeTruthy();
      expect(chat.getByRole("button", { name: state.set ? "Replace…" : "Set up…" })).toBeTruthy();
      for (const name of ["Webhook", "Email"] as const) {
        const group = await row(name);
        expect(group.getByText("Not set")).toBeTruthy();
        expect(group.getByRole("button", { name: "Set up…" })).toBeTruthy();
        expect(group.queryByRole("button", { name: "Remove…" })).toBeNull();
        expect(group.queryByRole("button", { name: "Send a test message" })).toBeNull();
      }
      expect(screen.queryByText("An owner can set this.")).toBeNull();
    },
  );

  it.each(["I have copied it", "Escape", "Close"])(
    "shows a new webhook secret once and clears it on %s",
    async (close) => {
      const secret = "whsec_invented-for-testing";
      server["POST alerts/webhook"] = () => {
        server["GET alerts"] = { set: false, webhook: { set: true, since: SET.since } };
        return { secret };
      };
      await signedIn("owner", "#/settings");
      await openSetup("Webhook");
      const address = dialog().getByLabelText("Address") as HTMLInputElement;
      expect(address.type).toBe("url");
      expect(address.required).toBe(true);
      type("Address", " https://receiver.example.com/alerts ", dialog());
      fireEvent.click(dialog().getByRole("button", { name: "Save" }));
      const stored = await screen.findByRole("dialog", { name: "The webhook is set" });
      const copy = within(stored).getByLabelText("Secret") as HTMLTextAreaElement;
      expect(copy.value).toBe(secret);
      expect(within(stored).getByRole("button", { name: "Copy" })).toBeTruthy();
      expect(
        within(stored).getByText(
          /^This secret is shown this once\. Your receiver checks every message with it/,
        ),
      ).toBeTruthy();
      expect(sent("POST alerts/webhook").map(({ body }) => body)).toEqual([
        { url: "https://receiver.example.com/alerts" },
      ]);
      if (close === "Escape") {
        // The native dialog sends a cancel event when Escape is pressed.
        fireEvent(stored, new Event("cancel", { cancelable: true }));
      } else {
        fireEvent.click(within(stored).getByRole("button", { name: close }));
      }
      expect(screen.queryByRole("dialog", { name: "The webhook is set" })).toBeNull();
      expect(document.body.innerHTML).not.toContain(secret);
      expect((await row("Webhook")).queryByLabelText("Secret")).toBeNull();
      await (await row("Webhook")).findByText(/^Is told since /);
      fireEvent.click((await row("Webhook")).getByRole("button", { name: "Replace…" }));
      expect(
        dialog().getByText("Saving makes a new secret. The old one stops working."),
      ).toBeTruthy();
      expect(dialog().queryByLabelText("Secret")).toBeNull();
    },
  );

  const PASSWORD = " invented-password ";
  const fillEmail = (password = PASSWORD, to = "a@example.com, b@example.com ,") => {
    type("Server", " smtps://mail.example.com:465 ", dialog());
    type("User", " invented-user ", dialog());
    type("Password", password, dialog());
    type("From", " alerts@example.com ", dialog());
    type("To", to, dialog());
  };

  it("stores exactly the email settings, clears the password, and offers a test", async () => {
    server["POST alerts/email"] = () => {
      server["GET alerts"] = { set: false, email: { set: true } };
      return {};
    };
    server["POST alerts/email/test"] = { sent: true };
    await signedIn("owner", "#/settings");
    await openSetup("Email");
    fillEmail();
    const password = dialog().getByLabelText("Password") as HTMLInputElement;
    expect(password.type).toBe("password");
    expect(password.autocomplete).toBe("off");
    expect(password.hasAttribute("data-1p-ignore")).toBe(true);
    expect(password.getAttribute("data-lpignore")).toBe("true");
    fireEvent.click(dialog().getByRole("button", { name: "Save" }));
    const stored = within(await screen.findByRole("dialog", { name: "Email is set" }));
    expect(sent("POST alerts/email").map(({ body }) => body)).toEqual([
      {
        server: "smtps://mail.example.com:465",
        user: "invented-user",
        password: PASSWORD,
        from: "alerts@example.com",
        to: ["a@example.com", "b@example.com"],
      },
    ]);
    expect(stored.getByText("Nothing was sent yet.")).toBeTruthy();
    expect(stored.queryByLabelText("Password")).toBeNull();
    expect(document.body.innerHTML).not.toContain(PASSWORD.trim());
    expect(sent("POST alerts/email/test")).toEqual([]);
    const test = stored.getByRole("button", { name: "Send a test message" });
    await waitFor(() => expect(document.activeElement).toBe(test));
    fireEvent.click(test);
    await stored.findByText("Look for the message in the inbox.");
    fireEvent.click(stored.getByRole("button", { name: "Done" }));
    expect((await row("Email")).getByText("Is told")).toBeTruthy();
    expect((await row("Email")).getByText("Look for the message in the inbox.")).toBeTruthy();
  });

  it("refuses email with a user but no password before sending", async () => {
    await signedIn("owner", "#/settings");
    await openSetup("Email");
    fillEmail("");
    fireEvent.click(dialog().getByRole("button", { name: "Save" }));
    const problem = await dialog().findByText(
      "Give both a user and a password, or leave both empty.",
    );
    const password = dialog().getByLabelText("Password");
    expect(password.getAttribute("aria-invalid")).toBe("true");
    expect(password.getAttribute("aria-describedby")).toBe(problem.id);
    expect(sent("POST alerts/email")).toEqual([]);
  });

  it.each([
    ", ,",
    "a@example.com, b@example.com, c@example.com, d@example.com, e@example.com, f@example.com",
  ])("refuses an email recipient count outside one to five (%s)", async (to) => {
    await signedIn("owner", "#/settings");
    await openSetup("Email");
    fillEmail(PASSWORD, to);
    fireEvent.click(dialog().getByRole("button", { name: "Save" }));
    const problem = await dialog().findByRole("alert");
    expect(problem.textContent).toMatch(/one to five/);
    const field = dialog().getByLabelText("To");
    expect(field.getAttribute("aria-invalid")).toBe("true");
    expect(field.getAttribute("aria-describedby")).toBe(problem.id);
    expect(sent("POST alerts/email")).toEqual([]);
  });

  it("shows the email refusal and empties the password", async () => {
    server["POST alerts/email"] = refused(400, "That cannot be a mail server.");
    await signedIn("owner", "#/settings");
    await openSetup("Email");
    fillEmail();
    fireEvent.click(dialog().getByRole("button", { name: "Save" }));
    await dialog().findByText("That cannot be a mail server.");
    expect((dialog().getByLabelText("Password") as HTMLInputElement).value).toBe("");
    expect(dialog().getByText(/The password field was emptied/)).toBeTruthy();
    expect(document.body.innerHTML).not.toContain(PASSWORD.trim());
  });

  it("shows webhook test advice and the wait in the webhook row only", async () => {
    server["GET alerts"] = { ...SET, webhook: { set: true }, email: { set: true } };
    const advice = "Check that your receiver accepts the message.";
    server["POST alerts/webhook/test"] = { sent: false, reason: "refused", advice };
    await signedIn("owner", "#/settings");
    const webhook = await row("Webhook");
    const test = webhook.getByRole("button", { name: "Send a test message" });
    fireEvent.click(test);
    await webhook.findByText(advice);
    for (const name of ["Telegram chat", "Email"] as const) {
      expect((await row(name)).queryByText(advice)).toBeNull();
    }
    server["POST alerts/webhook/test"] = refused(429, "wait", { "Retry-After": "18" });
    fireEvent.click(test);
    await webhook.findByText(/Try again in 18 seconds/);
    expect(test.getAttribute("aria-disabled")).toBe("true");
    for (const name of ["Telegram chat", "Email"] as const) {
      const group = await row(name);
      expect(group.queryByText(/Try again/)).toBeNull();
      expect(
        group.getByRole("button", { name: "Send a test message" }).getAttribute("aria-disabled"),
      ).toBe("false");
    }
  });

  it.each([
    ["Webhook", "alerts/webhook", "webhook", ["Telegram chat", "Email"]],
    ["Email", "alerts/email", "email", ["Telegram chat", "Webhook"]],
    ["Telegram chat", "alerts", "set", ["Webhook", "Email"]],
  ] as const)(
    "asks before removing %s and keeps the other destinations",
    async (name, path, key, others) => {
      const state = { ...SET, webhook: { set: true }, email: { set: true } };
      server["GET alerts"] = state;
      server[`DELETE ${path}`] = () => {
        server["GET alerts"] = { ...state, [key]: key === "set" ? false : { set: false } };
        return {};
      };
      await signedIn("owner", "#/settings");
      const target = await row(name);
      fireEvent.click(target.getByRole("button", { name: "Remove…" }));
      expect(sent(`DELETE ${path}`)).toEqual([]);
      expect(dialog().getByText(/The other alert settings stay as they are/)).toBeTruthy();
      fireEvent.click(dialog().getByRole("button", { name: "Remove" }));
      await target.findByText("Not set");
      expect(sent(`DELETE ${path}`)).toHaveLength(1);
      await screen.findByText("2 destinations are told");
      for (const other of others) {
        expect((await row(other)).getByText(/^Is told/)).toBeTruthy();
      }
    },
  );

  it.each([
    [
      "webhook",
      "set the webhook for alerts",
      "removed the webhook for alerts",
      "sent a test message to the webhook",
    ],
    ["email", "set up email alerts", "removed email alerts", "sent an email test message"],
  ])("has words for what was done with %s", (kind, set, removed, tested) => {
    expect(deed("alerts_set", kind, "")).toBe(set);
    expect(deed("alerts_removed", kind, "")).toBe(removed);
    expect(deed("alerts_tested", kind, "")).toBe(tested);
  });

  it("has words for what was done with the chat", () => {
    expect(deed("alerts_set", "telegram", "")).toBe("set the chat that is told of problems");
    expect(deed("alerts_removed", "telegram", "")).toBe(
      "removed the chat that is told of problems",
    );
    expect(deed("alerts_tested", "telegram", "")).toBe(
      "sent a test message to the chat of the alerts",
    );
  });
});

describe("copies in S3 storage", () => {
  const SET = { set: true, sent: 1_800_000_000, sending: false, problem: null };
  const SECRET = "invented-secret";
  const WORDS = "invented words to seal";
  const fill = () => {
    type("Address of the storage", "https://s3.example.com", dialog());
    type("Bucket", "copies", dialog());
    type("Folder in the bucket", " my-server ", dialog());
    type("Access key", "server", dialog());
    type("Secret key", SECRET, dialog());
    type("Passphrase", WORDS, dialog());
    type("Passphrase, once more", WORDS, dialog());
    fireEvent.click(dialog().getByRole("checkbox"));
  };

  it("shows an admin how it stands, and gives only an owner the buttons", async () => {
    server["GET copies"] = SET;
    await signedIn("admin", "#/settings");
    await screen.findByText(/Last backup of this panel in the storage/);
    for (const name of ["Send a copy now", "Replace…", "Stop…", "Set up copies…"]) none(name);
    cleanup();
    server["GET copies"] = { ...SET, problem: "sending failed 5m ago; there is no good one" };
    await signedIn("owner", "#/settings");
    await screen.findByText("The copies need attention");
    expect(button("Send a copy now")).toBeTruthy();
  });

  it("is not in the panel of a workspace, which sends nothing", async () => {
    server["GET workspace"] = { name: "Shop workspace", environments: [] };
    await signedIn("owner", "#/settings");
    await screen.findByText("Nobody is told.", { selector: "strong" });
    expect(screen.queryByText("Copies in S3 storage")).toBeNull();
    expect(sent("GET copies")).toEqual([]);
  });

  it("sets a storage and keeps nothing of the secrets", async () => {
    server["POST copies"] = () => {
      server["GET copies"] = { ...SET, sent: null };
      return { new: true };
    };
    await signedIn("owner", "#/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Set up copies…" }));
    fill();
    fireEvent.click(dialog().getByRole("button", { name: "Try and save" }));
    await screen.findByRole("dialog", { name: "The storage is set" });
    expect(sent("POST copies")[0]?.body).toEqual({
      address: "https://s3.example.com",
      bucket: "copies",
      folder: "my-server",
      region: "",
      key: "server",
      secret: SECRET,
      passphrase: WORDS,
    });
    expect(document.body.innerHTML).not.toContain(SECRET);
    fireEvent.click(dialog().getByRole("button", { name: "Done" }));
    await screen.findByText("No backup of this panel is in this storage yet.");
  });

  it("does not send two passphrases that differ, or without the promise to keep it", async () => {
    await signedIn("owner", "#/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Set up copies…" }));
    fill();
    const again = dialog().getByLabelText("Passphrase, once more") as HTMLInputElement;
    expect(again.checkValidity()).toBe(true);
    type("Passphrase, once more", "something else", dialog());
    expect(again.checkValidity()).toBe(false);
    const promise = dialog().getByRole("checkbox") as HTMLInputElement;
    fireEvent.click(promise);
    expect(promise.checkValidity()).toBe(false);
  });

  it("empties the secrets when the storage says no, and keeps the rest", async () => {
    server["POST copies"] = refused(400, "the storage did not take it: Access Denied");
    const shown = vi.fn();
    Element.prototype.scrollIntoView = shown;
    await signedIn("owner", "#/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Set up copies…" }));
    fill();
    fireEvent.click(dialog().getByRole("button", { name: "Try and save" }));
    await screen.findByText(/Access Denied/);
    // The form is longer than most screens, so the refusal is brought into view.
    await waitFor(() => expect(shown).toHaveBeenCalled());
    // The pretend browser has none of its own.
    Reflect.deleteProperty(Element.prototype, "scrollIntoView");
    const value = (label: string) => (dialog().getByLabelText(label) as HTMLInputElement).value;
    expect(["Secret key", "Passphrase", "Passphrase, once more"].map(value)).toEqual(["", "", ""]);
    expect(value("Bucket")).toBe("copies");
  });

  it("sends a copy now, once at a time, and says how it went", async () => {
    server["GET copies"] = SET;
    let answer: (value: unknown) => void = () => {};
    server["POST copies/send"] = () => new Promise((done) => (answer = done));
    await signedIn("owner", "#/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Send a copy now" }));
    fireEvent.click(await screen.findByRole("button", { name: "Sending…" }));
    await act(async () => answer({ bytes: 48_000 }));
    await screen.findByText(/is in the storage, 48 kB large/);
    expect(sent("POST copies/send")).toHaveLength(1);
    server["POST copies/send"] = refused(400, "the storage did not take it: no answer");
    fireEvent.click(await screen.findByRole("button", { name: "Send a copy now" }));
    await screen.findByText(/no answer/);
    expect(screen.queryByText("The copy arrived")).toBeNull();
  });

  it("stops after asking", async () => {
    server["GET copies"] = SET;
    server["DELETE copies"] = () => {
      server["GET copies"] = { set: false };
      return {};
    };
    await signedIn("owner", "#/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Stop…" }));
    expect(sent("DELETE copies")).toEqual([]);
    fireEvent.click(dialog().getByRole("button", { name: "Stop" }));
    await screen.findByText("No storage is set.");
  });

  it("has words for what was done with the storage", () => {
    expect(deed("copies_set", "s3", "")).toBe("set the S3 storage for copies");
    expect(deed("copies_removed", "s3", "")).toBe("removed the S3 storage for copies");
    expect(deed("copy_sent", "s3", "")).toBe("asked for a copy of the panel in S3 storage");
  });
});

describe("a new app", () => {
  it.each(["owner", "viewer"] as const)("shows an empty stack list for an %s", async (role) => {
    server["GET stacks"] = [];
    await signedIn(role);
    const card = within(
      (await screen.findByText("No stacks yet")).closest("section") as HTMLElement,
    );
    expect(card.getByText("orcargo stacks add <folder>:<environment>")).toBeTruthy();
    if (role === "owner") {
      expect(
        card.getByText("You can create an app here from code, an image or the catalogue."),
      ).toBeTruthy();
      fireEvent.click(card.getByRole("button", { name: "New app from code" }));
      expect(dialog().getByRole("button", { name: "Build and start" })).toBeTruthy();
    } else {
      none("New app from code");
      expect(card.queryByText(/You can create an app/)).toBeNull();
    }
  });

  it("reads the version from the tag of an image", () => {
    expect(tagOf("")).toEqual({ kind: "none" });
    expect(tagOf("nginx:1.28")).toEqual({ kind: "version", tag: "1.28" });
    expect(tagOf("registry.example:5000/team/app")).toEqual({ kind: "missing" });
    expect(tagOf("registry.example:5000/team/app:2")).toEqual({ kind: "version", tag: "2" });
    expect(tagOf("nginx:latest")).toEqual({ kind: "latest" });
    expect(tagOf("nginx@sha256:abc")).toEqual({ kind: "digest" });
  });

  it("warns about an image without a version, and says that no backup is made", async () => {
    await signedIn("owner");
    fireEvent.click(await screen.findByRole("button", { name: "New app from an image" }));
    expect(dialog().getByText(/Orcargo makes no backup of an app made from an image/)).toBeTruthy();
    type("Image", "nginx", dialog());
    expect(dialog().getByText("This image has no tag")).toBeTruthy();
    expect(dialog().getByText(/an update cannot refresh it/)).toBeTruthy();
    type("Image", "nginx:latest", dialog());
    expect(dialog().getByText("The tag “latest” is not a version")).toBeTruthy();
    type("Image", "nginx@sha256:abc", dialog());
    expect(dialog().getByText(/will stay at exactly this image/)).toBeTruthy();
    type("Image", "nginx:1.28", dialog());
    expect(dialog().getByText("1.28")).toBeTruthy();
    expect(dialog().queryByText(/an update cannot refresh it/)).toBeNull();
  });

  it("is not started, and one button starts it and shows the change", async () => {
    server["POST apps/image"] = { number: 3, can_update: false };
    server["POST stacks/3/act"] = { id: 9 };
    await signedIn("owner");
    fireEvent.click(await screen.findByRole("button", { name: "New app from an image" }));
    type("App name", "site", dialog());
    type("Image", "nginx@sha256:abc", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Create app" }));
    await screen.findByText("site is made, and not started yet");
    expect(screen.getByText(/counts as a problem after\s+about two minutes/)).toBeTruthy();
    expect(screen.getByText(/stays at the image it was made with/)).toBeTruthy();
    expect(sent("POST stacks/3/act")).toEqual([]);
    click("Start site now");
    await waitFor(() => expect(sent("POST stacks/3/act")[0]?.body).toEqual({ do: "start_all" }));
    await waitFor(() => expect(location.hash).toBe("#/stacks/3/change/9"));
  });
});

describe("the first build of an app", () => {
  const version = "20270101-110001";
  const build = {
    id: 9,
    title: `Build ${version}`,
    started: 100,
    finished: null,
    running: true,
    problem: null,
    question: null,
    lines: [],
    next: 0,
  };
  const failed = {
    ...build,
    running: false,
    finished: 120,
    problem: "The build command exited with code 1.\n\nAn invented program detail.",
  };
  const giveBuild = (one: object) => {
    server["GET stacks/3/job"] = one;
    server["GET stacks/3/jobs"] = [one];
  };

  beforeEach(() => {
    server["GET stacks"] = [{ ...STACK, version, managed: true, from_code: true }];
    server["GET stacks/3/status"] = {
      ...REPORT,
      outcome: "fail",
      services: [
        {
          ...REPORT.services[0],
          container: "",
          version: "-",
          state: "not started",
          since: "",
          health: "-",
          outcome: "fail",
        },
      ],
      findings: [{ label: "application", outcome: "unknown", detail: "the image is missing" }],
    };
    server["GET stacks/3/git"] = { git: null };
    server["GET addresses"] = names([]);
    giveBuild(build);
  });

  it("shows quiet progress on the stack and keeps the build output available", async () => {
    giveBuild({
      ...build,
      lines: [`Building version ${version}. Files that go along: 2, 4 kB.`, "#12 building"],
      next: 2,
    });
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("Building its first version");
    expect(
      screen.getByText(/starts automatically when the build is done, and you can leave/),
    ).toBeTruthy();
    expect(screen.queryByText("Fix this")).toBeNull();
    expect(screen.queryByText("the image is missing")).toBeNull();
    none("Update…");
    click("Show progress");
    expect(await dialog().findByText("#12 building", { exact: false })).toBeTruthy();
    expect(dialog().getByRole("list", { name: "How far it is" })).toBeTruthy();
  });

  it("uses the activity already loaded on the list", async () => {
    const entry = {
      source: "job",
      at: 100,
      stack: 3,
      job: 9,
      title: build.title,
      running: true,
      finished: null,
      problem: null,
    };
    server["GET activity"] = { entries: [entry], next: null, unread: [] };
    await signedIn("viewer");
    const row = within(await screen.findByRole("listitem", { name: "shop dev" }));
    expect(await row.findByText("Building its first version")).toBeTruthy();
    expect(row.queryByText("Fix this")).toBeNull();
    expect(sent("GET stacks/3/jobs")).toHaveLength(0);
    expect(sent("GET stacks/3/job")).toHaveLength(0);
  });

  it.each(["zip", "git"] as const)(
    "offers the existing %s window after a failure",
    async (from) => {
      giveBuild(failed);
      if (from === "git") {
        server["GET stacks/3/git"] = {
          git: { address: "https://git.example.org/tea/menu.git", branch: null },
        };
        server["GET stacks/3/history"] = {
          attempts: [
            {
              kind: "install",
              from: version,
              to: version,
              started: 110,
              finished: 120,
              before: null,
              ending: "failed",
              message: failed.problem,
            },
          ],
        };
      }
      await signedIn("owner", "#/stacks/3");
      const callout = within(
        (await screen.findByText("The first version did not start")).closest(
          '[role="alert"]',
        ) as HTMLElement,
      );
      expect(callout.getByText("The build command exited with code 1.")).toBeTruthy();
      expect(callout.queryByText(/invented program detail/)).toBeNull();
      none("Update…");
      fireEvent.click(callout.getByRole("button", { name: "See the output" }));
      expect(await dialog().findByText("It did not work")).toBeTruthy();
      fireEvent.click(dialog().getByRole("button", { name: "Close" }));
      fireEvent.click(
        await callout.findByRole("button", {
          name: from === "git" ? "Build the newest commit…" : "Send a new zip file…",
        }),
      );
      expect(dialog().getByRole("button", { name: "Build and start" })).toBeTruthy();
      if (from === "zip") expect(dialog().getByLabelText(/Zip file with the code/)).toBeTruthy();
    },
  );

  it("stays calm until the page looked again after the first version began to run", async () => {
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("Building its first version");
    // The history knows of the start already, and the change still has its last words to say.
    const began = { kind: "install", from: version, to: version, started: 110, finished: 120 };
    server["GET stacks/3/history"] = {
      attempts: [{ ...began, before: null, ending: "succeeded", message: "" }],
    };
    const before = sent("GET stacks/3/history").length;
    click("Refresh");
    await waitFor(() => expect(sent("GET stacks/3/history").length).toBeGreaterThan(before));
    await act(async () => {});
    expect(screen.getByText("Building its first version")).toBeTruthy();
    expect(screen.queryByText("Fix this")).toBeNull();
  });

  it("looks again as soon as one answer says that the change ended", async () => {
    // The list of changes is asked less often, and still says that it runs.
    server["GET stacks/3/job"] = { ...build, running: false, finished: 120 };
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("Services");
    await waitFor(() => none("Show progress"));
    expect(screen.queryByText(/A change is running\./)).toBeNull();
  });

  it("leads to the log of an app that stopped by itself", async () => {
    giveBuild(failed);
    const report = server["GET stacks/3/status"] as { services: object[] };
    server["GET stacks/3/status"] = {
      ...report,
      services: report.services.map((one) => ({ ...one, container: "shop-app-1" })),
    };
    server["GET stacks/3/logs"] = [
      { time: "2026-12-25T10:00:00.000000000Z", text: "cannot find the settings file" },
    ];
    await signedIn("owner", "#/stacks/3");
    fireEvent.click(await screen.findByRole("button", { name: "See the log of the app" }));
    expect(await dialog().findByText(/cannot find the settings file/)).toBeTruthy();
  });

  it("asks for the activity again on the way to another screen", async () => {
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("Building its first version");
    const before = sent("GET activity").length;
    window.location.hash = "#/stacks";
    await waitFor(() => expect(sent("GET activity").length).toBe(before + 1));
  });

  it("shows a viewer the first failure without program text or recovery buttons", async () => {
    giveBuild(failed);
    await signedIn("viewer", "#/stacks/3");
    await screen.findByText("The first version did not start");
    expect(screen.queryByText(/build command exited|invented program detail/)).toBeNull();
    none("See the output");
    none("Send a new zip file…");
    expect(sent("GET stacks/3/job")).toHaveLength(0);
  });

  it.each(["address", "no address", "operator"] as const)(
    "shows a finished build with %s",
    async (kind) => {
      const lines = [
        `Version ${version} is built.`,
        `shop, dev: first start of ${version}.`,
        `Waiting until ${version} is healthy, at most 2 minutes.`,
        `NOT verified that ${version} works, only that it runs: set a health check.`,
        `${version} runs.`,
      ];
      giveBuild({ ...build, running: false, finished: 120, lines, next: lines.length });
      if (kind === "address") server["GET addresses"] = names([address("shop.localhost")]);
      await signedIn(kind === "operator" ? "operator" : "owner", "#/stacks/3/change/9");
      await screen.findByRole("dialog", { name: build.title });
      await dialog().findByText(`${version} runs.`);
      expect(
        dialog().getByText("Only running was verified. An owner can set a health page under Code."),
      ).toBeTruthy();
      if (kind === "address") {
        expect(
          (await dialog().findByRole("link", { name: "Open the app" })).getAttribute("href"),
        ).toBe("http://shop.localhost");
      } else if (kind === "no address") {
        fireEvent.click(await dialog().findByRole("button", { name: "Give it an address" }));
        expect(location.hash).toBe("#/addresses");
      } else {
        expect(dialog().queryByRole("button", { name: "Give it an address" })).toBeNull();
      }
    },
  );
});

describe("an app from code", () => {
  const choose = (size = 10) => {
    const file = new File(["PK"], "blog.zip", { type: "application/zip" });
    Object.defineProperty(file, "size", { value: size });
    fireEvent.change(dialog().getByLabelText(/Zip file with the code/), {
      target: { files: [file] },
    });
    return file;
  };
  // jsdom holds a file field that a test filled for empty, and would not send the form of a click.
  const submit = (button: string) => {
    const form = dialog().getByRole<HTMLButtonElement>("button", { name: button }).form;
    if (form) fireEvent.submit(form);
  };

  it("sends the file once, also when the name is refused, and shows the build", async () => {
    server["POST uploads"] = { upload: "abc" };
    server["POST apps/code"] = refused(400, "this name cannot be used");
    await signedIn("owner");
    fireEvent.click(await screen.findByRole("button", { name: "New app from code" }));
    type("App name", "shop", dialog());
    const file = choose();
    submit("Build and start");
    await screen.findByText("This name cannot be used.");
    server["POST apps/code"] = { number: 3, id: 1 };
    submit("Build and start");
    await waitFor(() => expect(location.hash).toBe("#/stacks/3/change/1"));
    expect(sent("POST uploads").map((one) => one.body)).toEqual([file]);
    expect(sent("POST apps/code")[1]?.body).toEqual({
      name: "shop",
      upload: "abc",
      file: "blog.zip",
      entries: { data: null, before: null, health: null },
    });
  });

  it("gets a new version, and a file that is gone is sent again", async () => {
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = { git: null };
    server["POST uploads"] = { upload: "abc" };
    server["POST stacks/3/build"] = refused(410, "the file is not here any more; send it again");
    await signedIn("owner", "#/stacks/3");
    fireEvent.click(await screen.findByRole("button", { name: "New version from a zip file…" }));
    choose();
    submit("Build and update");
    await screen.findByText(/not here any more/);
    server["POST stacks/3/build"] = { id: 4 };
    submit("Build and update");
    await waitFor(() => expect(location.hash).toBe("#/stacks/3/change/4"));
    expect(sent("POST uploads")).toHaveLength(2);
    expect(sent("POST stacks/3/build").map((one) => one.body)).toEqual([
      { upload: "abc", file: "blog.zip" },
      { upload: "abc", file: "blog.zip" },
    ]);
  });

  it("says before sending that a file is too large", async () => {
    await signedIn("owner");
    fireEvent.click(await screen.findByRole("button", { name: "New app from code" }));
    choose(300_000_000);
    const field = dialog().getByLabelText<HTMLInputElement>(/Zip file with the code/);
    expect(field.validationMessage).toBe("This file has 300 MB. At most 200 MB can be sent.");
  });

  it("is offered to an owner only, and only for an app that Orcargo builds", async () => {
    server["GET stacks"] = [{ ...STACK, managed: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = { git: null };
    await signedIn("owner", "#/stacks/3");
    await screen.findByRole("button", { name: "Remove app…" });
    expect(screen.queryByRole("button", { name: /New version from a zip/ })).toBeNull();
    cleanup();
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    await signedIn("admin", "#/stacks/3");
    await screen.findByRole("button", { name: "Remove from this list…" });
    expect(screen.queryByRole("button", { name: /New version from a zip/ })).toBeNull();
  });

  const SSH = "git@git.example.com:team/blog.git";
  const SERVER = { server: { kind: "ED25519", fingerprint: "SHA256:invented" } };
  const fromGit = async (address: string) => {
    fireEvent.click(await screen.findByRole("button", { name: "New app from code" }));
    type("App name", "blog", dialog());
    fireEvent.click(dialog().getByRole("radio", { name: /A Git server/ }));
    type("Address of the repository", address, dialog());
  };

  it("comes from a Git server once the person agreed to its key, and waits for the deploy key", async () => {
    server["POST git/look"] = SERVER;
    server["POST apps/git"] = refused(409, "the Git server shows another key; look at it again");
    await signedIn("owner");
    await fromGit(SSH);
    expect(dialog().queryByLabelText("Token (optional)")).toBeNull();
    submit("Look at the server");
    await screen.findByText("SHA256:invented");
    expect(sent("POST apps/git")).toEqual([]);
    submit("Yes, it is the same");
    await screen.findByText(/shows another key/);
    // It is looked at again, and not taken for agreed.
    submit("Look at the server");
    await screen.findByText("SHA256:invented");
    server["POST apps/git"] = { number: 3, key: "ssh-ed25519 AAAA orcargo" };
    submit("Yes, it is the same");
    await waitFor(() => expect(location.hash).toBe("#/stacks/3"));
    expect(sent("POST apps/git")[1]?.body).toEqual({
      name: "blog",
      git: { address: SSH, branch: null, token: null, fingerprint: "SHA256:invented" },
      entries: { data: null, before: null, health: null },
      follow: true,
    });
    expect(sent("POST stacks/3/build")).toEqual([]);
  });

  it("is built at once from an address with https", async () => {
    server["POST apps/git"] = { number: 3, key: null };
    server["POST stacks/3/build"] = { id: 1 };
    await signedIn("owner");
    await fromGit("https://git.example.com/team/blog.git");
    type("Token (optional)", "tok-1", dialog());
    submit("Build and start");
    await waitFor(() => expect(location.hash).toBe("#/stacks/3/change/1"));
    expect(sent("POST git/look")).toEqual([]);
    expect(sent("POST apps/git")[0]?.body).toMatchObject({ git: { token: "tok-1" } });
    expect(sent("POST stacks/3/build")[0]?.body).toEqual({});
  });

  it("shows its key and builds the newest commit", async () => {
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = {
      git: {
        address: SSH,
        branch: "next",
        key: "ssh-ed25519 AAAA orcargo",
        token: false,
        follow: null,
      },
    };
    server["POST stacks/3/build"] = { id: 4 };
    await signedIn("owner", "#/stacks/3");
    const key = await screen.findByLabelText<HTMLTextAreaElement>("Public key of this app");
    expect(key.value).toBe("ssh-ed25519 AAAA orcargo");
    click("Build the newest commit…");
    fireEvent.click(dialog().getByRole("button", { name: "Build and update" }));
    await waitFor(() => expect(location.hash).toBe("#/stacks/3/change/4"));
    expect(deed("git_set", "3: blog default", "")).toBe("set the Git server of blog default");
  });

  it("follows new commits unless the person takes the tick away", async () => {
    server["POST apps/git"] = { number: 3, key: "ssh-ed25519 AAAA orcargo" };
    await signedIn("owner");
    await fromGit("https://git.example.com/team/blog.git");
    const box = dialog().getByRole<HTMLInputElement>("checkbox", { name: /New commits go live/ });
    expect(box.checked).toBe(true);
    fireEvent.click(box);
    submit("Build and start");
    await waitFor(() => expect(sent("POST apps/git")[0]?.body).toMatchObject({ follow: false }));
  });

  it("says whether new commits go live, and an owner switches it", async () => {
    const none = { version: null, since: null, why: null };
    const git = { address: SSH, branch: "next", key: null, token: false };
    const shows = (follow: object | null) => {
      server["GET stacks/3/git"] = { git: { ...git, follow } };
    };
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    shows({ ...none, state: "off" });
    server["POST stacks/3/follow"] = () => {
      shows({ ...none, state: "on" });
      return {};
    };
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("New commits do not go live by themselves.");
    click("Switch this on…");
    expect(dialog().getByText(/Whoever may push to the branch/)).toBeTruthy();
    submit("Switch on");
    await screen.findByText("New commits go live by themselves.");
    expect(sent("POST stacks/3/follow")[0]?.body).toEqual({ on: true });
    click("Switch this off…");
    submit("Switch off");
    await waitFor(() => expect(sent("POST stacks/3/follow")[1]?.body).toEqual({ on: false }));
    expect(deed("follow", "3: blog default, on", "")).toBe(
      "chose that new commits of blog default go live by themselves",
    );
    expect(deed("follow", "3: blog default, off", "")).toBe(
      "chose that only a person starts new versions of blog default",
    );
  });

  it("says why new commits wait, and going on is one press", async () => {
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = {
      git: {
        address: SSH,
        branch: null,
        key: null,
        token: false,
        follow: { state: "paused", version: "20270115-080000", since: 1800000000, why: null },
      },
    };
    await signedIn("owner", "#/stacks/3");
    await screen.findByText(/Somebody went back to 20270115-080000/);
    expect(screen.getByRole("button", { name: "Switch this on…" })).toBeTruthy();
  });

  const withWebhook = (state: string, webhook: object | null) => {
    const follow = { state, version: null, since: null, why: null };
    const git = { address: SSH, branch: null, key: null, token: false, follow };
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = { git };
    server["GET stacks/3/webhook"] = { webhook };
  };
  const HOOK = "https://blog.example.com/.well-known/orcargo/hook/0123";

  it("gets a webhook, and its secret is shown once", async () => {
    withWebhook("on", null);
    server["POST stacks/3/webhook"] = () => {
      withWebhook("on", { addresses: [HOOK], missing: [] });
      return { secret: "invented-secret" };
    };
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("It has no webhook.");
    click("Set up a webhook…");
    submit("Set up");
    expect((await screen.findByLabelText<HTMLTextAreaElement>("Secret")).value).toBe(
      "invented-secret",
    );
    expect(sent("POST stacks/3/webhook")[0]?.body).toEqual({ on: true });
    await screen.findByText("It has a webhook.");
    fireEvent.click(dialog().getByRole("button", { name: "I have copied it" }));
    expect(screen.queryByLabelText("Secret")).toBeNull();
    const address = screen.getByLabelText<HTMLTextAreaElement>("Address of the webhook");
    expect(address.value).toBe(HOOK);
    expect(deed("webhook", "3: blog default, on", "")).toBe("set the webhook of blog default");
    expect(deed("webhook", "3: blog default, off", "")).toBe("removed the webhook of blog default");
  });

  it("says what a webhook still needs, takes the token of GitLab, and removes it", async () => {
    withWebhook("off", {
      addresses: [],
      missing: ["a public gateway: `orcargo gateway install --public`"],
    });
    server["POST stacks/3/webhook"] = { secret: null };
    await signedIn("owner", "#/stacks/3");
    expect((await screen.findByText("orcargo gateway install --public")).tagName).toBe("CODE");
    expect(screen.getByText(/Its messages start nothing/)).toBeTruthy();
    click("Enter a GitLab token…");
    type("Signing token", " whsec_invented ", dialog());
    submit("Save the token");
    await waitFor(() =>
      expect(sent("POST stacks/3/webhook")[0]?.body).toEqual({ on: true, token: "whsec_invented" }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    click("Remove the webhook…");
    submit("Remove");
    await waitFor(() => expect(sent("POST stacks/3/webhook")[1]?.body).toEqual({ on: false }));
  });

  it("is made with what makes its new versions safe", async () => {
    server["POST apps/git"] = { number: 3, key: null };
    server["POST stacks/3/build"] = { id: 1 };
    await signedIn("owner");
    await fromGit("https://git.example.com/team/blog.git");
    type("Data folder (optional)", " /data ", dialog());
    type("Command before a start (optional)", "./migrate", dialog());
    type("Health page (optional)", "3000/health", dialog());
    submit("Build and start");
    await waitFor(() =>
      expect(sent("POST apps/git")[0]?.body).toMatchObject({
        entries: { data: "/data", before: "./migrate", health: "3000/health" },
      }),
    );
  });

  it("shows the code's answers and edits the owner's answers", async () => {
    const owner = { data: "/data", before: "./prepare", health: "8000/ready" };
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = { git: null };
    server["GET stacks/3/entries"] = {
      ...owner,
      moving: null,
      code: { start: "./serve", before: "./migrate", health: "8000/ready" },
    };
    server["POST stacks/3/entries"] = { id: 5 };
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("Start command");
    expect(screen.getByText("./serve").parentElement?.textContent).toContain("From the code");
    expect(screen.getByText("./migrate").parentElement?.textContent).toContain("From the code");
    expect(screen.getByText("8000/ready").parentElement?.textContent).toBe(
      "8000/readyFrom the code",
    );
    expect(screen.getByText("./prepare").parentElement?.textContent).toBe(
      "Yours, not used now: ./prepare",
    );
    expect(screen.getByText("/data").parentElement?.textContent).toBe("/data");

    click("Change these…");
    await waitFor(() =>
      expect(dialog().getByLabelText<HTMLInputElement>(/^Command before a start/).value).toBe(
        owner.before,
      ),
    );
    expect(dialog().getAllByText(/The code of this version gives its own and wins/)).toHaveLength(
      2,
    );
    type("Health page (optional)", "8000/live", dialog());
    expect(dialog().queryByText(/Orcargo asks for the health page from now on/)).toBeNull();
    expect(
      dialog().getByText(/The next version uses these where its code gives none/),
    ).toBeTruthy();
    submit("Save");
    await waitFor(() =>
      expect(sent("POST stacks/3/entries")[0]?.body).toEqual({
        entries: { ...owner, health: "8000/live" },
        was: owner,
      }),
    );
  });

  it("shows the owner's answers when the code could not be read", async () => {
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = { git: null };
    server["GET stacks/3/entries"] = {
      data: "/data",
      before: "./prepare",
      health: "8000/ready",
      moving: null,
      code: null,
    };
    await signedIn("owner", "#/stacks/3");
    await screen.findByText(/What the code says is not known/);
    expect(screen.getByText("./prepare")).toBeTruthy();
    expect(screen.getByText("8000/ready")).toBeTruthy();
    expect(screen.queryByText("From the code")).toBeNull();
    expect(screen.queryByText("Start command")).toBeNull();
  });

  it("is told later where its data is, in a change that is shown", async () => {
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = { git: null };
    server["GET stacks/3/entries"] = {
      data: null,
      before: null,
      health: null,
      moving: null,
      code: { start: null, before: null, health: null },
    };
    server["POST stacks/3/entries"] = refused(400, "give the data folder as a full path");
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("Not set: no backup is made");
    expect(screen.queryByText(/What the code of this version says/)).toBeNull();
    expect(screen.queryByText("Start command")).toBeNull();
    click("New version from a zip file…");
    expect(dialog().getByText(/without a backup/)).toBeTruthy();
    fireEvent.click(dialog().getByRole("button", { name: "Close" }));
    click("Make new versions safe…");
    await screen.findByText(/Nothing that runs stops now/);
    type("Data folder (optional)", "data", dialog());
    expect(dialog().getByText(/The app stops while its data moves/)).toBeTruthy();
    submit("Save");
    await screen.findByText(/give the data folder as a full path/i);
    server["POST stacks/3/entries"] = { id: 5 };
    type("Data folder (optional)", "/data", dialog());
    submit("Save");
    await waitFor(() => expect(location.hash).toBe("#/stacks/3/change/5"));
    const none = { data: null, before: null, health: null };
    expect(sent("POST stacks/3/entries")[1]?.body).toEqual({
      entries: { ...none, data: "/data" },
      was: none,
    });
  });

  it("shows what was saved also when the change ended before anybody looked", async () => {
    const now = { data: "/data", before: null, health: null, moving: null, code: null };
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = { git: null };
    server["GET stacks/3/entries"] = now;
    server["POST stacks/3/entries"] = () => {
      server["GET stacks/3/entries"] = { ...now, before: "./migrate" };
      server["GET stacks/3/job"] = {
        id: 5,
        title: "Set data folder, command and health page",
        started: 1,
        finished: 2,
        running: false,
        question: null,
        lines: [],
        next: 0,
        problem: null,
      };
      return { id: 5 };
    };
    await signedIn("owner", "#/stacks/3");
    fireEvent.click(await screen.findByRole("button", { name: "Change these…" }));
    await screen.findByText(/Nothing that runs stops now/);
    type("Command before a start (optional)", "./migrate", dialog());
    submit("Save");
    await waitFor(() => expect(location.hash).toBe("#/stacks/3/change/5"));
    await screen.findByText("./migrate");
  });

  it("finishes a move of its data that was cut off", async () => {
    const none = { data: null, before: null, health: null };
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = { git: null };
    server["GET stacks/3/entries"] = { ...none, moving: { ...none, data: "/data" }, code: null };
    server["POST stacks/3/entries"] = { id: 6 };
    await signedIn("owner", "#/stacks/3");
    fireEvent.click(await screen.findByRole("button", { name: "Finish the move…" }));
    expect(screen.queryByRole("button", { name: "Make new versions safe…" })).toBeNull();
    submit("Finish the move");
    await waitFor(() => expect(location.hash).toBe("#/stacks/3/change/6"));
    expect(sent("POST stacks/3/entries")[0]?.body).toEqual({
      entries: { ...none, data: "/data" },
      was: none,
    });
  });

  it("cannot give its data folder up, and says so when its files were changed by hand", async () => {
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = { git: null };
    server["GET stacks/3/entries"] = {
      data: "/data",
      before: null,
      health: null,
      moving: null,
      code: null,
    };
    await signedIn("owner", "#/stacks/3");
    fireEvent.click(await screen.findByRole("button", { name: "Change these…" }));
    await waitFor(() =>
      expect(dialog().getByLabelText<HTMLInputElement>(/^Data folder/).required).toBe(true),
    );
    cleanup();
    server["GET stacks/3/entries"] = refused(409, "the Compose file was changed by hand");
    await signedIn("owner", "#/stacks/3");
    await screen.findByText(/was changed by hand/);
    expect(screen.queryByRole("button", { name: /Make new versions safe/ })).toBeNull();
  });

  it("keeps its token when only the branch is another one", async () => {
    const address = "https://git.example.com/team/blog.git";
    server["GET stacks"] = [{ ...STACK, managed: true, from_code: true }];
    server["GET stacks/3/variables"] = [];
    server["GET stacks/3/git"] = { git: { address, branch: null, key: null, token: true } };
    server["POST stacks/3/git"] = { key: null };
    await signedIn("owner", "#/stacks/3");
    fireEvent.click(await screen.findByRole("button", { name: "Change the Git server…" }));
    expect(dialog().getByText("Leave it empty to keep the one that the app has.")).toBeTruthy();
    type("Branch (optional)", "next", dialog());
    submit("Save");
    await waitFor(() =>
      expect(sent("POST stacks/3/git")[0]?.body).toEqual({
        address,
        branch: "next",
        token: null,
        fingerprint: null,
      }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});

describe("removing an app made in the panel", () => {
  const app = (more: object) => {
    server["GET stacks"] = [{ ...STACK, name: "site", managed: true, can_update: false, ...more }];
    server["GET stacks/3/variables"] = [];
  };
  const begin = async () => {
    fireEvent.click(await screen.findByRole("button", { name: "Remove app…" }));
  };

  it("without a backup needs the word of the owner besides the name", async () => {
    app({ can_backup: false });
    server["POST stacks/3/remove"] = { id: 8 };
    await signedIn("owner", "#/stacks/3");
    expect(await screen.findByText("Orcargo has no backup of this app")).toBeTruthy();
    expect(screen.getByText(/what is stored only inside them is lost/)).toBeTruthy();
    await begin();
    expect(dialog().getByText("Remove site without a backup?")).toBeTruthy();
    expect(dialog().getByText(/everything stored only\s+inside them/)).toBeTruthy();
    expect(
      dialog().getByText(/the files of the app on this machine, and its volumes/),
    ).toBeTruthy();
    // No button promises a backup that is not made.
    expect(dialog().queryByRole("button", { name: /Back up/ })).toBeNull();
    const word = dialog().getByRole("checkbox", {
      name: "I know that there is no backup of site.",
    }) as HTMLInputElement;
    expect(word.checked).toBe(false);
    expect(word.required).toBe(true);
    expect(document.activeElement).toBe(word);
    const form = word.closest("form") as HTMLFormElement;
    type("Type site to confirm", "site", dialog());
    // The name alone does not send it.
    expect(form.checkValidity()).toBe(false);
    fireEvent.click(word);
    expect(form.checkValidity()).toBe(true);
    click("Remove without a backup");
    await waitFor(() =>
      expect(sent("POST stacks/3/remove")[0]?.body).toEqual({ name: "site", without_backup: true }),
    );
    await waitFor(() => expect(location.hash).toBe("#/stacks/3/change/8"));
  });

  it("with a backup command says that the backup comes first, and sends no such word", async () => {
    app({ can_backup: true });
    server["POST stacks/3/remove"] = { id: 8 };
    await signedIn("owner", "#/stacks/3");
    expect(await screen.findByText(/must finish a final backup/)).toBeTruthy();
    expect(screen.queryByText("Orcargo has no backup of this app")).toBeNull();
    await begin();
    expect(dialog().getByText(/If that backup fails, nothing is removed/)).toBeTruthy();
    expect(dialog().queryByRole("checkbox")).toBeNull();
    type("Type site to confirm", "site", dialog());
    click("Back up and remove");
    await waitFor(() => expect(sent("POST stacks/3/remove")[0]?.body).toEqual({ name: "site" }));
  });

  it("shows what the server says when it sees the backup differently", async () => {
    app({ can_backup: true });
    server["POST stacks/3/remove"] = () =>
      new Response(
        JSON.stringify({ error: "Orcargo has no backup of this app, as it has no backup command" }),
        { status: 409 },
      );
    await signedIn("owner", "#/stacks/3");
    await begin();
    type("Type site to confirm", "site", dialog());
    click("Back up and remove");
    expect(await dialog().findByText(/Orcargo has no backup of this app, as it has/)).toBeTruthy();
    // Nothing was removed, and the window stays for another try.
    expect(location.hash).toBe("#/stacks/3");
  });
});

it("reads where it is from the address", () => {
  expect(routeOf("")).toEqual({ screen: "stacks" });
  expect(routeOf("#/stacks/3/change/7")).toEqual({ screen: "stack", number: 3, change: 7 });
  expect(routeOf("#/stacks/x")).toEqual({ screen: "stacks" });
  expect(routeOf("#/account")).toEqual({ screen: "account" });
});

describe("what uses the disk", () => {
  const GB = 1_000_000_000;
  const MB = 1_000_000;
  const kind = (count: number, active: number, size: number, reclaimable: number) => ({
    count,
    active,
    size,
    reclaimable,
  });
  const ANSWER = {
    format: 1,
    looked: Math.floor(Date.now() / 1000) - 600,
    took: 17,
    disk: { folder: "/var/lib/docker", total: 250 * GB, free: 35 * GB, used_percent: 86 },
    disk_problem: null,
    docker: {
      images: kind(55, 40, 16_790 * MB, 2_194 * MB),
      containers: kind(105, 23, 1_759 * MB, 659 * MB),
      volumes: kind(177, 62, 90_320 * MB, 15_980 * MB),
      build_cache: kind(363, 0, 0, 0),
    },
    docker_problem: null,
    unused_images: [
      {
        id: "sha256:aa",
        names: ["shop:1.3.0"],
        size: 726 * MB,
        unique: 12_290_000,
        stacks: [{ number: 3, name: "shop", environment: "dev", need: "previous" }],
      },
      { id: "sha256:bb", names: [], size: 505 * MB, unique: null, stacks: [] },
      {
        id: "sha256:cc",
        names: ["shop:1.4.0"],
        size: 400 * MB,
        unique: 0,
        stacks: [{ number: 3, name: "shop", environment: "dev", need: "current" }],
      },
      {
        id: "sha256:dd",
        names: ["shop:1.0.0"],
        size: 300 * MB,
        unique: 5 * MB,
        stacks: [{ number: 3, name: "shop", environment: "dev", need: null }],
      },
    ],
    images_problem: null,
    stacks_not_read: [],
  };
  const looked = (more: object = {}, answer: object | null = ANSWER) => ({
    looking: null,
    rest: 0,
    age: answer ? 600 : null,
    answer,
    ...more,
  });
  const rowOf = (name: string) => within(screen.getByText(name).closest("li") as HTMLElement);

  it("has its own address, in the menu of every role", async () => {
    expect(routeOf("#/disk")).toEqual({ screen: "disk" });
    server["GET disk"] = looked();
    await signedIn("viewer");
    fireEvent.click(screen.getByRole("link", { name: "Disk" }));
    expect(await screen.findByRole("heading", { name: "Disk" })).toBeTruthy();
    expect(sent("POST disk/look")).toEqual([]);
  });

  it("only reads when it opens, and says that nobody has looked yet", async () => {
    server["GET disk"] = looked({}, null);
    await signedIn("operator", "#/disk");
    expect(await screen.findByText("Nobody has looked yet")).toBeTruthy();
    expect(sent("POST disk/look")).toEqual([]);
    expect(button("Look now")).toBeTruthy();
  });

  it("gives a viewer the last look without a button, and no name of an image", async () => {
    const hidden = "The details are for operators.";
    server["GET disk"] = looked(
      {},
      {
        ...ANSWER,
        disk: null,
        disk_problem: hidden,
        unused_images: ANSWER.unused_images.map((one) => ({
          ...one,
          id: hidden,
          names: one.names.map(() => hidden),
        })),
      },
    );
    await signedIn("viewer", "#/disk");
    expect(await screen.findAllByText("An image whose name an operator can read")).toHaveLength(3);
    expect(screen.getByText("An image without a name")).toBeTruthy();
    expect(screen.getByText("The details are for operators.")).toBeTruthy();
    expect(screen.getByText(/An operator can take a new look/)).toBeTruthy();
    none(/Look/);
    expect(sent("POST disk/look")).toEqual([]);
  });

  it("shows sizes as the command does, what is not known as not known, and no sum", async () => {
    server["GET disk"] = looked(
      {},
      {
        ...ANSWER,
        docker: {
          ...ANSWER.docker,
          build_cache: { count: null, active: null, size: null, reclaimable: null },
        },
      },
    );
    await signedIn("operator", "#/disk");
    expect(await screen.findByText("86% used")).toBeTruthy();
    expect(screen.getByText("35.0 GB free of 250.0 GB")).toBeTruthy();
    const images = rowOf("Images");
    expect(images.getByText("16.7 GB")).toBeTruthy();
    expect(images.getByText("40 of 55")).toBeTruthy();
    expect(images.getByText("Docker calls reclaimable")).toBeTruthy();
    expect(images.getByText("2.1 GB")).toBeTruthy();
    const cache = rowOf("Build cache");
    expect(cache.getAllByText("not known")).toHaveLength(3);
    expect(cache.queryByText("0 B")).toBeNull();
    // Cut, not rounded, as `orcargo disk` prints it.
    expect(rowOf("shop:1.3.0").getByText("12 MB")).toBeTruthy();
    expect(rowOf("An image without a name").getByText("not known")).toBeTruthy();
    expect(rowOf("shop:1.4.0").getByText("0 B")).toBeTruthy();
    expect(screen.getByText(/Do not add the sizes up/)).toBeTruthy();
    expect(screen.queryByText(/1\.9 GB|total of the images/i)).toBeNull();
  });

  it("says which image a stack needs, which is not of the list, and never that one may go", async () => {
    server["GET disk"] = looked(
      {},
      { ...ANSWER, stacks_not_read: [{ number: 9, name: "blog", environment: "staging" }] },
    );
    await signedIn("operator", "#/disk");
    const previous = rowOf(await screen.findByText("shop:1.3.0").then(() => "shop:1.3.0"));
    expect(previous.getByText("Keep")).toBeTruthy();
    expect(previous.getByText(/going back would start it/)).toBeTruthy();
    expect(previous.getByRole("link", { name: "shop dev" }).getAttribute("href")).toBe(
      "#/stacks/3",
    );
    expect(rowOf("shop:1.4.0").getByText(/its next start uses it/)).toBeTruthy();
    const other = rowOf("shop:1.0.0");
    expect(other.getByText("Another version")).toBeTruthy();
    expect(other.getByText(/does not know whether something else needs it/)).toBeTruthy();
    const nobody = rowOf("An image without a name");
    expect(nobody.getByText("Not of this list")).toBeTruthy();
    expect(
      nobody.getByText(
        /It may belong to something else on this machine, or to a stack that could not/,
      ),
    ).toBeTruthy();
    expect(screen.getByText("One stack of the list could not be read")).toBeTruthy();
    expect(screen.getByText(/blog staging/)).toBeTruthy();
    expect(screen.getByText(/Orcargo removes nothing here/)).toBeTruthy();
    expect(document.body.textContent).not.toMatch(/safe|can be removed|may be removed/i);
    none(/remove|delete|prune|clean/i);
  });

  it("says what Docker did not answer, and does not call an unknown list empty", async () => {
    server["GET disk"] = looked(
      {},
      {
        ...ANSWER,
        disk: null,
        disk_problem: "Docker does not answer",
        docker: null,
        docker_problem: "cannot read the totals",
        unused_images: null,
        images_problem: "listing took too long",
      },
    );
    await signedIn("operator", "#/disk");
    expect(await screen.findByText("Docker does not answer")).toBeTruthy();
    expect(screen.getByText("cannot read the totals")).toBeTruthy();
    expect(screen.getByText("listing took too long")).toBeTruthy();
    expect(screen.getAllByText("Not known")).toHaveLength(3);
    expect(screen.queryByText(/Docker listed none/)).toBeNull();
    expect(screen.queryByText(/% used/)).toBeNull();
  });

  it("says when no image is unused", async () => {
    server["GET disk"] = looked({}, { ...ANSWER, unused_images: [] });
    await signedIn("operator", "#/disk");
    expect(await screen.findByText(/Docker listed none/)).toBeTruthy();
  });

  it("shows the first of very many images, and the rest when asked", async () => {
    const lots = Array.from({ length: 40 }, (_, at) => ({
      id: `sha256:${at}`,
      names: [`tool:${at}`],
      size: (100 - at) * MB,
      unique: MB,
      stacks: [],
    }));
    server["GET disk"] = looked({}, { ...ANSWER, unused_images: lots });
    await signedIn("operator", "#/disk");
    expect(await screen.findByText("tool:0")).toBeTruthy();
    expect(screen.getByText("Images that no container uses (40)")).toBeTruthy();
    expect(screen.queryByText("tool:39")).toBeNull();
    click("Show all 40 images");
    expect(screen.getByText("tool:39")).toBeTruthy();
    none(/Show all/);
  });

  it("looks when an operator asks, shows that it runs, and then what was found", async () => {
    server["GET disk"] = looked({}, null);
    let answer: (value: unknown) => void = () => {};
    server["POST disk/look"] = () =>
      new Promise((resolve) => {
        answer = resolve;
      });
    await signedIn("operator", "#/disk");
    fireEvent.click(await screen.findByRole("button", { name: "Look now" }));
    expect(
      await screen.findByText("Docker is measuring every image and every volume."),
    ).toBeTruthy();
    expect(screen.getByText(/up to two minutes/)).toBeTruthy();
    none("Look now");
    expect(sent("POST disk/look")[0]?.body).toBeUndefined();
    server["GET disk"] = looked({ rest: 60, age: 0 });
    await act(async () => answer(looked({ rest: 60, age: 0 })));
    expect(await screen.findByText("86% used")).toBeTruthy();
    expect(screen.getByText(/A new look can start in \d+ s/)).toBeTruthy();
    // Docker is not asked again within the minute, and the button keeps the focus that it has.
    expect(button("Look now").disabled).toBe(false);
    expect(button("Look now").getAttribute("aria-disabled")).toBe("true");
    click("Look now");
    expect(sent("POST disk/look")).toHaveLength(1);
  });

  it("reads again until the look is over when the request was cut off", async () => {
    server["GET disk"] = looked({}, null);
    server["POST disk/look"] = () => {
      server["GET disk"] = looked({ looking: 500 }, null);
      throw new TypeError("the connection closed");
    };
    await signedIn("operator", "#/disk");
    fireEvent.click(await screen.findByRole("button", { name: "Look now" }));
    expect(
      await screen.findByText("Docker is measuring every image and every volume."),
    ).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    const before = sent("GET disk").length;
    server["GET disk"] = looked({ rest: 30 });
    expect(await screen.findByText("86% used", undefined, { timeout: 15_000 })).toBeTruthy();
    expect(sent("GET disk").length).toBeGreaterThan(before);
    expect(sent("POST disk/look")).toHaveLength(1);
    await waitFor(() => expect(screen.queryByText(/Docker is measuring/)).toBeNull());
  }, 20_000);

  it("follows a look that somebody else started, with the last answer below", async () => {
    server["GET disk"] = looked({ looking: 500 });
    await signedIn("viewer", "#/disk");
    expect(
      await screen.findByText("Docker is measuring every image and every volume."),
    ).toBeTruthy();
    expect(screen.getByText(/Below is the look before this one/)).toBeTruthy();
    expect(screen.getByText("86% used")).toBeTruthy();
  });

  it("says when the look is refused, and when nothing can be read", async () => {
    server["GET disk"] = looked();
    server["POST disk/look"] = refused(503, "no stack of the list can be used now");
    await signedIn("operator", "#/disk");
    fireEvent.click(await screen.findByRole("button", { name: "Look now" }));
    expect(await screen.findByText("The look did not start")).toBeTruthy();
    expect(screen.getByText(/no stack of the list can be used now/)).toBeTruthy();
    cleanup();
    server["GET disk"] = refused(503, "no stack of the list can be used now");
    await signedIn("operator", "#/disk");
    expect(await screen.findByText("This cannot be read now")).toBeTruthy();
    expect(screen.getByText(/Docker cannot be asked from the panel/)).toBeTruthy();
    expect(screen.queryByText(/no stack of the list can be used now/)).toBeNull();
  });

  it("is where a disk finding of a stack and a disk problem lead", async () => {
    server["GET stacks/3/status"] = {
      ...REPORT,
      outcome: "warn",
      findings: [
        { label: "disk", outcome: "warn", detail: "86% used, 35.0 GB free" },
        { label: "memory", outcome: "ok", detail: "enough" },
      ],
    };
    server["GET problems"] = [
      {
        number: 3,
        name: "shop",
        environment: "dev",
        watch: "on",
        looked: 100,
        waiting: 0,
        problems: [
          { label: "disk", since: 90, detail: "86% used, 35.0 GB free" },
          { label: "application", since: 90, detail: "no answer" },
        ],
      },
    ];
    await signedIn("viewer", "#/stacks/3");
    const link = await screen.findByRole("link", { name: "What uses the disk" });
    expect(link.getAttribute("href")).toBe("#/disk");
    cleanup();
    await signedIn("viewer", "#/problems");
    expect(await screen.findAllByRole("link", { name: "What uses the disk" })).toHaveLength(1);
  });
});

describe("an app that was removed", () => {
  it("says that its own unused networks went too, and what stayed", async () => {
    server["GET stacks"] = [{ ...STACK, managed: true, removed: true }];
    await signedIn("owner", "#/stacks/3");
    expect(await screen.findByText("App removed")).toBeTruthy();
    expect(
      screen.getByText(/so are the networks that Docker Compose made for it alone/),
    ).toBeTruthy();
    expect(screen.getByText(/files, backups and volumes are still on the\s+host/)).toBeTruthy();
    expect(screen.getByText(/lists every network that stayed/)).toBeTruthy();
    expect(screen.getByText(/addresses that were added to it are free/)).toBeTruthy();
  });
});

describe("putting data back", () => {
  const POINTS = {
    format: 1,
    version: "1.1",
    blocked: null,
    left_out: 0,
    can_backup: true,
    backups: [
      { name: "new.sql", time: 1_800_000_000, bytes: 2_000_000, version: "1.1", refused: null },
      {
        name: "old.sql",
        time: 1_790_000_000,
        bytes: null,
        version: "1.0",
        refused: "it was made with 1.0, and 1.1 is in use",
      },
    ],
  };
  const card = async () =>
    within((await screen.findByText("Put data back")).closest("section") as HTMLElement);

  beforeEach(() => {
    server["GET stacks"] = [{ ...STACK, can_backup: true }];
    server["GET stacks/3/restore-points"] = POINTS;
    server["POST stacks/3/act"] = { id: 9 };
  });

  it("sends an owner's choice with the name that was typed, and offers no backup of another version", async () => {
    await signedIn("owner", "#/stacks/3");
    const seen = await card();
    expect(seen.getByText(/it was made with 1.0, and 1.1 is in use/)).toBeTruthy();
    const buttons = seen.getAllByRole("button", { name: /Put back the backup of/ });
    expect(buttons).toHaveLength(1);
    await waitFor(() => expect((buttons[0] as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(buttons[0] as HTMLElement);
    expect(dialog().getByText(/Everything written since .* is lost/)).toBeTruthy();
    expect(dialog().getByText(/first backs up the data as it is now/)).toBeTruthy();
    type("Type shop to confirm", "shop");
    click("Back up, then put back");
    await waitFor(() => expect(sent("POST stacks/3/act")).toHaveLength(1));
    expect(sent("POST stacks/3/act")[0]?.body).toEqual({
      do: "restore",
      backup: "new.sql",
      made: 1_800_000_000,
      name: "shop",
    });
  });

  it("asks who has no backup command to say that nothing is kept", async () => {
    server["GET stacks/3/restore-points"] = { ...POINTS, can_backup: false };
    await signedIn("owner", "#/stacks/3");
    const put = (await card()).getByRole("button", { name: /Put back the backup of/ });
    await waitFor(() => expect((put as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(put);
    const pledge = dialog().getByRole("checkbox") as HTMLInputElement;
    expect(pledge.required).toBe(true);
    fireEvent.click(pledge);
    expect(button("Put back, lose what is newer")).toBeTruthy();
  });

  it("shows an operator the list without a button, and a viewer nothing", async () => {
    await signedIn("operator", "#/stacks/3");
    const seen = await card();
    expect(seen.getByText(/Only an owner can put one back/)).toBeTruthy();
    expect(seen.queryByRole("button")).toBeNull();
    cleanup();
    await signedIn("viewer", "#/stacks/3");
    await screen.findByText("shop-app-1");
    expect(screen.queryByText("Put data back")).toBeNull();
  });

  it("says why nothing can be put back, and nothing at all where the backups are not known", async () => {
    server["GET stacks/3/restore-points"] = {
      ...POINTS,
      blocked: "Orcargo has no steps that put a backup back",
    };
    await signedIn("owner", "#/stacks/3");
    const seen = await card();
    expect(seen.getByText("Nothing can be put back now")).toBeTruthy();
    expect(seen.queryByRole("button")).toBeNull();
    cleanup();
    server["GET stacks/3/restore-points"] = refused(409, "not known");
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("shop-app-1");
    expect(screen.queryByText("Put data back")).toBeNull();
  });
});

describe("going back to an earlier version", () => {
  const VERSIONS = {
    format: 1,
    version: "20261230-100000",
    source: { file: "menu.zip" },
    data: true,
    blocked: null,
    earlier: [
      {
        version: "20261229-100000",
        source: {
          commit: "a1b2c3d000000000000000000000000000000000",
          title: "Fix the sign-in page",
        },
        started: 1_798_000_000,
        backup: 1_798_100_000,
        refused: null,
      },
      {
        version: "20261228-100000",
        source: { file: "first-menu.zip" },
        started: null,
        backup: null,
        refused: null,
      },
      {
        version: "20261227-100000",
        source: null,
        started: 1_797_000_000,
        backup: null,
        refused: "its image is not on this machine any more",
      },
    ],
  };
  const APP = { ...STACK, managed: true, can_backup: true, from_code: true, versions: true };
  const open = async (version: string) => {
    const found = await screen.findByRole("button", { name: `Go back to version ${version}` });
    await waitFor(() => expect((found as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(found);
  };
  const radio = (name: RegExp) => dialog().getByRole("radio", { name }) as HTMLInputElement;

  beforeEach(() => {
    server["GET stacks"] = [APP];
    server["GET stacks/3/versions"] = VERSIONS;
    server["POST stacks/3/act"] = { id: 9 };
  });

  it("shows the source of current and earlier versions and of the chosen version", async () => {
    await signedIn("operator", "#/stacks/3");
    expect(await screen.findByText(/Version 20261230-100000 is in use/)).toBeTruthy();
    expect(screen.getByText("Made from menu.zip")).toBeTruthy();
    expect(screen.getByText("Made from first-menu.zip")).toBeTruthy();
    const commit = screen.getByText("a1b2c3d", { selector: "code" });
    expect(commit.parentElement?.textContent).toBe("Made from a1b2c3d Fix the sign-in page");
    await open("20261229-100000");
    expect(dialog().getByText("a1b2c3d", { selector: "code" }).parentElement?.textContent).toBe(
      "Made from a1b2c3d Fix the sign-in page",
    );
  });

  it("chooses nothing about the data by itself, and keeps it when the person says so", async () => {
    await signedIn("operator", "#/stacks/3");
    await open("20261229-100000");
    expect(radio(/Keep the data/).checked || radio(/Put the data of/).checked).toBe(false);
    expect(radio(/Keep the data/).required).toBe(true);
    // An operator may go back, and may not throw data away.
    expect(radio(/Put the data of/).disabled).toBe(true);
    expect(dialog().getByText(/Only an owner can do this/)).toBeTruthy();
    fireEvent.click(radio(/Keep the data/));
    click("Go back");
    await waitFor(() => expect(sent("POST stacks/3/act")).toHaveLength(1));
    expect(sent("POST stacks/3/act")[0]?.body).toEqual({
      do: "back_to",
      version: "20261229-100000",
      data: "keep",
    });
  });

  it("puts the data of the version back for an owner who types the name", async () => {
    await signedIn("owner", "#/stacks/3");
    await open("20261229-100000");
    fireEvent.click(radio(/Put the data of/));
    expect(dialog().getByText(/Everything written since .* is lost/)).toBeTruthy();
    type("Type shop to confirm", "shop");
    click("Back up, then go back");
    await waitFor(() => expect(sent("POST stacks/3/act")).toHaveLength(1));
    expect(sent("POST stacks/3/act")[0]?.body).toEqual({
      do: "back_to",
      version: "20261229-100000",
      data: { restore: { made: 1_798_100_000, name: "shop" } },
    });
  });

  it("offers no data where there is no backup, and no button where the image is gone", async () => {
    await signedIn("owner", "#/stacks/3");
    await open("20261228-100000");
    expect(radio(/Put older data back/).disabled).toBe(true);
    expect(dialog().getByText(/there is no backup from this version/)).toBeTruthy();
    expect(screen.getByText(/its image is not on this machine any more/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Go back to version 20261227-100000" })).toBeNull();
  });

  it("asks nothing about data that Orcargo does not know", async () => {
    server["GET stacks/3/versions"] = { ...VERSIONS, data: false };
    await signedIn("operator", "#/stacks/3");
    await open("20261229-100000");
    expect(dialog().queryByRole("radio")).toBeNull();
    expect(dialog().getByText(/so its data stays as it is now/)).toBeTruthy();
    click("Go back");
    await waitFor(() => expect(sent("POST stacks/3/act")).toHaveLength(1));
    expect(sent("POST stacks/3/act")[0]?.body).toEqual({
      do: "back_to",
      version: "20261229-100000",
    });
  });

  it("says why nobody can go back, and is not there for another stack or a viewer", async () => {
    server["GET stacks/3/versions"] = { ...VERSIONS, blocked: "the last update did not finish" };
    await signedIn("owner", "#/stacks/3");
    expect(await screen.findByText("Nobody can go back now")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Go back to version/ })).toBeNull();
    cleanup();
    // A change that still runs is not settled either, and nothing is wrong with that.
    server["GET stacks/3/jobs"] = [
      { id: 9, title: "Go back", started: 1, finished: null, running: true, problem: null },
    ];
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("Earlier versions");
    await screen.findByText(/A change is running/);
    expect(screen.queryByText("Nobody can go back now")).toBeNull();
    server["GET stacks/3/jobs"] = [];
    cleanup();
    await signedIn("viewer", "#/stacks/3");
    await screen.findByText("shop-app-1");
    expect(screen.queryByText("Earlier versions")).toBeNull();
    cleanup();
    server["GET stacks"] = [STACK];
    const before = sent("GET stacks/3/versions").length;
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("shop-app-1");
    expect(sent("GET stacks/3/versions")).toHaveLength(before);
  });
});

describe("the backups that are kept", () => {
  const APP = { ...STACK, managed: true, can_backup: true, backup_stops_app: true };
  const KEPT = {
    archives: 6,
    bytes: 4_100_000_000,
    unfinished: 0,
    unfinished_bytes: 0,
    keep: null,
    least: 2,
    most: 1000,
    times: [],
    next: null,
  };
  const card = async () =>
    within((await screen.findByText("Backups kept")).closest("section") as HTMLElement);

  beforeEach(() => {
    server["GET stacks"] = [APP];
    server["GET stacks/3/backups"] = KEPT;
  });

  const times = async () =>
    within((await screen.findByText("Scheduled backups")).closest("section") as HTMLElement);

  it("says when backups are made by themselves, and that somebody else may not change it", async () => {
    server["GET stacks/3/backups"] = { ...KEPT, times: ["02:30", "14:00"], next: 1_800_000_000 };
    await signedIn("operator", "#/stacks/3");
    const seen = await times();
    expect(seen.getByText("Every day at 02:30, 14:00 UTC.")).toBeTruthy();
    expect(seen.queryByRole("button")).toBeNull();
    cleanup();
    server["GET stacks/3/backups"] = { ...KEPT, times: null };
    await signedIn("operator", "#/stacks/3");
    expect((await times()).getByText("The times cannot be read")).toBeTruthy();
  });

  it("lets an owner set, add and take away times, and make none", async () => {
    server["POST stacks/3/backup-times"] = {};
    await signedIn("owner", "#/stacks/3");
    const seen = await times();
    expect(seen.getByText("No backup is made by itself.")).toBeTruthy();
    fireEvent.click(seen.getByRole("button", { name: "Set times…" }));
    const shown = within(screen.getByRole("dialog"));
    expect(shown.getByText(/The app is stopped while its backup is made/)).toBeTruthy();
    fireEvent.change(shown.getByLabelText("Time (UTC)"), { target: { value: "14:00" } });
    fireEvent.click(shown.getByRole("button", { name: "Add a time" }));
    fireEvent.change(shown.getByLabelText("Time 2 (UTC)"), { target: { value: "03:15" } });
    fireEvent.click(shown.getByRole("button", { name: "Add a time" }));
    fireEvent.click(shown.getByRole("button", { name: "Take away time 3" }));
    fireEvent.click(shown.getByRole("button", { name: "Back up at 03:15, 14:00 UTC" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    fireEvent.click(seen.getByRole("button", { name: "Set times…" }));
    fireEvent.click(within(screen.getByRole("dialog")).getByLabelText(/^Never/));
    fireEvent.click(screen.getByRole("button", { name: "Make none by itself" }));
    await waitFor(() => expect(sent("POST stacks/3/backup-times")).toHaveLength(2));
    expect(sent("POST stacks/3/backup-times").map((one) => one.body)).toEqual([
      { times: ["03:15", "14:00"] },
      { times: [] },
    ]);
  });

  it("says how many there are, how large, and that all are kept by default", async () => {
    await signedIn("operator", "#/stacks/3");
    const kept = await card();
    expect(kept.getByText("6 backups, 4.1 GB together.")).toBeTruthy();
    expect(kept.getByText("All are kept.")).toBeTruthy();
    expect(kept.getByText(/nothing removes a backup and the folder grows/)).toBeTruthy();
    expect(kept.getByText("Only an owner can change what is kept.")).toBeTruthy();
    expect(kept.queryByRole("button")).toBeNull();
    expect(kept.queryByText(/did not finish/)).toBeNull();
  });

  it("says what a chosen number means, and names unfinished files", async () => {
    server["GET stacks/3/backups"] = { ...KEPT, keep: 3, unfinished: 2, unfinished_bytes: 310e6 };
    await signedIn("viewer", "#/stacks/3");
    const kept = await card();
    expect(kept.getByText("The newest 3 stay.")).toBeTruthy();
    expect(kept.getByText(/removed for good.*always stays, so there can be 4/)).toBeTruthy();
    expect(kept.getByText(/2 files of 310 MB from a backup that did not finish/)).toBeTruthy();
    expect(kept.getByText(/Orcargo never removes those/)).toBeTruthy();
  });

  it("does not call an unknown number or size zero", async () => {
    server["GET stacks/3/backups"] = {
      ...KEPT,
      archives: null,
      bytes: null,
      unfinished: null,
      unfinished_bytes: null,
    };
    await signedIn("operator", "#/stacks/3");
    const kept = await card();
    expect(kept.getByText("How many backups there are could not be read.")).toBeTruthy();
    expect(kept.getByText(/Whether a backup left unfinished files could not be read/)).toBeTruthy();
    expect(kept.queryByText(/0 backups|0 B/)).toBeNull();
    cleanup();
    server["GET stacks/3/backups"] = { ...KEPT, archives: 2, bytes: null };
    await signedIn("operator", "#/stacks/3");
    expect((await card()).getByText("2 backups, of a size that could not be read.")).toBeTruthy();
  });

  it("says that nothing is removed while the choice cannot be read", async () => {
    server["GET stacks/3/backups"] = { ...KEPT, keep_unknown: true };
    await signedIn("owner", "#/stacks/3");
    const kept = await card();
    expect(kept.getByText("What is kept cannot be read")).toBeTruthy();
    expect(kept.getByText(/so nothing is removed/)).toBeTruthy();
    expect(kept.queryByText("All are kept.")).toBeNull();
    expect(kept.getByRole("button", { name: "Choose again…" })).toBeTruthy();
  });

  it("shows no card and no error for an app whose backups Orcargo does not know", async () => {
    for (const status of [404, 409]) {
      server["GET stacks/3/backups"] = refused(status, "not for this stack");
      await signedIn("owner", "#/stacks/3");
      await waitFor(() => expect(sent("GET stacks/3/backups").length).toBeGreaterThan(0));
      await screen.findByText("Backup");
      expect(screen.queryByText("Backups kept")).toBeNull();
      expect(screen.queryByText(/not for this stack/)).toBeNull();
      cleanup();
      asked = [];
    }
    // A stack that was not made in the panel is not even asked.
    server["GET stacks"] = [{ ...STACK, can_backup: true }];
    await signedIn("owner", "#/stacks/3");
    await screen.findByText("Backup");
    expect(sent("GET stacks/3/backups")).toEqual([]);
  });

  it("lets an owner choose a number after saying what goes, with the password again", async () => {
    let confirmed = false;
    server["POST stacks/3/backups"] = (body: unknown) => {
      if (!confirmed) return new Response('{"needs":"confirm"}', { status: 403 });
      server["GET stacks/3/backups"] = { ...KEPT, keep: (body as { keep: number }).keep };
      return {};
    };
    server["POST me/confirm"] = () => {
      confirmed = true;
      return {};
    };
    await signedIn("owner", "#/stacks/3");
    fireEvent.click((await card()).getByRole("button", { name: "Change…" }));
    expect((dialog().getByRole("radio", { name: /All backups/ }) as HTMLInputElement).checked).toBe(
      true,
    );
    expect(dialog().queryByText(/gone for good/)).toBeNull();
    fireEvent.click(dialog().getByRole("radio", { name: /Only the newest/ }));
    expect(dialog().getByText("Older backups will be gone for good")).toBeTruthy();
    expect(dialog().getByText("Nothing is removed now.")).toBeTruthy();
    expect(dialog().getByText(/after the next backup or\s+update that succeeds/)).toBeTruthy();
    expect(dialog().getByText("What goes cannot be brought back.")).toBeTruthy();
    expect(dialog().getByText(/there can be one more than the number/)).toBeTruthy();
    expect(dialog().getByText(/From 2 to 1000/)).toBeTruthy();
    type("How many of the newest stay", "4", dialog());
    expect(dialog().getByText(/the next backup that succeeds removes about 3/)).toBeTruthy();
    expect(sent("POST stacks/3/backups")).toEqual([]);
    fireEvent.click(dialog().getByRole("button", { name: "Keep the newest 4" }));
    await screen.findByRole("dialog", { name: "Give your password again" });
    type("Password", "right password", dialog());
    fireEvent.click(dialog().getByRole("button", { name: "Continue" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent("POST stacks/3/backups").map((one) => one.body)).toEqual([
      { keep: 4 },
      { keep: 4 },
    ]);
    const kept = await card();
    expect(await kept.findByText("The newest 4 stay.")).toBeTruthy();
    expect(kept.getByText(/Nothing was removed by this/)).toBeTruthy();
  });

  it("reads again when a backup has ended, as older ones may be gone", async () => {
    server["GET stacks/3/backups"] = { ...KEPT, archives: 3, keep: 2 };
    const job = {
      id: 5,
      title: "Back up",
      started: 100,
      finished: null,
      running: true,
      question: null,
      lines: ["Making a backup."],
      next: 1,
      problem: null,
    };
    server["POST stacks/3/act"] = () => {
      server["GET stacks/3/job"] = job;
      return { id: 5 };
    };
    await signedIn("owner", "#/stacks/3");
    expect((await card()).getByText(/^3 backups/)).toBeTruthy();
    await waitFor(() => expect(button("Back up now…").disabled).toBe(false));
    click("Back up now…");
    fireEvent.click(dialog().getByRole("button", { name: "Back up now" }));
    await waitFor(() => expect(sent("POST stacks/3/act")).toHaveLength(1));
    server["GET stacks/3/backups"] = { ...KEPT, archives: 2, keep: 2 };
    server["GET stacks/3/job"] = { ...job, running: false, finished: 130 };
    expect(
      await (await card()).findByText(/^2 backups/, undefined, { timeout: 8000 }),
    ).toBeTruthy();
  }, 15_000);

  it("sends that all are kept as null, and shows a refusal in the window", async () => {
    server["GET stacks/3/backups"] = { ...KEPT, keep: 3 };
    server["POST stacks/3/backups"] = refused(409, "another change holds the app");
    await signedIn("owner", "#/stacks/3");
    fireEvent.click((await card()).getByRole("button", { name: "Change…" }));
    expect((dialog().getByLabelText("How many of the newest stay") as HTMLInputElement).value).toBe(
      "3",
    );
    fireEvent.click(dialog().getByRole("radio", { name: /All backups/ }));
    fireEvent.click(dialog().getByRole("button", { name: "Keep all" }));
    expect(await dialog().findByText(/Another change holds the app/)).toBeTruthy();
    expect(sent("POST stacks/3/backups")[0]?.body).toEqual({ keep: null });
  });
});

describe("the list and the page of a stack", () => {
  const HIDDEN = "The details are for operators.";
  const service = (name: string, state: string, outcome: string) => ({
    ...REPORT.services[0],
    service: name,
    container: `shop-${name}-1`,
    state,
    outcome,
  });

  it("names what stopped, and lists what needs fixing first", async () => {
    server["GET stacks"] = [STACK, { ...STACK, number: 4, name: "zoo" }];
    server["GET stacks/4/status"] = {
      ...REPORT,
      name: "zoo",
      outcome: "fail",
      services: [
        service("app", "running", "ok"),
        service("db", "exited", "fail"),
        service("migrate", "exited", "ok"),
      ],
    };
    await signedIn("viewer");
    await screen.findByText("db has stopped");
    expect(screen.getByText("1.4.0 · 1 of 2 services are running")).toBeTruthy();
    await waitFor(() =>
      expect(screen.getAllByRole("listitem").map((one) => one.getAttribute("aria-label"))).toEqual([
        "zoo dev",
        "shop dev",
      ]),
    );
  });

  it("tells a viewer once a card why something is kept from them, and never on what is good", async () => {
    server["GET stacks/3/status"] = {
      ...REPORT,
      outcome: "fail",
      findings: [
        { label: "disk", outcome: "ok", detail: HIDDEN },
        { label: "application", outcome: "fail", detail: HIDDEN },
        { label: "certificate", outcome: "warn", detail: HIDDEN },
      ],
    };
    await signedIn("viewer", "#/stacks/3");
    await screen.findByText("disk");
    expect(screen.getAllByText(HIDDEN)).toHaveLength(1);
  });

  it("shows a viewer why services failed with one notice in place of their program text", async () => {
    const reason = "It runs, but its health check fails.";
    server["GET stacks/3/status"] = {
      ...REPORT,
      outcome: "fail",
      services: [
        {
          ...service("app", "running", "fail"),
          health: "unhealthy",
          why: { reason, check: HIDDEN, lines: HIDDEN },
        },
        {
          ...service("worker", "exited", "fail"),
          // A report may still hold text from before the role changed.
          why: { reason: "It crashed (exit code 139).", lines: "shop worker stopped" },
        },
      ],
      findings: [],
    };

    await signedIn("viewer", "#/stacks/3");
    await screen.findByText(reason);
    expect(screen.getByText("It crashed (exit code 139).")).toBeTruthy();
    expect(screen.getAllByText(HIDDEN)).toHaveLength(1);
    expect(screen.queryByText(/^The health check said:/)).toBeNull();
    expect(screen.queryByText("Last lines it wrote")).toBeNull();
    expect(screen.queryByText("shop worker stopped")).toBeNull();
  });

  it("gives a viewer the numbers of Orcargo itself", async () => {
    server["GET stacks/3/status"] = {
      ...REPORT,
      findings: [
        {
          label: "disk",
          outcome: "ok",
          detail: HIDDEN,
          disk: { used_percent: 62, free: 375_850_000_000 },
        },
        { label: "backup", outcome: "ok", detail: HIDDEN, time: 1_800_000_000 },
      ],
    };
    await signedIn("viewer", "#/stacks/3");
    await screen.findByText("62% used, 375.8 GB free");
    expect(screen.getByText(/^The last one is from/)).toBeTruthy();
    expect(screen.queryByText(HIDDEN)).toBeNull();
    expect(document.title).toBe("shop, dev · Orcargo");
  });

  it("says in one line what is wrong in a settings file, and keeps its lines for the stack", async () => {
    const problem = [
      "/srv/shop/orcargo.yaml is not valid: error: line 6 column 5: unknown field `helth`, expected one of `check`",
      " --> <input>:6:5",
      "6 |     helth: 3",
      "  |     ^ unknown field `helth`",
    ].join("\n");
    server["GET stacks"] = [{ ...STACK, problem }];
    await signedIn("operator", "#/stacks");
    await screen.findByText("orcargo.yaml, line 6: unknown field `helth`");
    expect(screen.queryByText(/<input>/)).toBeNull();
    act(() => {
      location.hash = "#/stacks/3";
    });
    await screen.findByText("Details");
    expect(screen.getByText(/<input>/).tagName).toBe("PRE");
    expect(screen.getByText("orcargo config -e dev")).toBeTruthy();
  });

  it("shows an update of the page once, with who did it, and the reason only above", async () => {
    const by = { kind: "person", id: 2, name: "olga" };
    server["GET stacks/3/history"] = {
      attempts: [
        {
          kind: "update",
          from: "1.0",
          to: "1.1",
          started: 101,
          before: null,
          finished: 110,
          ending: "failed",
          message: "1.1 did not start",
          by,
        },
      ],
    };
    server["GET stacks/3/jobs"] = [
      {
        id: 7,
        title: "Update to 1.1",
        started: 100,
        finished: 111,
        running: false,
        problem: "1.1 did not start",
        by,
      },
    ];
    await signedIn("operator", "#/stacks/3");
    await screen.findByText("Update from 1.0 to 1.1");
    expect(screen.queryByText("Update to 1.1")).toBeNull();
    expect(screen.getByText(/^olga ·/)).toBeTruthy();
    expect(screen.getAllByText(/1\.1 did not start/)).toHaveLength(1);
    expect(button("Go back to 1.0…")).toBeTruthy();
    expect(button(/^Output of Update from 1.0 to 1.1/)).toBeTruthy();
  });

  it("does not call a stack good that only runs, nor one that was not asked", async () => {
    server["GET stacks/3/status"] = {
      name: "shop",
      environment: "dev",
      outcome: "unknown",
      findings: [
        { label: "disk", outcome: "ok", detail: "half free" },
        { label: "backup", outcome: "unknown", detail: "no command", no_check: true },
      ],
    };
    await signedIn("viewer", "#/stacks");
    await screen.findByText("no check for backup");
    expect(screen.getByText("Running")).toBeTruthy();
    await screen.findByText("1 running");
    await screen.findByText("1 stack, all running");
    expect(screen.queryByText(/good/i)).toBeNull();
    expect(screen.queryByText(/not checked/i)).toBeNull();
  });

  it("says of an update whether something showed that the version works", async () => {
    const attempt = { kind: "update", before: null, ending: "succeeded", message: "" };
    server["GET stacks/3/history"] = {
      attempts: [
        { ...attempt, from: "1.0", to: "1.1", started: 100, finished: 110 },
        { ...attempt, from: "1.1", to: "1.2", started: 200, finished: 210, proven: true },
        { ...attempt, from: "1.2", to: "1.3", started: 300, finished: 310, proven: false },
      ],
    };
    await signedIn("viewer", "#/stacks/3");
    const row = async (title: string) =>
      (await screen.findByText(title)).closest("li")?.textContent ?? "";
    expect(await row("Update from 1.0 to 1.1")).toContain("Worked");
    expect(await row("Update from 1.1 to 1.2")).toMatch(/^Verified/);
    const unproven = await row("Update from 1.2 to 1.3");
    expect(unproven).toMatch(/^Not verified/);
    expect(unproven).toContain("Nothing showed that it works");
  });

  it("offers to put a database back to an owner only", async () => {
    server["GET stacks"] = [{ ...STACK, can_restore: true, can_backup: true }];
    server["GET stacks/3/history"] = {
      attempts: [
        {
          kind: "update",
          from: "1.0",
          to: "1.1",
          started: 100,
          before: 105,
          finished: 110,
          ending: "failed",
          message: "",
        },
      ],
    };
    await signedIn("operator", "#/stacks/3");
    await waitFor(() => expect(button("Go back to 1.0…").disabled).toBe(false));
    click("Go back to 1.0…");
    expect(dialog().getByText(/Only an owner can do this/)).toBeTruthy();
    expect(button("Go back, lose what is newer").disabled).toBe(true);
    expect(button("Go back, keep the data").disabled).toBe(false);
  });
});

describe("a panel under load", () => {
  it("waits out too many at once about a stack without a word, and says it when it stays", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    server["GET stacks/3/status"] = refused(429, "this stack answers slowly", {
      "Retry-After": "5",
    });
    await signedIn("operator", "#/stacks/3");
    // On a slow machine the first question may not have left yet, so the clock is moved until each sign is there.
    const until = async (there: () => boolean) => {
      while (!there()) await act(() => vi.advanceTimersByTimeAsync(500));
    };
    await until(() => sent("GET stacks/3/status").length > 1);
    expect(screen.queryByText(/answers slowly/)).toBeNull();
    await until(() => screen.queryByText("this stack answers slowly") !== null);
  });

  it("tries a sign-in again when it was dropped without an answer", async () => {
    let tries = 0;
    server["POST session"] = () => {
      tries += 1;
      if (tries < 2) throw new TypeError("Failed to fetch");
      return { token: "s1", device: "d1" };
    };
    server["GET me"] = me("viewer");
    render(<Root />);
    await screen.findByRole("button", { name: "Sign in" });
    type("Name", "ann");
    type("Password", "a long password");
    click("Sign in");
    await screen.findByRole("navigation", { name: "Menu" }, { timeout: 4000 });
  });

  it("asks nothing about a stack that was just taken off", async () => {
    server["DELETE stacks/3"] = {};
    await signedIn("admin", "#/stacks/3");
    await screen.findByText("shop-app-1");
    // The list is read again slowly: the old one still names the stack.
    server["GET stacks"] = () => new Promise(() => {});
    click("Remove from this list…");
    fireEvent.click(dialog().getByRole("button", { name: "Remove from the list" }));
    await screen.findByRole("heading", { name: "Stacks" });
    const before = asked.filter((one) => one.what.includes("stacks/3")).length;
    await act(() => new Promise((done) => setTimeout(done, 50)));
    expect(asked.filter((one) => one.what.includes("stacks/3")).length).toBe(before);
    expect(screen.queryByRole("link", { name: "shop dev" })).toBeNull();
  });
});

describe("answers that come in parts", () => {
  const by = { kind: "person", id: 2, name: "olga" };
  const attempt = (number: number) => ({
    kind: "update",
    from: `1.${number - 1}`,
    to: `1.${number}`,
    started: number * 100,
    before: null,
    finished: number * 100 + 5,
    ending: "succeeded",
    message: "",
    by,
  });
  const order = (number: number) => ({
    id: number,
    title: `Update to 1.${number}`,
    started: number * 100 - 1,
    finished: number * 100 + 6,
    running: false,
    problem: null,
    by,
  });

  it("loads older changes when asked, each once and joined with its order", async () => {
    server["GET stacks/3/history"] = { attempts: [attempt(3), attempt(4)], next: 2 };
    server["GET stacks/3/jobs"] = [order(4), order(3), order(2)];
    await signedIn("operator", "#/stacks/3");
    await screen.findByText("Update from 1.3 to 1.4");
    // The order of a change that is not read yet waits for it.
    expect(screen.queryByText("Update to 1.2")).toBeNull();
    server["GET stacks/3/history"] = { attempts: [attempt(1), attempt(2)], next: null };
    click("Show older changes");
    await screen.findByText("Update from 1.1 to 1.2");
    expect(screen.queryByText("Update to 1.2")).toBeNull();
    expect(screen.getAllByText(/^Update from/)).toHaveLength(4);
    expect(button(/^Output of Update from 1.1 to 1.2/)).toBeTruthy();
    none("Show older changes");
    // A new change pushes one out of the newest ones: it stays shown.
    server["GET stacks/3/history"] = { attempts: [attempt(4), attempt(5)], next: 3 };
    click("Refresh");
    await screen.findByText("Update from 1.4 to 1.5");
    expect(screen.getAllByText(/^Update from/)).toHaveLength(5);
  });

  it("says how many lines of an output are not shown, and where all of it is", async () => {
    server["GET stacks/3/job"] = {
      id: 7,
      title: "Update to 2.0",
      started: 100,
      finished: 101,
      running: false,
      question: null,
      lines: ["the last line"],
      next: 1201,
      left_out: 1200,
      problem: null,
    };
    await signedIn("operator", "#/stacks/3/change/7");
    await screen.findByText("the last line");
    expect(screen.getByText(/The first 1,200 lines are not shown here/)).toBeTruthy();
    expect(screen.getByText(".orcargo/dev/jobs/7.jsonl")).toBeTruthy();
  });
});

const address = (name: string, more: object = {}) => ({
  name,
  url: `http://${name}`,
  stack: { number: 3, name: "shop", environment: "dev" },
  service: "app",
  port: 8080,
  from: "added",
  id: 7,
  state: "works",
  ...more,
});
const names = (addresses: object[], gateway: object = { state: "running", port: 80 }) => ({
  format: 1,
  gateway,
  addresses,
  notes: [],
});
const row = (name: string) =>
  within(screen.getByRole("listitem", { name: new RegExp(`^${name},`) }));

describe("addresses", () => {
  const ALL = [
    address("a.localhost"),
    address("b.localhost", { state: "stopped", from: "settings_file", id: undefined }),
    address("c.localhost", {
      state: "name_taken",
      from: "settings_file",
      id: undefined,
      taken_by: { number: 4, name: "blog", environment: "dev" },
    }),
    address("d.localhost", { state: "name_free", from: "settings_file", id: undefined }),
    address("e.localhost", { state: "no_service" }),
    address("f.localhost", { state: "not_answering" }),
    address("g.localhost", { state: "not_reachable", detail: "The details are for operators." }),
    address("h.localhost", { state: "waiting" }),
    address("i.localhost", { state: "refused" }),
    address("j.localhost", { state: "too_many" }),
    address("k.localhost", { state: "gateway_down" }),
    address("l.localhost", { state: "unknown" }),
    address("m.localhost", {
      state: "moved_to_the_moon",
      detail: "nothing is known of it",
    }),
  ];

  it("show a viewer every state in words, and nothing that changes something", async () => {
    server["GET addresses"] = names(ALL);
    await signedIn("viewer", "#/addresses");
    await screen.findByText("Works");
    for (const [name, word] of [
      ["a", "Works"],
      ["b", "Stack stopped"],
      ["c", "Name taken"],
      ["d", "Name free"],
      ["e", "No such service"],
      ["f", "App does not answer"],
      ["g", "Out of reach"],
      ["h", "Waits"],
      ["i", "Refused"],
      ["j", "Too many names"],
      ["k", "Gateway not running"],
      ["l", "Not known"],
      ["m", "Moved to the moon"],
    ] as const) {
      expect(row(`${name}.localhost`).getByText(word)).toBeTruthy();
    }
    expect(row("c.localhost").getByText(/blog dev has this name/)).toBeTruthy();
    expect(row("b.localhost").getByText(/change it there/)).toBeTruthy();
    // What another stack has, or nobody, is not a link.
    expect(row("c.localhost").queryByRole("link", { name: /c\.localhost/ })).toBeNull();
    expect(
      row("a.localhost")
        .getByRole("link", { name: /a\.localhost/ })
        .getAttribute("href"),
    ).toBe("http://a.localhost");
    // A state the page does not know is shown with its text, never as good.
    const later = row("m.localhost");
    expect(later.getByText("nothing is known of it")).toBeTruthy();
    expect(later.getByText("Moved to the moon").getAttribute("data-tone")).toBe("warn");
    for (const name of [/Add an address/, /^Remove/, /^Give/, /^Look at/]) none(name);
  });

  it("say how to install the gateway when there is none", async () => {
    server["GET addresses"] = names([], { state: "not_installed", port: 0 });
    await signedIn("admin", "#/addresses");
    await screen.findByText("Not installed");
    expect((screen.getByLabelText(/Run this in a terminal/) as HTMLInputElement).value).toBe(
      "orcargo gateway install",
    );
    expect(screen.getByText("No address yet")).toBeTruthy();
  });

  it("say what a detail says, and not that nothing answers", async () => {
    const detail = "it only sends visitors on to https://f.localhost/";
    server["GET addresses"] = names([address("f.localhost", { state: "not_answering", detail })]);
    await signedIn("admin", "#/addresses");
    await screen.findByText(detail);
    expect(screen.queryByText(/Nothing answers on port/)).toBeNull();
  });

  it("let an operator look again, and no more", async () => {
    server["GET addresses"] = names([
      address("a.localhost"),
      address("f.localhost", { state: "not_answering", id: 9 }),
    ]);
    server["POST addresses/9/look"] = names([]);
    await signedIn("operator", "#/addresses");
    fireEvent.click(await screen.findByRole("button", { name: "Check f.localhost again" }));
    await waitFor(() => expect(sent("POST addresses/9/look")).toHaveLength(1));
    for (const name of [/Add an address/, /^Remove/, /^Look at a/]) none(name);
  });

  it("let an admin add one, choosing from what is there and checking the name", async () => {
    server["GET addresses"] = names([
      address("taken.localhost", { stack: { number: 4, name: "blog", environment: "dev" } }),
    ]);
    server["GET stacks/3/services"] = [
      { name: "net", ports: [], on_host: true },
      { name: "app", ports: [8080, 9000], on_host: false },
      { name: "api", ports: [], on_host: false },
    ];
    server["POST addresses"] = { id: 1, next: "It is given to the gateway." };
    await signedIn("admin", "#/addresses");
    await screen.findByText("Works");
    click("Add an address…");
    const form = dialog();
    const value = (label: string | RegExp) =>
      (form.getByLabelText(label) as HTMLInputElement).value;
    await waitFor(() => expect(value("Service")).toBe("app"));
    expect(value("Port inside the container")).toBe("8080");
    type("Service", "api", form);
    expect(value("Port inside the container")).toBe("");
    type("Service", "app", form);
    const name = form.getByLabelText("Name") as HTMLInputElement;
    for (const [written, said] of [
      ["shop", /A name has a dot/],
      ["shop.example.com", /for this machine only, so the name has to end in \.localhost/],
      ["a_b.localhost", /Between dots/],
      ["Taken.LocalHost.", /blog dev has this name already/],
    ] as const) {
      type("Name", written, form);
      expect(form.getByText(said)).toBeTruthy();
      expect(name.validity.valid).toBe(false);
    }
    type("Name", "Shop.localhost", form);
    expect(name.validity.valid).toBe(true);
    fireEvent.submit(name.closest("form") as HTMLFormElement);
    await screen.findByText("It is given to the gateway.");
    expect(sent("POST addresses")[0]?.body).toEqual({
      stack: 3,
      name: "shop.localhost",
      service: "app",
      port: 8080,
    });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("remove one after asking, and ask for the password when the server does", async () => {
    server["GET addresses"] = names([address("a.localhost")]);
    let confirmed = false;
    server["DELETE addresses/7"] = () =>
      confirmed
        ? { next: "The name stops answering." }
        : new Response('{"needs":"confirm"}', { status: 403 });
    server["POST me/confirm"] = () => {
      confirmed = true;
      return {};
    };
    await signedIn("admin", "#/addresses");
    fireEvent.click(await screen.findByRole("button", { name: /^Remove a\.localhost/ }));
    expect(sent("DELETE addresses/7")).toHaveLength(0);
    expect(dialog().getByText(/Nothing of the stack is touched/)).toBeTruthy();
    click("Remove");
    await screen.findByText("Give your password again");
    type("Password", "a long password", dialog());
    click("Continue");
    await screen.findByText("The name stops answering.");
    expect(sent("DELETE addresses/7")).toHaveLength(2);
    // The button that was pressed is gone, so the keyboard goes on from a control that shows it.
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Add an address…" })),
    );
  });

  it("give a free name to the stack that waits for it", async () => {
    server["GET addresses"] = names([
      address("d.localhost", { state: "name_free", id: undefined }),
    ]);
    server["POST addresses/give"] = { next: "It leads there soon." };
    await signedIn("admin", "#/addresses");
    fireEvent.click(await screen.findByRole("button", { name: "Give d.localhost to shop dev" }));
    click("Give it");
    await screen.findByText("It leads there soon.");
    expect(sent("POST addresses/give")[0]?.body).toEqual({ stack: 3, name: "d.localhost" });
  });

  it("are links on the list of stacks and on the page of a stack", async () => {
    server["GET addresses"] = names([
      address("shop.localhost"),
      address("api.localhost", { state: "stopped" }),
      address("blog.localhost", { state: "name_taken" }),
    ]);
    await signedIn("viewer");
    const link = await screen.findByRole("link", { name: /shop\.localhost/ });
    expect(link.getAttribute("href")).toBe("http://shop.localhost");
    expect(screen.getByText("and 1 more")).toBeTruthy();
    cleanup();
    await signedIn("viewer", "#/stacks/3");
    const list = await screen.findByRole("list", { name: "Addresses" });
    expect(within(list).getAllByRole("link")).toHaveLength(2);
    expect(within(list).getByText("(stack stopped)")).toBeTruthy();
    expect(within(list).queryByText(/blog\.localhost/)).toBeNull();
  });

  it("are not shown as current once they cannot be read", async () => {
    server["GET addresses"] = names([address("shop.localhost")]);
    await signedIn("viewer");
    await screen.findByRole("link", { name: /shop\.localhost/ });
    server["GET addresses"] = () => new Response("no", { status: 502 });
    fireEvent(document, new Event("visibilitychange"));
    await waitFor(() => expect(screen.queryByRole("link", { name: /shop\.localhost/ })).toBeNull());
  });

  const PUBLIC = { state: "running", port: 80, public: true, https_port: 443 };
  const RECORDS = [
    { type: "A", name: "d.example.com", value: "203.0.113.7" },
    { type: "AAAA", name: "d.example.com", value: "2001:db8::7" },
  ];
  const secure = (name: string, more: object = {}) =>
    address(name, { url: `https://${name}`, ...more });
  const PUBLIC_ALL = [
    secure("a.example.com", { certificate: "89 days left" }),
    address("b.localhost", { state: "not_served" }),
    secure("d.example.com", { state: "waits_for_dns", record: RECORDS }),
    secure("e.example.com", {
      state: "dns_unknown",
      record: [{ type: "A", name: "e.example.com" }],
    }),
    secure("f.example.com", { state: "waits_for_certificate" }),
    secure("g.example.com", {
      state: "certificate_failed",
      detail: "The details are for operators.",
    }),
  ];

  it("say how each public name stands, what to do, and which records to make", async () => {
    server["GET addresses"] = names(PUBLIC_ALL, PUBLIC);
    await signedIn("viewer", "#/addresses");
    await screen.findByText("Works");
    expect(screen.getByText(/public: it serves the names on ports 80 and 443/)).toBeTruthy();
    for (const [name, word, todo] of [
      ["b.localhost", "Not served", /A public gateway serves no \.localhost names/],
      ["d.example.com", "Waits for DNS", /Make the record below/],
      ["e.example.com", "DNS not known", /could not be told/],
      ["f.example.com", "Waits for certificate", /only 10 new names/],
      ["g.example.com", "Certificate failed", /ports 80 and 443 are open/],
    ] as const) {
      expect(row(name).getByText(word)).toBeTruthy();
      expect(row(name).getByText(todo)).toBeTruthy();
    }
    expect(row("a.example.com").getByText("Certificate: 89 days left")).toBeTruthy();
    // Each field of the DNS provider's form has its value alone, to copy.
    const fields = (name: string, label: string) =>
      (row(name).queryAllByLabelText(label) as HTMLTextAreaElement[]).map((one) => one.value);
    expect(fields("d.example.com", "Name")).toEqual(["d.example.com", "d.example.com"]);
    expect(fields("d.example.com", "Value")).toEqual(["203.0.113.7", "2001:db8::7"]);
    expect(row("d.example.com").getByText("Record to make: type AAAA")).toBeTruthy();
    // Without an address of its own to give, there is nothing to copy, and the page says which is meant.
    expect(fields("e.example.com", "Value")).toEqual([]);
    expect(row("e.example.com").getByText(/the public address of this machine/)).toBeTruthy();
    expect(row("g.example.com").getByText("The details are for operators.")).toBeTruthy();
    // What only a terminal can do is offered to who may add names.
    expect(screen.queryByLabelText("If it does lead here, run")).toBeNull();
  });

  it("show an admin the command that says a name leads here", async () => {
    server["GET addresses"] = names(PUBLIC_ALL, PUBLIC);
    await signedIn("admin", "#/addresses");
    await screen.findByText("DNS not known");
    const command = row("e.example.com").getByLabelText("If it does lead here, run");
    expect((command as HTMLTextAreaElement).value).toBe(
      "orcargo gateway add 3 e.example.com --service app --port 8080 --leads-here",
    );
  });

  it("say when DNS was asked too lately to be asked again", async () => {
    const waiting = secure("d.example.com", { state: "waits_for_dns", record: RECORDS, id: 9 });
    server["GET addresses"] = names([waiting], PUBLIC);
    server["POST addresses/9/look"] = { ...names([waiting], PUBLIC), dns_again_in_seconds: 42 };
    await signedIn("operator", "#/addresses");
    fireEvent.click(await screen.findByRole("button", { name: "Check d.example.com again" }));
    await screen.findByText(/not asked again for 42 s/);
  });

  it("install a public gateway again as a public one", async () => {
    server["GET addresses"] = names([], { ...PUBLIC, state: "missing" });
    await signedIn("admin", "#/addresses");
    await screen.findByText("Gone");
    expect((screen.getByLabelText(/Run this in a terminal/) as HTMLInputElement).value).toBe(
      "orcargo gateway install --public",
    );
  });

  it.each([
    [
      "a public gateway",
      PUBLIC,
      "shop.localhost",
      /serves no \.localhost names/,
      "shop.example.com",
    ],
    [
      "no gateway",
      { state: "not_installed", port: 0 },
      "shop",
      /A name has a dot/,
      "shop.example.com",
    ],
  ])(
    "check a new name against %s, and warn of a public one",
    async (_, gateway, bad, said, good) => {
      server["GET addresses"] = names([], gateway);
      server["GET stacks/3/services"] = [{ name: "app", ports: [8080], on_host: false }];
      await signedIn("admin", "#/addresses");
      await screen.findByText("No address yet");
      click("Add an address…");
      const form = dialog();
      const name = form.getByLabelText("Name") as HTMLInputElement;
      type("Name", bad, form);
      expect(form.getByText(said)).toBeTruthy();
      expect(name.validity.valid).toBe(false);
      expect(form.queryByText("This is a public name")).toBeNull();
      type("Name", good, form);
      expect(name.validity.valid).toBe(true);
      expect(form.getByText("This is a public name")).toBeTruthy();
      expect(form.getByText(/public logs of certificates/)).toBeTruthy();
    },
  );

  it("say how long ago the list was looked at, and that a change is not in it yet", async () => {
    server["GET addresses"] = {
      ...names([address("a.localhost")]),
      seen_seconds_ago: 40,
      before_a_change: true,
    };
    await signedIn("viewer", "#/addresses");
    await screen.findByText(/Last checked 40 s ago/);
    expect(screen.getByText(/from before the last change/)).toBeTruthy();
  });
});
