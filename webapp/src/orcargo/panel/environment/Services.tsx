import type { ReactNode } from "react";
import { Card } from "@/components/page/Card";
import { Detail, Mark, WhyNot } from "../../parts";
import { hiddenOnce, type Report, servicesForCard, standingOf } from "../../report";
import e from "./environment.module.css";

/** One value of a row. Its name is the head of the column on a wide screen, and stands over it on a narrow one. */
export function Cell({
  label,
  wide,
  empty,
  children,
}: {
  label: string;
  /** There is no value: where room is short the cell is left out. */
  empty?: boolean;
  /** On a narrow screen it takes the whole width. */
  wide?: boolean;
  children: ReactNode;
}) {
  return (
    <span className={e.cell} data-wide={wide || undefined} data-empty={empty || undefined}>
      <span className={e.cellLabel}>{label}</span>
      {children}
    </span>
  );
}

const none = <span className={e.sub}>–</span>;

/** Every service of a report: a compact table on a wide screen, the facts of each service on a phone. */
export function ServiceTable({ report, old }: { report: Report; old?: boolean }) {
  const services = report.services ?? [];
  if (services.length === 0) return null;
  return (
    <div className={`${e.grid} ${old ? e.old : ""}`} data-kind="services">
      <div className={e.gridHead} aria-hidden>
        <span>Service</span>
        <span>State</span>
        <span>Version</span>
        <span>Health</span>
        <span>Since</span>
        <span>Host ports</span>
      </div>
      <ul aria-label="Services">
        {servicesForCard(services).map((one) => (
          <li key={one.container || one.service} className={e.gridRow}>
            <Cell label="Service">
              <strong>{one.service}</strong>
              {one.container ? <span className={e.sub}>{one.container}</span> : null}
            </Cell>
            <Cell label="State">
              <Mark outcome={standingOf(one)} />
              <span className={e.sub}>{one.state || "no container"}</span>
            </Cell>
            <Cell label="Version" empty={!one.version}>
              {one.version || none}
            </Cell>
            <Cell label="Health" empty={!one.health}>
              {one.health || none}
            </Cell>
            <Cell label="Since" empty={!one.since}>
              {one.since || none}
            </Cell>
            <Cell label="Host ports" empty={!one.ports?.length}>
              {one.ports?.length ? one.ports.join(", ") : none}
            </Cell>
            <WhyNot why={one.why} />
          </li>
        ))}
      </ul>
    </div>
  );
}

/** The checks of a report, worst first. */
export function CheckList({ report, old }: { report: Report; old?: boolean }) {
  const rank = { fail: 0, warn: 1, unknown: 2, ok: 3 };
  const findings = [...report.findings].sort((a, b) => rank[a.outcome] - rank[b.outcome]);
  const said = hiddenOnce();
  if (findings.length === 0) return null;
  return (
    <ul className={`${e.checks} ${old ? e.old : ""}`} aria-label="Checks">
      {findings.map((one) => {
        return (
          <li key={`${one.label}-${one.detail}`}>
            <Mark outcome={standingOf(one)} />
            <span className={e.what}>
              <strong>{one.label}</strong>
              <span className={e.sub}>
                <Detail one={one} say={said} />
              </span>
            </span>
          </li>
        );
      })}
    </ul>
  );
}

/** The services and the checks of the last look, in full. */
export function Services({
  report,
  old,
  actions,
}: {
  report: Report;
  old?: boolean;
  actions?: ReactNode;
}) {
  return (
    <>
      <Card title="Services" flush actions={actions}>
        {report.services?.length ? (
          <ServiceTable report={report} old={old} />
        ) : (
          <div className={e.pad}>
            <p>The report names no service.</p>
          </div>
        )}
      </Card>
      {report.findings.length > 0 ? (
        <Card title="Checks" flush>
          <CheckList report={report} old={old} />
        </Card>
      ) : null}
    </>
  );
}
