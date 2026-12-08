import { describe, expect, it } from "vitest";

import { apiTarget, FORWARDED_REQUEST_HEADERS, pickHeaders, RETURNED_RESPONSE_HEADERS } from "./bff";
import { buildCsp, newNonce } from "./csp";
import { isPublicPath } from "./public-routes";
import { safeNextPath } from "./safe-redirect";

const API = "http://127.0.0.1:8080";

describe("safeNextPath", () => {
  it("keeps paths on this site", () => {
    expect(safeNextPath("/branches")).toBe("/branches");
    expect(safeNextPath("/branches?tab=all#x")).toBe("/branches?tab=all#x");
    expect(safeNextPath("/")).toBe("/");
  });

  it.each([
    "https://evil.example",
    "//evil.example",
    "/\\evil.example",
    "\\\\evil.example",
    "javascript:alert(1)",
    "/%0d%0aSet-Cookie:x",
    "/\u0000evil",
    "evil.example",
    "",
    null,
    undefined,
  ])("sends %s home instead", (input) => {
    const out = safeNextPath(input as string | null | undefined);
    expect(out.startsWith("/")).toBe(true);
    expect(out.startsWith("//")).toBe(false);
    expect(new URL(out, "https://app.example").origin).toBe("https://app.example");
  });

  it("never redirects into the API proxy", () => {
    expect(safeNextPath("/api/auth/sign-out")).toBe("/");
  });
});

describe("isPublicPath", () => {
  it("allows legal, auth, and studio inquiry routes without a session", () => {
    for (const path of ["/sign-in", "/sign-up", "/privacy", "/terms", "/refunds", "/inquire/rhythm-house"]) {
      expect(isPublicPath(path)).toBe(true);
    }
  });

  it("requires a session for app routes and ambiguous prefixes", () => {
    for (const path of ["/", "/students", "/leads", "/studio", "/inquire", "/inquire/", "/privacy-extra"]) {
      expect(isPublicPath(path)).toBe(false);
    }
  });
});

describe("apiTarget", () => {
  it("maps allowed paths onto the API origin", () => {
    expect(apiTarget(API, ["auth", "me"], "")?.toString()).toBe(`${API}/auth/me`);
    expect(apiTarget(API, ["branches"], "?active=true")?.toString()).toBe(`${API}/branches?active=true`);
    expect(apiTarget(API, ["students", "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc", "contacts"], "")?.pathname).toBe(
      "/students/0b8f3e1c-1f2a-4c3d-9e8f-123456789abc/contacts",
    );
    expect(apiTarget(API, ["students", "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc", "credits", "take-back"], "")?.pathname).toBe(
      "/students/0b8f3e1c-1f2a-4c3d-9e8f-123456789abc/credits/take-back",
    );
    for (const top of ["batches", "billing", "bookings", "breaks", "calls", "contacts", "events", "integrations", "leads", "onboarding", "plans", "rooms", "enrollments", "studio"]) {
      expect(apiTarget(API, [top], "")?.pathname).toBe(`/${top}`);
    }
    expect(apiTarget(API, ["calls", "dial"], "")?.pathname).toBe("/calls/dial");
    expect(apiTarget(API, ["calls", "ringing"], "")?.pathname).toBe("/calls/ringing");
    expect(apiTarget(API, ["calls", "campaigns"], "")?.pathname).toBe("/calls/campaigns");
    expect(apiTarget(API, ["studio", "telephony"], "")?.pathname).toBe("/studio/telephony");
    expect(apiTarget(API, ["onboarding", "whatsapp", "auth-url"], "?redirect_uri=https://app.ncrm.test/studio")?.pathname).toBe(
      "/onboarding/whatsapp/auth-url",
    );
    expect(apiTarget(API, ["students", "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc", "consent"], "")?.pathname).toBe(
      "/students/0b8f3e1c-1f2a-4c3d-9e8f-123456789abc/consent",
    );
    expect(apiTarget(API, ["students", "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc", "progress"], "")?.pathname).toBe(
      "/students/0b8f3e1c-1f2a-4c3d-9e8f-123456789abc/progress",
    );
    expect(apiTarget(API, ["erasure-jobs"], "")).toBeNull();
    expect(apiTarget(API, ["v1", "students"], "")).toBeNull();
    expect(apiTarget(API, ["webhooks", "leads"], "")).toBeNull();
    expect(apiTarget(API, ["public", "leads", "mudra-studio"], "")?.pathname).toBe(
      "/public/leads/mudra-studio",
    );
    expect(apiTarget(API, ["public"], "")).toBeNull();
    expect(apiTarget(API, ["public", "leads"], "")).toBeNull();
    expect(apiTarget(API, ["public", "other", "x"], "")).toBeNull();
    expect(apiTarget(API, ["contacts", "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc", "merge"], "")?.pathname).toBe(
      "/contacts/0b8f3e1c-1f2a-4c3d-9e8f-123456789abc/merge",
    );
    expect(apiTarget(API, ["leads", "export"], "?format=xlsx")?.toString()).toBe(`${API}/leads/export?format=xlsx`);
    expect(apiTarget(API, ["leads", "import", "preview"], "")?.pathname).toBe("/leads/import/preview");
    expect(apiTarget(API, ["leads", "import", "template"], "?format=csv")?.toString()).toBe(
      `${API}/leads/import/template?format=csv`,
    );
  });

  it("reaches attendance, and nothing that only looks like it", () => {
    const id = "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc";
    expect(apiTarget(API, ["sessions"], "?date=2026-11-23")?.toString()).toBe(`${API}/sessions?date=2026-11-23`);
    expect(apiTarget(API, ["sessions", id, "attendance"], "")?.pathname).toBe(`/sessions/${id}/attendance`);
    expect(apiTarget(API, ["sessions", id, "drop-ins", id], "")?.pathname).toBe(`/sessions/${id}/drop-ins/${id}`);
    expect(apiTarget(API, ["attendance", "alerts"], "")?.pathname).toBe("/attendance/alerts");
    expect(apiTarget(API, ["session"], "")).toBeNull();
    expect(apiTarget(API, ["sessions-admin"], "")).toBeNull();
  });

  it("reaches fees", () => {
    const id = "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc";
    expect(apiTarget(API, ["fees", "dues"], "?branch_id=" + id)?.toString()).toBe(`${API}/fees/dues?branch_id=${id}`);
    expect(apiTarget(API, ["fees", "backfill"], "")?.pathname).toBe("/fees/backfill");
    expect(apiTarget(API, ["fees", "razorpay"], "")?.pathname).toBe("/fees/razorpay");
    expect(apiTarget(API, ["fees", "reminders"], "")?.pathname).toBe("/fees/reminders");
    expect(apiTarget(API, ["payments", id, "void"], "")?.pathname).toBe(`/payments/${id}/void`);
    expect(apiTarget(API, ["payments", id, "whatsapp"], "")?.pathname).toBe(`/payments/${id}/whatsapp`);
    expect(apiTarget(API, ["charges", id, "void"], "")?.pathname).toBe(`/charges/${id}/void`);
    expect(apiTarget(API, ["charges", id, "waive"], "")?.pathname).toBe(`/charges/${id}/waive`);
    expect(apiTarget(API, ["students", id, "payments"], "")?.pathname).toBe(`/students/${id}/payments`);
    expect(apiTarget(API, ["students", id, "payment-links"], "")?.pathname).toBe(`/students/${id}/payment-links`);
    expect(apiTarget(API, ["messaging", "wallet", "top-up"], "")?.pathname).toBe("/messaging/wallet/top-up");
    expect(apiTarget(API, ["messaging", "wallet", "checkout"], "")?.pathname).toBe("/messaging/wallet/checkout");
    expect(apiTarget(API, ["billing", "checkout"], "")?.pathname).toBe("/billing/checkout");
    expect(apiTarget(API, ["billing", "invoices", id], "")?.pathname).toBe(`/billing/invoices/${id}`);
    expect(apiTarget(API, ["fee"], "")).toBeNull();
    expect(apiTarget(API, ["payouts"], "")).toBeNull();
  });

  it("reaches reports", () => {
    const id = "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc";
    expect(apiTarget(API, ["reports", "attendance"], "?days=28")?.toString()).toBe(`${API}/reports/attendance?days=28`);
    expect(apiTarget(API, ["reports", "range"], "?from=2026-11-01&to=2026-11-27")?.pathname).toBe("/reports/range");
    expect(apiTarget(API, ["reports", "export"], "?kind=attendance&from=2026-11-01&to=2026-11-27")?.pathname).toBe(
      "/reports/export",
    );
    expect(apiTarget(API, ["reports", "morning-summary"], "")?.pathname).toBe("/reports/morning-summary");
    expect(apiTarget(API, ["batches", id, "history"], "")?.pathname).toBe(`/batches/${id}/history`);
    expect(apiTarget(API, ["report"], "")).toBeNull();
  });

  it("reaches inbox and messaging", () => {
    const id = "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc";
    expect(apiTarget(API, ["inbox", "start"], "")?.pathname).toBe("/inbox/start");
    expect(apiTarget(API, ["inbox", id, "template"], "")?.pathname).toBe(`/inbox/${id}/template`);
    expect(apiTarget(API, ["inbox", id, "link-contact"], "")?.pathname).toBe(`/inbox/${id}/link-contact`);
    expect(apiTarget(API, ["inbox", "media", id], "")?.pathname).toBe(`/inbox/media/${id}`);
    expect(apiTarget(API, ["messaging", "ai"], "")?.pathname).toBe("/messaging/ai");
    expect(apiTarget(API, ["messaging", "templates", id], "")?.pathname).toBe(`/messaging/templates/${id}`);
  });

  it.each([
    [[]],
    [["healthz"]],
    [["admin"]],
    [["..", "admin"]],
    [["auth", ".."]],
    [["auth", "%2e%2e"]],
    [["auth", "a/b"]],
    [["auth", "@evil.example"]],
    [["auth", "me:80"]],
    [["auth", "x\\y"]],
    [["auth", ""]],
  ])("refuses %j", (segments) => {
    expect(apiTarget(API, segments as string[], "")).toBeNull();
  });

  it("always stays on the API origin", () => {
    const t = apiTarget(API, ["branches"], "?next=//evil.example");
    expect(t?.origin).toBe(API);
  });
});

describe("pickHeaders", () => {
  it("drops everything not on the list", () => {
    const incoming = new Headers({
      cookie: "__Host-ncrm_session=abc",
      "content-type": "application/json",
      host: "evil.example",
      "x-forwarded-for": "1.2.3.4",
      authorization: "Bearer stolen",
      "x-real-ip": "203.0.113.9",
    });
    const out = pickHeaders(incoming, FORWARDED_REQUEST_HEADERS);
    expect(out.get("cookie")).toBe("__Host-ncrm_session=abc");
    expect(out.get("content-type")).toBe("application/json");
    expect(out.get("host")).toBeNull();
    expect(out.get("x-forwarded-for")).toBeNull();
    expect(out.get("authorization")).toBeNull();
    expect(out.get("x-real-ip")).toBe("203.0.113.9");

    const resHeaders = new Headers({
      "content-type": "application/pdf",
      "content-disposition": "attachment; filename=\"fee.pdf\"",
      "set-cookie": "ignored-by-pickHeaders",
      "x-internal": "secret",
    });
    const outRes = pickHeaders(resHeaders, RETURNED_RESPONSE_HEADERS);
    expect(outRes.get("content-type")).toBe("application/pdf");
    expect(outRes.get("content-disposition")).toBe("attachment; filename=\"fee.pdf\"");
    expect(outRes.get("x-internal")).toBeNull();
  });
});

describe("buildCsp", () => {
  it("only runs scripts with the nonce in production", () => {
    const csp = buildCsp("abc123", false);
    expect(csp).toContain("script-src 'self' 'nonce-abc123' 'strict-dynamic'");
    expect(csp).not.toContain("unsafe-eval");
    expect(csp).not.toMatch(/script-src[^;]*'unsafe-inline'/);
    expect(csp).toContain("frame-ancestors 'none'");
    expect(csp).toContain("object-src 'none'");
    expect(csp).toContain("base-uri 'self'");
    expect(csp).toContain("form-action 'self'");
    expect(csp).toContain("connect-src 'self'");
  });

  it("allows eval only in development", () => {
    expect(buildCsp("n", true)).toContain("'unsafe-eval'");
  });

  it("makes a new unpredictable nonce every time", () => {
    const seen = new Set(Array.from({ length: 200 }, () => newNonce()));
    expect(seen.size).toBe(200);
    for (const n of seen) expect(atob(n)).toHaveLength(16);
  });
});

describe("format helpers", async () => {
  const { ageFrom, formatDate, formatPhone } = await import("./format");
  it("formats Indian numbers and leaves others alone", () => {
    expect(formatPhone("+919811122233")).toBe("+91 98111 22233");
    expect(formatPhone("+14155552671")).toBe("+14155552671");
  });
  it("works out age on and around birthdays", () => {
    const today = new Date(2026, 10, 23);
    expect(ageFrom("2015-11-23", today)).toBe(11);
    expect(ageFrom("2015-11-24", today)).toBe(10);
    expect(ageFrom("2030-01-01", today)).toBeNull();
    expect(ageFrom("garbage", today)).toBeNull();
  });
  it("formats dates without time zones getting involved", () => {
    expect(formatDate("2026-11-03")).toBe("3 Nov 2026");
  });
});

describe("class and money helpers", async () => {
  const { addDays, formatRupees, isoWeekday, parseRupees, scheduleSummary } = await import("./format");
  it("formats rupees the Indian way", () => {
    expect(formatRupees(12450000)).toBe("₹1,24,500");
    expect(formatRupees(99950)).toBe("₹999.50");
    expect(formatRupees(0)).toBe("₹0");
  });
  it("reads prices people type, and refuses what isn't one", () => {
    expect(parseRupees("1,500")).toBe(150000);
    expect(parseRupees("₹ 999.5")).toBe(99950);
    expect(parseRupees("0")).toBe(0);
    expect(parseRupees("-5")).toBeNull();
    expect(parseRupees("12.345")).toBeNull();
    expect(parseRupees("abc")).toBeNull();
    expect(parseRupees("")).toBeNull();
  });
  it("groups days that share a time", () => {
    expect(
      scheduleSummary([
        { weekday: 1, starts_at: "18:00", ends_at: "19:00" },
        { weekday: 3, starts_at: "18:00", ends_at: "19:00" },
        { weekday: 6, starts_at: "10:00", ends_at: "11:30" },
      ]),
    ).toBe("Mon, Wed 18:00–19:00 · Sat 10:00–11:30");
  });
  it("knows weekdays and adds days without time zones", () => {
    expect(isoWeekday("2026-11-23")).toBe(1);
    expect(isoWeekday("2026-11-29")).toBe(7);
    expect(addDays("2026-12-31", 1)).toBe("2027-01-01");
  });
});

describe("upload limits at the gateway", async () => {
  const { maxBodyBytes, readCapped, MAX_BODY_BYTES, MAX_UPLOAD_BYTES } = await import("./bff");
  const stream = (sizes: number[]) =>
    new ReadableStream<Uint8Array>({
      start(c) {
        for (const n of sizes) c.enqueue(new Uint8Array(n));
        c.close();
      },
    });
  it("gives only the import paths more room", () => {
    expect(maxBodyBytes(["students", "import"])).toBe(MAX_UPLOAD_BYTES);
    expect(maxBodyBytes(["students", "import", "preview"])).toBe(MAX_UPLOAD_BYTES);
    expect(maxBodyBytes(["leads", "import"])).toBe(MAX_UPLOAD_BYTES);
    expect(maxBodyBytes(["leads", "import", "preview"])).toBe(MAX_UPLOAD_BYTES);
    expect(maxBodyBytes(["inbox", "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc", "media"])).toBe(MAX_UPLOAD_BYTES);
    expect(maxBodyBytes(["inbox", "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc", "reply"])).toBe(MAX_BODY_BYTES);
    expect(maxBodyBytes(["leads"])).toBe(MAX_BODY_BYTES);
    expect(maxBodyBytes(["students"])).toBe(MAX_BODY_BYTES);
    expect(maxBodyBytes(["students", "0b8f3e1c-1f2a-4c3d-9e8f-123456789abc"])).toBe(MAX_BODY_BYTES);
  });
  it("counts the bytes that arrive instead of trusting the header", async () => {
    expect((await readCapped(stream([10, 20]), 30))?.byteLength).toBe(30);
    expect(await readCapped(stream([10, 20, 1]), 30)).toBeNull();
    expect((await readCapped(null, 30))?.byteLength).toBe(0);
  });
});

describe("account and password auth routes", async () => {
  const { isPublicPath } = await import("./public-routes");
  const { apiTarget } = await import("./bff");

  it("allows unauthenticated access to password recovery and verification screens", () => {
    expect(isPublicPath("/forgot-password")).toBe(true);
    expect(isPublicPath("/reset-password")).toBe(true);
    expect(isPublicPath("/verify-email")).toBe(true);
    expect(isPublicPath("/auth/google/callback")).toBe(true);
    expect(isPublicPath("/more")).toBe(false);
    expect(isPublicPath("/team")).toBe(false);
  });

  it("maps account and password auth endpoints cleanly through the BFF", () => {
    const origin = "http://127.0.0.1:8080";
    expect(apiTarget(origin, ["auth", "login"], "")?.toString()).toBe(`${origin}/auth/login`);
    expect(apiTarget(origin, ["auth", "google", "status"], "")?.toString()).toBe(
      `${origin}/auth/google/status`,
    );
    expect(apiTarget(origin, ["auth", "google", "start"], "")?.toString()).toBe(
      `${origin}/auth/google/start`,
    );
    expect(apiTarget(origin, ["auth", "google", "exchange"], "")?.toString()).toBe(
      `${origin}/auth/google/exchange`,
    );
    expect(apiTarget(origin, ["auth", "google", "ticket"], "?token=abc")?.toString()).toBe(
      `${origin}/auth/google/ticket?token=abc`,
    );
    expect(apiTarget(origin, ["auth", "password", "forgot"], "")?.toString()).toBe(
      `${origin}/auth/password/forgot`,
    );
    expect(apiTarget(origin, ["auth", "password", "reset"], "")?.toString()).toBe(
      `${origin}/auth/password/reset`,
    );
    expect(apiTarget(origin, ["auth", "password", "change"], "")?.toString()).toBe(
      `${origin}/auth/password/change`,
    );
    expect(apiTarget(origin, ["auth", "email", "send-verification"], "")?.toString()).toBe(
      `${origin}/auth/email/send-verification`,
    );
    expect(apiTarget(origin, ["auth", "email", "verify"], "")?.toString()).toBe(
      `${origin}/auth/email/verify`,
    );
  });

  it("validates email and password rules consistently on the client", async () => {
    const { isValidEmailInput, normalizeTimezoneInput, validatePasswordInput } = await import(
      "./auth-validation"
    );
    expect(isValidEmailInput("owner@studio.com")).toBe(true);
    expect(isValidEmailInput("  USER+tag@EXAMPLE.in  ")).toBe(true);
    expect(isValidEmailInput("not-an-email")).toBe(false);
    expect(isValidEmailInput("@studio.com")).toBe(false);
    expect(validatePasswordInput("short")).toBe("Password must be at least 8 characters.");
    expect(validatePasswordInput("a".repeat(129))).toBe("Password must be 128 characters or fewer.");
    expect(validatePasswordInput("correcthorse99")).toBeNull();
    expect(normalizeTimezoneInput("Asia/Calcutta")).toBe("Asia/Kolkata");
    expect(normalizeTimezoneInput("Europe/Kiev")).toBe("Europe/Kyiv");
    expect(normalizeTimezoneInput("")).toBe("Asia/Kolkata");
  });
});
