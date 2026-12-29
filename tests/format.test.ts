import { describe, expect, it } from "vitest";
import { compareValues, cpuListToMask, formatBytes, formatDuration, formatPct, formatRate, maskToCpuList, pct } from "../src/utils/format";

describe("formatBytes", () => {
  it("formats units", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(1023)).toBe("1023 B");
    expect(formatBytes(1024)).toBe("1.0 KB");
    expect(formatBytes(1536 * 1024)).toBe("1.5 MB");
    expect(formatBytes(8 * 1024 ** 3)).toBe("8.0 GB");
    expect(formatBytes(-2048)).toBe("-2.0 KB");
  });
  it("never invents a value for missing data", () => {
    expect(formatBytes(null)).toBe("N/A");
    expect(formatBytes(undefined)).toBe("N/A");
    expect(formatBytes(Number.NaN)).toBe("N/A");
    expect(formatRate(null)).toBe("N/A");
    expect(formatPct(undefined)).toBe("N/A");
  });
});

describe("formatDuration", () => {
  it("formats", () => {
    expect(formatDuration(5)).toBe("5s");
    expect(formatDuration(65)).toBe("1m 5s");
    expect(formatDuration(3700)).toBe("1h 1m");
    expect(formatDuration(90000)).toBe("1d 1h");
    expect(formatDuration(-1)).toBe("N/A");
  });
});

describe("pct", () => {
  it("clamps and handles zero totals", () => {
    expect(pct(50, 100)).toBe(50);
    expect(pct(150, 100)).toBe(100);
    expect(pct(5, 0)).toBe(0);
  });
});

describe("affinity masks", () => {
  it("parses cpu lists", () => {
    expect(cpuListToMask("0,1", 8)).toBe("3");
    expect(cpuListToMask("0-3", 8)).toBe("15");
    expect(cpuListToMask("2, 4-5", 8)).toBe(String(4 + 16 + 32));
  });
  it("rejects invalid input", () => {
    expect(cpuListToMask("", 8)).toBeNull();
    expect(cpuListToMask("8", 8)).toBeNull();
    expect(cpuListToMask("3-1", 8)).toBeNull();
    expect(cpuListToMask("a", 8)).toBeNull();
  });
  it("round-trips", () => {
    expect(maskToCpuList(0b1011)).toEqual([0, 1, 3]);
    expect(maskToCpuList(null)).toEqual([]);
  });
});

describe("compareValues", () => {
  it("sorts nulls last and numbers numerically", () => {
    const v = [3, null, 1, 10].sort(compareValues);
    expect(v).toEqual([1, 3, 10, null]);
    expect(["b10", "b2"].sort(compareValues)).toEqual(["b2", "b10"]);
  });
});
