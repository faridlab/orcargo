import { IconExternalLink } from "@tabler/icons-react";
import type { ReactNode } from "react";
import s from "../page.module.css";
import { type Address, href, stateOf } from "./states";

/** One address as a link, with its state in words when it is not well. */
export function AddressLink({ one, children }: { one: Address; children?: ReactNode }) {
  return (
    <span className={s.address}>
      <a className={s.alertLink} href={href(one)} target="_blank" rel="noreferrer">
        {children ?? one.url}
        <IconExternalLink size={14} stroke={1.8} aria-hidden />
      </a>
      {one.state === "works" ? null : (
        <span className={s.quiet}> ({stateOf(one).word.toLowerCase()})</span>
      )}
    </span>
  );
}
