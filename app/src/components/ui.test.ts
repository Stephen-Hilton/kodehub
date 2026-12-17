import { describe, expect, it } from "vitest";
import { DEFAULT_DELAY, effectiveDelay, placeFloating, prefsFromMe, TUTORIAL_DELAY } from "./ui";

describe("hover-help (UI improvements 1.1, 1.2, 3.3)", () => {
  it("waits 2 seconds, a quarter of a second in tutorial mode, or what the person chose", () => {
    expect(effectiveDelay({ tutorial: false, delay: null })).toBe(DEFAULT_DELAY);
    expect(effectiveDelay({ tutorial: true, delay: null })).toBe(TUTORIAL_DELAY);
    expect(effectiveDelay({ tutorial: true, delay: 5000 })).toBe(5000);
    expect(effectiveDelay({ tutorial: false, delay: 0 })).toBe(0);
    expect(effectiveDelay({ tutorial: false, delay: -1 })).toBe(-1);
  });
  it("reads the preferences from the account", () => {
    expect(prefsFromMe(null)).toEqual({ tutorial: false, delay: null });
    expect(prefsFromMe({ ui: { tutorial_mode: { value: true }, hover_help_delay: { value: 500 } } })).toEqual({ tutorial: true, delay: 500 });
  });
  it("floats below its anchor, above it when there is no room below, and stays in the window", () => {
    const view = { width: 1000, height: 800 };
    const box = { width: 300, height: 120 };
    expect(placeFloating({ left: 100, right: 120, top: 100, bottom: 116 }, box, view)).toEqual({ left: 100, top: 124, above: false });
    const low = placeFloating({ left: 100, right: 120, top: 740, bottom: 756 }, box, view);
    expect(low.above).toBe(true);
    expect(low.top + box.height).toBeLessThanOrEqual(740);
    expect(placeFloating({ left: 900, right: 920, top: 100, bottom: 116 }, box, view).left).toBe(1000 - 8 - 300);
  });
});
