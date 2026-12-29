import { describe, expect, it } from "vitest";
import { ApiError, isTauri, refOf, toApiError } from "../src/services/api";

describe("toApiError", () => {
  it("keeps backend error payloads and normalizes the code", () => {
    const e = toApiError({ code: "PROTECTED", message: "lsass.exe is protected", win32: null });
    expect(e).toBeInstanceOf(ApiError);
    expect(e.code).toBe("protected");
    expect(e.message).toBe("lsass.exe is protected");
  });
  it("wraps plain errors without hiding the message", () => {
    const e = toApiError(new Error("boom"));
    expect(e.code).toBe("other");
    expect(e.message).toBe("boom");
    expect(toApiError("text").message).toBe("text");
  });
});

describe("refOf", () => {
  it("builds the PID + creation time + path identity used against PID reuse", () => {
    expect(refOf({ pid: 4, createTime: "133", exePath: undefined })).toEqual({ pid: 4, createTime: "133", exePath: null });
  });
});

describe("environment", () => {
  it("detects that tests are not inside Tauri", () => {
    expect(isTauri()).toBe(false);
  });
});
