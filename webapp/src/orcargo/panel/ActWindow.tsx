import { type ReactNode, useEffect, useRef } from "react";
import s from "../page.module.css";
import { Window } from "../parts";
import { Problem, useSending } from "./fields";

/** Says what an act does, and does it when the person says so. */
export function ActWindow({
  title,
  yes,
  danger = false,
  disabled = false,
  work,
  onClose,
  children,
}: {
  title: string;
  yes: string;
  danger?: boolean;
  disabled?: boolean;
  work: () => Promise<void>;
  onClose: () => void;
  children: ReactNode;
}) {
  const sending = useSending();
  // In a long window on a phone the refusal is below what is in view: bring it there.
  const said = useRef<HTMLFormElement>(null);
  const refused = sending.problem !== null || sending.waits > 0;
  useEffect(() => {
    if (refused) said.current?.lastElementChild?.scrollIntoView?.({ block: "nearest" });
  }, [refused]);
  return (
    <Window
      title={title}
      onClose={onClose}
      footer={
        <button
          type="submit"
          form="act"
          className={s.button}
          data-tone={danger ? "danger" : "main"}
          disabled={disabled || sending.held}
        >
          {yes}
        </button>
      }
    >
      <form id="act" ref={said} className={s.form} onSubmit={sending.submit(work)}>
        {children}
        <Problem state={sending} />
      </form>
    </Window>
  );
}
