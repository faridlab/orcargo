import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { local, moment, Sentence, WhyNot } from "./parts";

const at = (...when: [number, number, number, number, number]) =>
  Math.floor(new Date(...when).getTime() / 1000);

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 11, 29, 23, 30));
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("a moment on the page", () => {
  it("has 24 hours, the day only when it is not today, and the year only when it is another one", () => {
    expect(moment(at(2026, 11, 29, 23, 6))).toBe("23:06");
    expect(moment(at(2026, 11, 29, 0, 5))).toBe("00:05");
    expect(moment(at(2026, 11, 28, 23, 6))).toMatch(/28.*23:06$/);
    expect(moment(at(2026, 11, 28, 23, 6))).not.toContain("2026");
    expect(moment(at(2025, 11, 29, 23, 6))).toMatch(/2025.*23:06$/);
  });

  it("in a sentence of Orcargo is in the time of this computer, with the exact one beside it", () => {
    const seconds = at(2026, 11, 29, 16, 6);
    const written = `${new Date(seconds * 1000).toISOString().slice(0, 19).replace("T", " ")}`;
    const text = `back from 1.3 to 1.2, ${written}+00; it runs`;
    expect(local(text)).toBe("back from 1.3 to 1.2, 16:06; it runs");
    render(
      <p>
        <Sentence>{text}</Sentence>
      </p>,
    );
    expect(screen.getByText("16:06").getAttribute("title")).toBe(`${written} UTC`);
    // What is no moment stays as it came.
    for (const other of ["2026-12-29", "2026-99-99 10:00:00+00", "2026-12-29 10:00:00+0030"]) {
      expect(local(other)).toBe(other);
    }
  });
});

describe("why a service is unwell", () => {
  it("shows the reason and check, with the last lines closed at first", () => {
    const reason = "It runs, but its health check fails.";
    const lines = "shop is starting\nwaiting for the database";
    render(<WhyNot why={{ reason, check: "connection refused", lines }} />);

    expect(screen.getByText(reason)).toBeTruthy();
    expect(screen.getByText("The health check said: connection refused")).toBeTruthy();
    const details = screen.getByText("Last lines it wrote").closest("details");
    expect(details?.open).toBe(false);
    expect(details?.querySelector("pre")?.textContent).toBe(lines);
  });

  it("draws nothing for a service without a reason", () => {
    const { container } = render(<WhyNot why={undefined} />);
    expect(container.firstChild).toBeNull();
  });
});
