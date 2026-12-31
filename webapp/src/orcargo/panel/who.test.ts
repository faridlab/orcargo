import { expect, it } from "vitest";
import { byWhom, who } from "./who";

it("names the deploy key and not the user of the system it came in as", () => {
  expect(who({ kind: "schedule" })).toBe("The schedule");
  expect(who({ kind: "commit" })).toBe("A new commit");
  expect(who({ kind: "terminal", user: "deploy" })).toBe("deploy, in a terminal");
  expect(who({ kind: "terminal", user: "deploy", key: "ci" })).toBe("The deploy key “ci”");
});

it("starts with a small letter inside a sentence, but not the name of a person", () => {
  expect(byWhom({ kind: "schedule" })).toBe("the schedule");
  expect(byWhom({ kind: "terminal", user: "deploy", key: "ci" })).toBe("the deploy key “ci”");
  expect(byWhom({ kind: "person", id: 1, name: "The Ann" })).toBe("The Ann");
  expect(byWhom({ kind: "terminal", user: "Ann" })).toBe("Ann, in a terminal");
});
