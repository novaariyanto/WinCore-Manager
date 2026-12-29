import { describe, expect, it } from "vitest";
import en from "../src/locales/en";
import id from "../src/locales/id";

const placeholders = (s: string) => (s.match(/\{\w+\}/g) ?? []).sort();

describe("locales", () => {
  it("Indonesian has exactly the English keys", () => {
    expect(Object.keys(id).sort()).toEqual(Object.keys(en).sort());
  });
  it("no empty strings", () => {
    for (const [k, v] of [...Object.entries(en), ...Object.entries(id)]) expect(v.trim().length, k).toBeGreaterThan(0);
  });
  it("placeholders match between languages", () => {
    for (const k of Object.keys(en) as (keyof typeof en)[]) expect(placeholders(id[k]), k).toEqual(placeholders(en[k]));
  });
});
