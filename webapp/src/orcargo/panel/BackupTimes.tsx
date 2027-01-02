import { useState } from "react";
import { Callout } from "@/components/page/Callout";
import { Card } from "@/components/page/Card";
import { send } from "../api";
import s from "../page.module.css";
import { Button, When } from "../parts";
import { ActWindow } from "./ActWindow";
import type { Kept } from "./BackupsKept";
import type { Role } from "./session";

/** The most times of a day that the server takes. */
const MOST = 24;
/** At night in most of Europe, Africa and America; a person changes it. */
const FIRST = "02:30";

/** A time of the day in UTC, as the clock of this browser shows it today. */
export function here(time: string): string {
  const at = new Date();
  const [hour = 0, minute = 0] = time.split(":").map(Number);
  at.setUTCHours(hour, minute, 0, 0);
  return at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
}

const listed = (times: string[]) => times.join(", ");

/** When backups of a catalogue app are made by themselves. Only an owner changes that. */
export function BackupTimes({
  number,
  name,
  role,
  kept,
  onSaved,
}: {
  number: number;
  name: string;
  role: Role;
  kept: Kept;
  onSaved: () => void;
}) {
  const [open, setOpen] = useState(false);
  const { times, next } = kept;
  const owner = role === "owner";
  return (
    <Card title="Scheduled backups">
      <div className={s.form}>
        {times === null ? (
          <Callout tone="warn" title="The times cannot be read" role="status">
            The choice that was written down cannot be read, so no backup is made by itself.{" "}
            {owner ? "Choose again to set it." : "An owner can choose again."}
          </Callout>
        ) : times.length === 0 ? (
          <p className={s.keptNow}>
            <strong>No backup is made by itself.</strong>
            <span>One is made when somebody orders it, and before every update.</span>
          </p>
        ) : (
          <p className={s.keptNow}>
            <strong>Every day at {listed(times)} UTC.</strong>
            <span>
              {next === null ? null : (
                <>
                  The next one is <When at={next} /> where you are.{" "}
                </>
              )}
              One that fails or is missed is shown under Problems, and sent to the alert
              destinations that are set.
            </span>
          </p>
        )}
        {owner ? (
          <div className={s.actions}>
            <Button onClick={() => setOpen(true)}>
              {times?.length ? "Change the times…" : "Set times…"}
            </Button>
          </div>
        ) : (
          <p className={s.quiet}>Only an owner can change the times.</p>
        )}
      </div>
      {open ? (
        <Choose
          number={number}
          name={name}
          kept={kept}
          onClose={() => setOpen(false)}
          onSaved={() => {
            setOpen(false);
            onSaved();
          }}
        />
      ) : null}
    </Card>
  );
}

function Choose({
  number,
  name,
  kept,
  onClose,
  onSaved,
}: {
  number: number;
  name: string;
  kept: Kept;
  onClose: () => void;
  onSaved: () => void;
}) {
  const [none, setNone] = useState(false);
  // Each with a number of its own, so that taking one away leaves the others as they are.
  const [rows, setRows] = useState(() =>
    (kept.times?.length ? kept.times : [FIRST]).map((time, id) => ({ id, time })),
  );
  const times = [...new Set(rows.map((row) => row.time).filter(Boolean))].sort();
  const whole = rows.every((row) => row.time);
  return (
    <ActWindow
      title={`Scheduled backups of ${name}`}
      yes={
        none
          ? "Make none by itself"
          : whole
            ? `Back up at ${listed(times)} UTC`
            : "Back up at these times"
      }
      onClose={onClose}
      work={async () => {
        await send(`stacks/${number}/backup-times`, "POST", { times: none ? [] : times });
        onSaved();
      }}
    >
      <fieldset className={s.choices}>
        <legend>When a backup is made by itself</legend>
        <label className={s.pick}>
          <input
            type="radio"
            name="times"
            checked={!none}
            onChange={() => setNone(false)}
            data-first
          />
          <span>
            <strong>Every day at these times</strong>
            <span className={s.quiet}>In UTC, so they do not move with summer time.</span>
          </span>
        </label>
        <label className={s.pick}>
          <input type="radio" name="times" checked={none} onChange={() => setNone(true)} />
          <span>
            <strong>Never</strong>
            <span className={s.quiet}>Somebody has to think of it.</span>
          </span>
        </label>
      </fieldset>
      {none ? null : (
        <>
          {rows.map((row, place) => (
            <div key={row.id} className={s.timeRow}>
              <label className={s.field}>
                <span>{rows.length === 1 ? "Time (UTC)" : `Time ${place + 1} (UTC)`}</span>
                <input
                  type="time"
                  value={row.time}
                  onChange={(event) => {
                    const time = event.target.value;
                    setRows((all) =>
                      all.map((one) => (one.id === row.id ? { ...one, time } : one)),
                    );
                  }}
                  aria-describedby={`time-${row.id}`}
                  required
                />
              </label>
              <span id={`time-${row.id}`} className={s.quiet}>
                {row.time ? `${here(row.time)} where you are` : "Give a time"}
              </span>
              {rows.length > 1 ? (
                <Button
                  onClick={() => setRows((all) => all.filter((one) => one.id !== row.id))}
                  aria-label={`Take away time ${place + 1}`}
                >
                  Take away
                </Button>
              ) : null}
            </div>
          ))}
          {rows.length < MOST ? (
            <div className={s.actions}>
              <Button
                onClick={() =>
                  setRows((all) => [
                    ...all,
                    { id: Math.max(...all.map((one) => one.id)) + 1, time: "" },
                  ])
                }
              >
                Add a time
              </Button>
            </div>
          ) : null}
          <Callout tone="neutral" title="What happens at that time">
            <ul className={s.points}>
              <li>
                <strong>The app is stopped while its backup is made,</strong> and starts again after
                it. Choose a time when nobody uses it.
              </li>
              <li>
                <strong>A backup begins up to an hour late</strong> when this machine was off or a
                change was running. After that it is missed, and you are told.
              </li>
              {kept.keep === null ? (
                <li>
                  <strong>All backups are kept,</strong> so the folder grows every day. Choose under
                  “Backups kept” how many stay.
                </li>
              ) : null}
            </ul>
          </Callout>
        </>
      )}
    </ActWindow>
  );
}
