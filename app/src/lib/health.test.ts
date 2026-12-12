import { describe, expect, it } from "vitest";
import { exactTime, relTime, setTimeZone, stateIndex, timeZone, validTimeZone, worst } from "./health";

describe("health helpers", () => {
  it("worst status wins", () => {
    expect(worst(["pass", "at_risk"])).toBe("at_risk");
    expect(worst(["pass", "fail", "at_risk"])).toBe("fail");
    expect(worst([])).toBe("uncovered");
  });
  it("orders proposal states", () => {
    expect(stateIndex("planned")).toBeLessThan(stateIndex("accepted"));
  });
  it("formats relative time", () => {
    const now = Date.parse("2026-01-01T00:10:00Z");
    expect(relTime("2026-01-01T00:09:58Z", now)).toBe("just now");
    expect(relTime("2026-01-01T00:05:00Z", now)).toBe("5m ago");
  });
  it("shows exact times in the user's time zone", () => {
    expect(exactTime("2026-01-01T08:05:00Z", "Europe/Paris")).toBe("2026-01-01 09:05 Europe/Paris");
    expect(exactTime("2026-01-01T08:05:00Z", "America/New_York")).toBe("2026-01-01 03:05 America/New_York");
    expect(exactTime("2026-01-01T08:05:00Z", "Not/AZone")).toBe("2026-01-01 08:05 UTC");
    expect(exactTime(null)).toBe("");
    expect(validTimeZone("UTC") && !validTimeZone("Mars/Olympus")).toBe(true);
    // the inherited zone of the signed-in user is the default; an unknown one is ignored
    setTimeZone("Asia/Tokyo");
    expect(timeZone()).toBe("Asia/Tokyo");
    expect(exactTime("2026-01-01T08:05:00Z")).toBe("2026-01-01 17:05 Asia/Tokyo");
    setTimeZone("Mars/Olympus");
    expect(timeZone()).not.toBe("Mars/Olympus");
    setTimeZone(null);
  });
});
