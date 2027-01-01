import { Callout } from "@/components/page/Callout";
import s from "../page.module.css";
import { Button, Mark, Sentence, When, WhyNot, Window } from "../parts";
import { type Report, servicesForCard, standing, standingOf } from "../report";
import { type Look, useLook } from "../useLook";
import { CopyCommand, shellArgument } from "./Commands";

export function RemoteCheckWindow({
  environment,
  address,
  ask,
  onClose,
}: {
  environment: string;
  address: string;
  ask: () => Promise<Report | null>;
  onClose: () => void;
}) {
  const look = useLook(ask, null);
  return (
    <ReportWindow
      kind="check"
      environment={environment}
      address={address}
      seen={look.seen}
      problem={look.problem}
      looking={look.looking}
      again={look.again}
      onClose={onClose}
    />
  );
}

export function ReportWindow({
  kind,
  environment,
  address,
  seen,
  problem,
  looking = false,
  again,
  onClose,
}: {
  kind: "status" | "check";
  environment: string;
  address: string;
  seen: Look<Report | null>["seen"];
  problem?: string | null;
  looking?: boolean;
  again?: () => void;
  onClose: () => void;
}) {
  const report = seen?.value;
  return (
    <Window
      title={kind === "check" ? "Deployment readiness" : "Service status report"}
      wide
      onClose={onClose}
    >
      <div className={s.reportContext}>
        <strong>{environment}</strong>
        <code>{address}</code>
        {seen && !problem ? (
          <span>
            Checked at <When at={seen.at.getTime() / 1000} />
          </span>
        ) : null}
      </div>
      <CopyCommand command={`orcargo ${kind} -e ${shellArgument(environment)}`} />
      <p className={s.quiet}>Run this command from the deployment folder on {address}.</p>
      {kind === "check" ? (
        <p className={s.quiet}>
          This checks the files currently on the server. Orcargo checks the selected release during
          deployment.
        </p>
      ) : null}
      {problem ? (
        <Callout
          title="Could not read the report"
          tone="bad"
          action={again ? <Button onClick={again}>Retry</Button> : undefined}
        >
          {problem}
        </Callout>
      ) : looking ? (
        <p role="status">Reading the report from the server…</p>
      ) : seen && report === null ? (
        <Callout title="Deployment files not found" tone="warn">
          First deployments run the readiness checks after the release files reach the server.
        </Callout>
      ) : report ? (
        <>
          <div className={s.reportContext}>
            <Mark
              outcome={
                report.findings.length || report.services?.length ? standing(report) : "unknown"
              }
            />
            {again ? <Button onClick={again}>Refresh</Button> : null}
          </div>
          {report.services?.length ? (
            <section aria-label="Services" className={s.reportSection}>
              <h3>Services</h3>
              <ul>
                {servicesForCard(report.services).map((service) => (
                  <li key={service.container || service.service}>
                    <strong>{service.service}</strong>
                    <Mark outcome={standingOf(service)} />
                    <span>
                      {[
                        service.container,
                        service.version,
                        service.state,
                        service.health,
                        service.since,
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    </span>
                    {service.ports?.length ? (
                      <span>Host ports {service.ports.join(", ")}</span>
                    ) : null}
                    <WhyNot why={service.why} />
                  </li>
                ))}
              </ul>
            </section>
          ) : null}
          {report.findings.length ? (
            <section aria-label="Checks" className={s.reportSection}>
              <h3>Checks</h3>
              <ul>
                {report.findings.map((finding) => (
                  <li key={`${finding.label}-${finding.detail}`}>
                    <strong>{finding.label}</strong>
                    <Mark outcome={standingOf(finding)} />
                    <span>
                      <Sentence>{finding.detail}</Sentence>
                    </span>
                  </li>
                ))}
              </ul>
            </section>
          ) : null}
          {!report.services?.length && !report.findings.length ? <p>Nothing was checked.</p> : null}
        </>
      ) : null}
    </Window>
  );
}
