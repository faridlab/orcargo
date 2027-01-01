import {
  IconAlertTriangle,
  IconCheck,
  IconChevronLeft,
  IconCircleDashed,
  IconLoader2,
  IconMinus,
  IconPointFilled,
  IconQuestionMark,
  IconX,
} from "@tabler/icons-react";
import { type ReactNode, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { type DeskTone, ToneChip } from "@/components/desk/ToneChip";
import type { Stage, StageState } from "./flow";
import s from "./page.module.css";
import { type Finding, HIDDEN, OUTCOMES, type Service, type Standing } from "./report";

const SHAPES = {
  good: IconCheck,
  warn: IconAlertTriangle,
  crit: IconX,
  neutral: IconCircleDashed,
  accent: IconLoader2,
};

/**
 * A state as a chip: a word, with a shape for its tone, so that it is told apart without its colour too.
 */
export function State({
  tone = "neutral",
  shape,
  children,
}: {
  tone?: DeskTone;
  /** For a state that must not look like another one of its tone. */
  shape?: typeof IconCheck;
  children: ReactNode;
}) {
  const Shape = shape ?? SHAPES[tone];
  return (
    <span className={s.state} data-tone={tone}>
      <ToneChip tone={tone}>
        <Shape size={12} stroke={2.4} aria-hidden />
        {children}
      </ToneChip>
    </span>
  );
}

/** `no_check` is for what nothing is set for: it never looks good, and not like a question without an answer. */
export function Mark({ outcome }: { outcome: Standing }) {
  if (outcome === "no_check") return <State shape={IconMinus}>No check</State>;
  if (outcome === "runs") return <State shape={IconPointFilled}>Running</State>;
  const { word, tone } = OUTCOMES[outcome];
  return <State tone={tone}>{word}</State>;
}

/**
 * `main` is the one thing a screen is for; `risk` stops or takes something away and asks first; `danger` is the
 * button that then does it; `quiet` is one of many in a row.
 */
export function Button({
  tone = "plain",
  ...rest
}: {
  tone?: "plain" | "main" | "danger" | "risk" | "quiet";
  ref?: React.Ref<HTMLButtonElement>;
} & React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button type="button" className={s.button} data-tone={tone} {...rest} />;
}

/** The heading of a screen: where the person is, how things stand in one sentence, and what can be done. */
export function PageHead({
  title,
  back,
  lead,
  actions,
  after,
}: {
  title: ReactNode;
  /** The screen above this one. */
  back?: { href: string; words: string };
  lead?: ReactNode;
  actions?: ReactNode;
  /** On a phone the actions come after what the screen shows, not before it. */
  after?: boolean;
}) {
  return (
    <header className={s.pageHead} data-after={after || undefined}>
      {back ? (
        <p>
          <a className={s.back} href={back.href}>
            <IconChevronLeft size={16} stroke={1.8} aria-hidden />
            {back.words}
          </a>
        </p>
      ) : null}
      <div className={s.bar}>
        <h1 className={s.title}>{title}</h1>
        {actions ? <div className={s.actions}>{actions}</div> : null}
      </div>
      {lead ? <div className={s.lead}>{lead}</div> : null}
    </header>
  );
}

const STAGES: Record<StageState, { word: string; Shape: typeof IconCheck }> = {
  done: { word: "Done", Shape: IconCheck },
  caution: { word: "Needs care", Shape: IconAlertTriangle },
  current: { word: "Running now", Shape: IconLoader2 },
  failed: { word: "Stopped here", Shape: IconX },
  waiting: { word: "Not reached", Shape: IconMinus },
  unknown: { word: "Not known", Shape: IconQuestionMark },
};

/** What stands between backticks is code. */
const withCode = (text: string) =>
  // biome-ignore lint/suspicious/noArrayIndexKey: the parts of one text keep their places
  text.split("`").map((part, place) => (place % 2 === 1 ? <code key={place}>{part}</code> : part));

/**
 * A process as its stages, in their order: which are done, where it is, where it stopped. Every stage says its
 * state in words. `live` is for a process that runs now: only then the stage it is at moves.
 */
export function Flow({
  label,
  stages,
  live = false,
  upright = false,
}: {
  label: string;
  stages: Stage[];
  live?: boolean;
  /** One stage under the other, also on a wide screen. */
  upright?: boolean;
}) {
  return (
    <ol className={s.flow} aria-label={label} data-upright={upright || undefined}>
      {stages.map((one) => {
        const moves = live && one.state === "current";
        // Only what really runs turns: a stage that waits for somebody shows a still mark.
        const { word, Shape } =
          one.state === "current" && !moves
            ? { word: "Here now", Shape: IconPointFilled }
            : STAGES[one.state];
        return (
          <li
            key={one.name}
            className={s.stage}
            data-state={one.state}
            data-live={moves || undefined}
            aria-current={one.state === "current" ? "step" : undefined}
          >
            <span className={s.node} aria-hidden>
              <Shape size={14} stroke={2.4} />
            </span>
            <span className={s.stageText}>
              <span className={s.stageName}>{one.name}</span>
              <span className={s.stageWord}>{one.word ?? word}</span>
              {one.note ? <span className={s.stageNote}>{withCode(one.note)}</span> : null}
              {one.detail ? <code className={s.stageDetail}>{one.detail}</code> : null}
            </span>
          </li>
        );
      })}
    </ol>
  );
}

/** A window over the page. The browser keeps the keyboard inside it and closes it with Escape. */
export function Window({
  title,
  wide = false,
  onClose,
  children,
  footer,
}: {
  title: string;
  wide?: boolean;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
}) {
  const box = useRef<HTMLDialogElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const label = useId();
  // A body that scrolls and holds no control could not be read to its end with the keyboard.
  const [scrolls, setScrolls] = useState(false);
  useEffect(() => {
    if (!body.current || typeof ResizeObserver === "undefined") return;
    const { current } = body;
    // Its own size changes with its content, until it is as high as the window allows.
    const watch = new ResizeObserver(() => setScrolls(current.scrollHeight > current.clientHeight));
    watch.observe(current);
    return () => watch.disconnect();
  }, []);
  useLayoutEffect(() => {
    const dialog = box.current;
    // The row that the window was opened from: its button may be another one when the window closes.
    const row = document.activeElement?.closest("li");
    if (dialog && !dialog.open) {
      dialog.showModal();
      dialog.querySelector<HTMLElement>("[data-first]")?.focus();
    }
    // Closing before it leaves the page puts the keyboard back where it was.
    return () => {
      dialog?.close?.();
      // What opened it may be gone or off by now; then the keyboard goes on from the screen, not from the top.
      queueMicrotask(() => {
        if (document.activeElement !== document.body) return;
        const near = row?.isConnected ? row.querySelector<HTMLElement>("button:enabled, a") : null;
        (near ?? document.querySelector("main"))?.focus();
      });
    };
  }, []);
  return (
    <dialog
      ref={box}
      className={s.window}
      data-wide={wide || undefined}
      aria-labelledby={label}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
    >
      <div className={s.windowHead}>
        <h2 id={label} className={s.windowTitle}>
          {title}
        </h2>
        <Button tone="quiet" onClick={onClose}>
          Close
        </Button>
      </div>
      <div
        ref={body}
        className={s.windowBody}
        {...(scrolls ? { role: "region", "aria-labelledby": label, tabIndex: 0 } : {})}
      >
        {children}
      </div>
      {footer ? <div className={s.windowFoot}>{footer}</div> : null}
    </dialog>
  );
}

/**
 * For an act that takes away what the keyboard was on, once the list is read again: it goes on from the screen,
 * or from a control of it that is named.
 */
export function toScreen(at = "main"): void {
  // After the next picture: a window that closes first would give the keyboard back to what is going.
  requestAnimationFrame(() => setTimeout(() => document.querySelector<HTMLElement>(at)?.focus()));
}

/** Text that grows at its end. It stays at the end, unless the person scrolled up to read. */
export function Lines({ label, children }: { label: string; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  // After every render: new lines are the only reason this renders.
  useEffect(() => {
    if (box.current && atEnd.current) box.current.scrollTop = box.current.scrollHeight;
  });
  return (
    <section
      ref={box}
      className={s.lines}
      // biome-ignore lint/a11y/noNoninteractiveTabindex: the keyboard must be able to scroll it
      tabIndex={0}
      aria-label={label}
      onScroll={(event) => {
        const { scrollHeight, scrollTop, clientHeight } = event.currentTarget;
        atEnd.current = scrollHeight - scrollTop - clientHeight < 40;
      }}
    >
      {children}
    </section>
  );
}

/**
 * A moment that the API gives in seconds since 1970, in the time of this computer and on 24 hours: with the day
 * when it is not today, and the year when it is not this one; `exact` also gives the seconds.
 */
export function moment(seconds: number, exact = false): string {
  const at = new Date(seconds * 1000);
  const now = new Date();
  const year = at.getFullYear() !== now.getFullYear();
  const day = year || at.getMonth() !== now.getMonth() || at.getDate() !== now.getDate();
  return at.toLocaleString([], {
    ...(day ? { month: "short", day: "numeric" } : {}),
    ...(year ? { year: "numeric" } : {}),
    hour: "2-digit",
    minute: "2-digit",
    ...(exact ? { second: "2-digit" } : {}),
    hourCycle: "h23",
  });
}

/** The same with the exact moment in UTC, as the terminal and the files write it, when it is pointed at. */
export function When({ at, seconds }: { at: number; seconds?: boolean }) {
  const exact = new Date(at * 1000).toISOString();
  return (
    <time dateTime={exact} title={`${exact.slice(0, 19).replace("T", " ")} UTC`}>
      {moment(at, seconds)}
    </time>
  );
}

/** How Orcargo writes a moment in its sentences. */
const WRITTEN = /(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\+00)(?!\d)/;
const secondsOf = (written: string) =>
  Date.parse(written.replace(" ", "T").replace("+00", "Z")) / 1000;

/** A sentence of Orcargo with its moments in the time of this computer, as everything else on the page. */
export const local = (text: string) =>
  text
    .split(WRITTEN)
    .map((part, place) =>
      place % 2 === 1 && !Number.isNaN(secondsOf(part)) ? moment(secondsOf(part)) : part,
    )
    .join("");

/** The same as something to show, where the exact moment can be seen. */
export function Sentence({ children }: { children: string }) {
  return children.split(WRITTEN).map((part, place) =>
    place % 2 === 1 && !Number.isNaN(secondsOf(part)) ? (
      // biome-ignore lint/suspicious/noArrayIndexKey: the parts of one sentence keep their places
      <When key={place} at={secondsOf(part)} />
    ) : (
      part
    ),
  );
}

/**
 * A size as a person reads it, cut and not rounded up, as `orcargo disk` prints it. What is not known is said so
 * and never shown as zero.
 */
export function bytes(size: number | null | undefined): string {
  if (size === null || size === undefined) return "not known";
  if (size < 1000) return `${size} B`;
  if (size < 1_000_000) return `${Math.floor(size / 1000)} kB`;
  if (size < 1_000_000_000) return `${Math.floor(size / 1_000_000)} MB`;
  return `${(Math.floor(size / 100_000_000) / 10).toFixed(1)} GB`;
}

/** What a finding says. For who may only look its text is left out, and its own numbers are said instead. */
export function Detail({
  one,
  say,
}: {
  one: Finding;
  /** Gives the text, or null when that was said already. */
  say: (text: string, bad: boolean) => string | null;
}) {
  if (one.detail === HIDDEN) {
    if (one.disk) return `${one.disk.used_percent}% used, ${bytes(one.disk.free)} free`;
    if (one.time !== undefined) {
      return (
        <>
          The last one is from <When at={one.time} />
        </>
      );
    }
  }
  return <Sentence>{say(one.detail, one.outcome !== "ok") ?? ""}</Sentence>;
}

export function WhyNot({ why }: { why: Service["why"] }) {
  if (!why) return null;
  const { reason, check, lines } = why;
  return (
    <div className={s.serviceWhy}>
      <p>{reason}</p>
      {check && check !== HIDDEN ? <p className={s.why}>The health check said: {check}</p> : null}
      {lines && lines !== HIDDEN ? (
        <details className={s.more}>
          <summary>Last lines it wrote</summary>
          <pre
            className={`${s.output} ${s.serviceLines}`}
            // biome-ignore lint/a11y/noNoninteractiveTabindex: the keyboard must be able to scroll it
            tabIndex={0}
          >
            {lines}
          </pre>
        </details>
      ) : null}
      {check === HIDDEN || lines === HIDDEN ? <p>{HIDDEN}</p> : null}
    </div>
  );
}

/** A sentence of the program, with what stands between backticks as code. */
export function Words({ children }: { children: string }) {
  return children.split("`").map((part, place) =>
    // biome-ignore lint/suspicious/noArrayIndexKey: the parts of one sentence keep their places
    place % 2 === 1 ? <code key={place}>{part}</code> : part,
  );
}

/** Something to take away from the page, with a button that copies it. */
export function Copy({ label, value, long }: { label: string; value: string; long?: boolean }) {
  const [done, setDone] = useState<string | null>(null);
  const box = useRef<HTMLInputElement & HTMLTextAreaElement>(null);
  const id = useId();
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(value);
      setDone("Copied.");
    } catch {
      box.current?.select();
      setDone("The browser did not allow it. The text is selected: copy it yourself.");
    }
  };
  return (
    <div className={s.field}>
      <label className={s.field} htmlFor={id}>
        <span>{label}</span>
        {long ? (
          // Where the box does not grow with its text, three lines hold a record on a phone.
          <textarea
            id={id}
            ref={box}
            readOnly
            rows={3}
            value={value}
            onFocus={(event) => event.target.select()}
          />
        ) : (
          <input
            id={id}
            ref={box}
            readOnly
            value={value}
            onFocus={(event) => event.target.select()}
          />
        )}
      </label>
      <div className={s.actions}>
        <Button onClick={() => void copy()}>Copy</Button>
        <span className={s.quiet} role="status">
          {done}
        </span>
      </div>
    </div>
  );
}
