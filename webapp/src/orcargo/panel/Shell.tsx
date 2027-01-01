import {
  IconBellRinging,
  IconDatabase,
  IconHistory,
  IconMenu2,
  IconSettings,
  IconStack2,
  IconTerminal2,
  IconUserCircle,
  IconUsers,
  IconWorld,
} from "@tabler/icons-react";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { Callout } from "@/components/page/Callout";
import { api, send } from "../api";
import { Logo } from "../Logo";
import s from "../page.module.css";
import { Button, PageHead } from "../parts";
import { type Look, useLook } from "../useLook";
import { Account } from "./Account";
import { Activity } from "./Activity";
import { Addresses } from "./Addresses";
import { Commands } from "./Commands";
import { Disk } from "./Disk";
import { EnvironmentPage } from "./environment/EnvironmentPage";
import { useNarrow, useObservations } from "./environment/observations";
import { GitHub, useGitHubReturn } from "./GitHub";
import type { SignOut } from "./Panel";
import { People } from "./People";
import { Problems } from "./Problems";
import { type Route, useRoute } from "./route";
import { Settings } from "./Settings";
import { StackPage, Stacks, type Tallied } from "./Stacks";
import { atLeast } from "./session";
import type { ActivityPage, Me, Watch } from "./types";
import type { Workspace } from "./Workspace";

/** How often the page looks at the list of stacks and at what the alerts see. */
export const LIST_EVERY = 30_000;

/** Up to this width the menu is a bar at the foot; the same number is in page.module.css. */
const BAR = 959;

const TITLES: Record<Route["screen"], string> = {
  stacks: "Stacks",
  stack: "Stacks",
  environment: "Stacks",
  addresses: "Addresses",
  disk: "Disk",
  activity: "Activity",
  problems: "Problems",
  people: "People",
  settings: "Settings",
  account: "My account",
  commands: "Commands",
};

/** The menu and the screen that it is at. */
export function Shell({
  me,
  entered,
  meChanged,
  onSignOut,
}: {
  me: Me;
  /** The person just signed in: the form that had the keyboard is gone. */
  entered: boolean;
  meChanged: () => void;
  onSignOut: SignOut;
}) {
  const route = useRoute();
  const githubFocused = route.screen === "settings" && route.github === true;
  const [githubReturn, clearGitHubReturn] = useGitHubReturn(me.role === "owner");
  const [opened, setMenu] = useState(false);
  // On a wide screen all of the menu is beside the screen, and nothing opens.
  const menu = useNarrow(BAR) && opened;
  const listed = useLook(api.stacks, LIST_EVERY);
  const workspace = useLook(() => send<Workspace | null>("workspace", "GET"), LIST_EVERY);
  const watched = useLook(() => send<Watch[]>("problems", "GET"), LIST_EVERY);
  // The newest of what was done: the menu says whether a change runs, and the screen of activity shows it.
  const news = useLook(() => send<ActivityPage>("activity", "GET"), LIST_EVERY);
  // A change begins or ends where its window opens and closes, and the other screens say so at once.
  const address = `${route.screen}/${"number" in route ? route.number : ""}/${"change" in route ? route.change : ""}`;
  const was = useRef(address);
  const newsAgain = news.again;
  useEffect(() => {
    if (was.current === address) return;
    was.current = address;
    newsAgain();
  }, [address, newsAgain]);
  const observations = useObservations();
  const [tally, setTally] = useState<Tallied | null>(null);
  // While a change waits to be applied, its end is soon.
  const [soon, setSoon] = useState(false);
  const names = useLook(api.addresses, soon ? 5_000 : LIST_EVERY);
  // Links that could not be read again are not shown as current; the screen of addresses says why.
  const current = names.problem ? undefined : names.seen?.value.addresses;
  const seen = names.seen?.value;
  const waits =
    seen?.before_a_change || (seen?.addresses.some((one) => one.state === "waiting") ?? false);
  useEffect(() => setSoon(waits), [waits]);
  // What was taken off here is gone at once: until the lists are read again nothing asks about it.
  const [takenOff, setTakenOff] = useState<number[]>([]);
  const left = <T extends { number: number }>(look: Look<T[]>): Look<T[]> => ({
    ...look,
    seen: look.seen && {
      ...look.seen,
      value: look.seen.value.filter((one) => !takenOff.includes(one.number)),
    },
  });
  const stacks = left(listed);
  const problems = left(watched);
  const onTakenOff = (number: number) => {
    setTakenOff((was) => [...was, number]);
    listed.again();
    watched.again();
    names.again();
  };
  const wrong = problems.seen?.value.reduce((sum, one) => sum + one.problems.length, 0) ?? 0;
  const admin = atLeast(me.role, "admin");
  const screens = (
    [
      "stacks",
      "problems",
      "activity",
      "commands",
      "addresses",
      "disk",
      "people",
      "settings",
      "account",
    ] as const
  ).filter((screen) => admin || (screen !== "people" && screen !== "settings"));
  const here = route.screen === "stack" || route.screen === "environment" ? "stacks" : route.screen;

  // A new screen starts at its heading, also for who uses the keyboard or a screen reader.
  const main = useRef<HTMLElement>(null);
  const first = useRef(true);
  const { screen: at } = route;
  // The parts of one environment are one screen: moving between them leaves the keyboard on their links.
  const place =
    route.screen === "stack"
      ? `stack ${route.number}`
      : route.screen === "environment"
        ? `environment ${route.name} ${route.job ?? ""}`
        : route.screen;
  useEffect(() => {
    // Not at the first one: somebody may have opened the menu before this ran.
    if (!first.current) setMenu(false);
    if (at !== "stack" && at !== "environment") document.title = `${TITLES[at]} · Orcargo`;
    if ((!first.current || entered) && !githubFocused) main.current?.focus();
    first.current = false;
    // The number too: from one stack to another is a new screen.
    void place;
  }, [place, at, entered, githubFocused]);

  // On a phone the rest of the menu lies over the screen; Escape puts it away.
  useEffect(() => {
    if (!menu) return;
    const away = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setMenu(false);
      // What had the keyboard is hidden now, so its button takes it back.
      document.querySelector<HTMLElement>('[aria-controls="menu"]')?.focus();
    };
    // The screen behind it takes nothing while it is open; a press there puts it away.
    const beside = (event: PointerEvent) => {
      if (!(event.target instanceof Element && event.target.closest("nav"))) setMenu(false);
    };
    document.addEventListener("keydown", away);
    document.addEventListener("pointerdown", beside);
    return () => {
      document.removeEventListener("keydown", away);
      document.removeEventListener("pointerdown", beside);
    };
  }, [menu]);

  let screen: ReactNode;
  if (githubFocused && !admin) {
    screen = (
      <>
        <PageHead title="Settings" />
        <GitHub owner={false} focused onClear={clearGitHubReturn} />
      </>
    );
  } else if ((route.screen === "people" || route.screen === "settings") && !admin) {
    screen = (
      <>
        <PageHead title={TITLES[route.screen]} />
        <Callout
          title="Your role does not allow this"
          role="alert"
          action={
            <a className={s.link} href="#/stacks">
              Go to Stacks
            </a>
          }
        >
          {TITLES[route.screen]} is for admins and owners. Your role is {me.role}.
        </Callout>
      </>
    );
  } else if (route.screen === "stack") {
    screen = (
      <StackPage
        key={route.number}
        me={me}
        route={route}
        stacks={stacks}
        addresses={current}
        onTakenOff={onTakenOff}
        onChange={newsAgain}
      />
    );
  } else if (route.screen === "environment") {
    screen = (
      <EnvironmentPage me={me} route={route} workspace={workspace} observations={observations} />
    );
  } else if (route.screen === "addresses") {
    screen = <Addresses me={me} look={names} stacks={stacks.seen?.value} />;
  } else if (route.screen === "disk") {
    screen = <Disk me={me} />;
  } else if (route.screen === "commands") {
    screen = (
      <Commands
        environments={
          workspace.seen?.value?.environments.map((one) => one.name) ?? [
            ...new Set(stacks.seen?.value.map((one) => one.environment)),
          ]
        }
        workspace={Boolean(workspace.seen?.value)}
      />
    );
  } else if (route.screen === "activity") {
    screen = <Activity me={me} first={news} />;
  } else if (route.screen === "problems") {
    screen = <Problems me={me} look={problems} />;
  } else if (route.screen === "people") {
    screen = <People me={me} />;
  } else if (route.screen === "settings") {
    screen = (
      <Settings
        me={me}
        sends={workspace.seen?.value === null}
        githubFocused={githubFocused}
        githubReturn={githubReturn}
        clearGitHubReturn={clearGitHubReturn}
      />
    );
  } else if (route.screen === "account") {
    screen = <Account me={me} meChanged={meChanged} />;
  } else {
    screen = (
      <Stacks
        me={me}
        stacks={stacks}
        problems={problems.seen?.value}
        activity={news.problem ? undefined : news.seen?.value.entries}
        addresses={current}
        workspace={workspace}
        observations={observations}
        onTally={setTally}
      />
    );
  }

  // What the menu says about each place, from what the page asked anyway. What could not be asked is not known.
  const all = stacks.seen?.value.filter((one) => !one.removed);
  const watches = problems.seen?.value;
  const inTime = watches?.filter((one) => one.watch === "on" && one.looked !== null).length ?? 0;
  const runs =
    news.seen?.value.entries.filter((one) => one.source === "job" && one.running).length ?? 0;
  const says: Record<(typeof WORK)[number], string> = {
    stacks: !all
      ? unknown(listed)
      : // How they stand is known only while their list is open and asks each one; then the same words are here.
        !tally
        ? count(all.length, "stack", "stacks")
        : tally.said.startsWith("all ")
          ? `${count(all.length, "stack", "stacks")}, ${tally.said}`
          : tally.said,
    problems: !watches
      ? unknown(watched)
      : watched.problem
        ? "Not known now"
        : wrong > 0
          ? count(wrong, "problem", "problems")
          : watches.length === 0
            ? "Nothing to watch"
            : inTime === watches.length
              ? "No problem seen"
              : inTime === 0
                ? "Nothing is watched now"
                : `No problem seen, ${watches.length - inTime} not known`,
    activity: !news.seen
      ? unknown(news)
      : news.problem
        ? "Not known now"
        : runs > 0
          ? `${runs === 1 ? "A change is" : `${runs} changes are`} running`
          : "Nothing is running",
  };
  const alarm = { stacks: tally?.toFix ?? false, problems: wrong > 0, activity: false };

  const item = (one: (typeof screens)[number], said?: string) => {
    const Icon = ICONS[one];
    return (
      <div key={one} className={s.place}>
        <a
          href={`#/${one}`}
          className={s.item}
          aria-current={one === here ? "page" : undefined}
          // The name stays short, as a menu is read as a whole; how the place stands is said after it.
          aria-labelledby={`place-${one}`}
          aria-describedby={said ? `says-${one}` : undefined}
          data-alarm={(isWork(one) && alarm[one]) || undefined}
          data-live={(one === "activity" && runs > 0) || undefined}
          onClick={() => setMenu(false)}
        >
          <span className={s.itemNode} aria-hidden>
            <Icon size={18} stroke={1.7} />
          </span>
          <span className={s.itemText}>
            <span id={`place-${one}`} className={s.itemName}>
              {TITLES[one]}
              {one === "problems" && wrong > 0 ? (
                <span className={s.count}>
                  {wrong}
                  <span className={s.hidden}> {wrong === 1 ? "problem" : "problems"}</span>
                </span>
              ) : null}
            </span>
            {said ? (
              <span id={`says-${one}`} className={s.itemSays}>
                {said}
              </span>
            ) : null}
          </span>
        </a>
      </div>
    );
  };

  return (
    <div className={s.shell}>
      {/* No link: the part of the address after # says which screen is open. */}
      <button type="button" className={s.skip} inert={menu} onClick={() => main.current?.focus()}>
        Skip to content
      </button>
      <header className={s.side}>
        <p className={s.brand}>
          <Logo />
        </p>
        <nav aria-label="Menu" className={s.nav}>
          {/* Daily work, one after the other: how the stacks are, what is wrong, what was done about it. */}
          <div className={s.work} data-behind={menu || undefined}>
            {WORK.map((one) => item(one, says[one]))}
            <div className={`${s.place} ${s.menuCell}`}>
              <button
                type="button"
                className={s.menuButton}
                aria-expanded={menu}
                aria-controls="menu"
                onClick={() => setMenu((was) => !was)}
              >
                <span className={s.itemNode} aria-hidden>
                  <IconMenu2 size={18} stroke={1.7} />
                </span>
                <span className={s.itemName}>Menu</span>
              </button>
            </div>
          </div>
          <div id="menu" className={s.menu} data-open={menu || undefined}>
            <div className={s.menuList}>
              {screens.filter((one) => !isWork(one)).map((one) => item(one))}
            </div>
            <div className={s.who}>
              <p>
                <strong>{me.name}</strong>
                <span className={s.quiet}> {me.role}</span>
              </p>
              <Button onClick={() => void onSignOut()}>Sign out</Button>
            </div>
          </div>
        </nav>
      </header>
      <main ref={main} className={s.content} tabIndex={-1} inert={menu}>
        {screen}
      </main>
    </div>
  );
}

/** The places of daily work. The menu says how each stands. */
const WORK = ["stacks", "problems", "activity"] as const;
const isWork = (screen: string): screen is (typeof WORK)[number] =>
  (WORK as readonly string[]).includes(screen);

const ICONS = {
  stacks: IconStack2,
  problems: IconBellRinging,
  activity: IconHistory,
  addresses: IconWorld,
  disk: IconDatabase,
  people: IconUsers,
  settings: IconSettings,
  account: IconUserCircle,
  commands: IconTerminal2,
};

const count = (number: number, one: string, many: string) =>
  `${number} ${number === 1 ? one : many}`;

/** What to say while nothing was seen: that the page looks, or that it could not. */
const unknown = (look: { problem: string | null }) =>
  look.problem ? "Not known now" : "Checking…";
