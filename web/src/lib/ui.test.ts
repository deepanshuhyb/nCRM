import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

const SRC_ROOT = path.resolve(__dirname, "..");

function walkTsx(dir: string): string[] {
  const out: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) out.push(...walkTsx(full));
    else if (entry.name.endsWith(".tsx")) out.push(full);
  }
  return out;
}

describe("UI stylesheet & control invariants", () => {
  const css = fs.readFileSync(path.join(SRC_ROOT, "app", "globals.css"), "utf8");
  const tsxFiles = walkTsx(SRC_ROOT);

  it("styles .select with appearance: none and spaced right chevron padding", () => {
    const match = css.match(/\.select\s*\{[\s\S]*?\n\s*\}/);
    expect(match).not.toBeNull();
    const block = match![0];
    expect(block).toContain("appearance: none");
    expect(block).toContain("background-position: right 14px center");
    expect(block).toMatch(/padding:\s*1[0-4]px\s+(4[0-9]|3[8-9])px\s+1[0-4]px\s+14px/);
    expect(block).toContain("text-overflow: ellipsis");
    expect(block).toContain("line-height:");
    expect(css).toContain("--select-chevron");
  });

  it("styles textarea focus-visible outlines and vertical padding, and keeps sidebar scrollable", () => {
    expect(css).toMatch(/:where\([^)]*textarea[^)]*\):focus-visible/);
    expect(css).toContain("textarea.field");
    expect(css).toMatch(/\.sidebar\s*\{[\s\S]*?overflow-y:\s*auto/);
  });

  it("uses .select rather than .field on every <select> element", () => {
    const violations: string[] = [];
    for (const file of tsxFiles) {
      const text = fs.readFileSync(file, "utf8");
      const tags = text.match(/<select\b[\s\S]*?>/g) ?? [];
      for (const tag of tags) {
        if (/className="[^"]*\bfield\b[^"]*"/.test(tag) || !/className="[^"]*\bselect\b/.test(tag)) {
          violations.push(`${path.relative(SRC_ROOT, file)}: ${tag.replace(/\s+/g, " ")}`);
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("uses theme CSS variables instead of hardcoded border-black/*", () => {
    const violations: string[] = [];
    for (const file of tsxFiles) {
      const text = fs.readFileSync(file, "utf8");
      if (/border-black\//.test(text)) {
        violations.push(path.relative(SRC_ROOT, file));
      }
    }
    expect(violations).toEqual([]);
  });

  it("avoids sub-40px touch target heights on action buttons and selects", () => {
    const violations: string[] = [];
    for (const file of tsxFiles) {
      const text = fs.readFileSync(file, "utf8");
      if (/min-h-\[3[0-9]px\]|minHeight:\s*3[0-9]\b/.test(text)) {
        violations.push(path.relative(SRC_ROOT, file));
      }
    }
    expect(violations).toEqual([]);
  });

  it("places daily work before setup panels on Fees and Inbox", () => {
    const feesPage = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "fees", "page.tsx"), "utf8");
    const duesIdx = feesPage.indexOf('id="dues-title"');
    const backfillIdx = feesPage.indexOf("<BackfillMonthsCard");
    const remindersIdx = feesPage.indexOf("<FeeRemindersCard");
    const razorpayIdx = feesPage.indexOf("<RazorpaySettingsCard");
    expect(duesIdx).toBeGreaterThan(-1);
    expect(backfillIdx).toBeGreaterThan(duesIdx);
    expect(remindersIdx).toBeGreaterThan(duesIdx);
    expect(razorpayIdx).toBeGreaterThan(duesIdx);

    const inboxPage = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "inbox", "page.tsx"), "utf8");
    const convIdx = inboxPage.indexOf('aria-label="Conversations"');
    const botIdx = inboxPage.indexOf("<BotSettings");
    const walletIdx = inboxPage.indexOf("<MessageWalletCard");
    expect(convIdx).toBeGreaterThan(-1);
    expect(botIdx).toBeGreaterThan(convIdx);
    expect(walletIdx).toBeGreaterThan(convIdx);
  });

  it("includes date jump, batch enrollment, post-create guidance, and unsaved attendance guard", () => {
    const attendancePage = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "attendance", "page.tsx"), "utf8");
    const feesPage = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "fees", "page.tsx"), "utf8");
    expect(attendancePage).toContain("<DateJump");
    expect(feesPage).toContain("<DateJump");

    const classDetail = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "classes", "[id]", "page.tsx"), "utf8");
    expect(classDetail).toContain("View on weekly timetable");

    const rosterEditors = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "classes", "[id]", "roster-editors.tsx"), "utf8");
    expect(rosterEditors).toContain("Save &amp; add another");

    const markSheet = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "attendance", "[id]", "mark-sheet.tsx"), "utf8");
    expect(markSheet).toContain("beforeunload");
  });

  it("provides branch/search filters, lead tabs with undo/wa.me, and report date error messages", () => {
    const studentsPage = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "students", "page.tsx"), "utf8");
    expect(studentsPage).toContain("branchId");
    expect(studentsPage).toContain("Clear");

    const feesPage = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "fees", "page.tsx"), "utf8");
    expect(feesPage).toContain("overdue_only");
    expect(feesPage).toContain("dues_q");

    const studentFees = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "students", "[id]", "student-fees.tsx"), "utf8");
    expect(studentFees).toContain("whatsAppShareUrl");

    const leadsPage = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "leads", "page.tsx"), "utf8");
    const leadsClient = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "leads", "leads-client.tsx"), "utf8");
    expect(leadsPage).toContain("filterLeads");
    expect(leadsClient).toContain("Confirm lost");
    expect(leadsClient).toContain("whatsAppShareUrl");

    const reportsControls = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "reports", "reports-controls.tsx"), "utf8");
    expect(reportsControls).toContain("End date must be on or after");
  });

  it("mounts QuickJump safely, gives core routes loading skeletons, folds API tools, and confirms saves", () => {
    const layout = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "layout.tsx"), "utf8");
    expect(layout).toContain("<QuickJump");
    const topbarStart = layout.indexOf('className="topbar"');
    const topbarEnd = layout.indexOf("</header>", topbarStart);
    const topbarSlice = layout.slice(topbarStart, topbarEnd);
    const themeIdx = topbarSlice.indexOf("<ThemeToggle");
    const jumpIdx = topbarSlice.indexOf("<QuickJump");
    expect(themeIdx).toBeGreaterThan(-1);
    expect(jumpIdx).toBeGreaterThan(themeIdx);

    for (const seg of ["fees", "students", "classes", "attendance", "team", "branches", "reports"]) {
      expect(fs.existsSync(path.join(SRC_ROOT, "app", "(app)", seg, "loading.tsx"))).toBe(true);
    }

    const feeSettings = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "fees", "fee-settings.tsx"), "utf8");
    expect(feeSettings).toContain('role="status"');

    const studioPage = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "studio", "page.tsx"), "utf8");
    expect(studioPage).toContain("<StudioForm");

    const studioClient = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "studio", "studio-client.tsx"), "utf8");
    expect(studioClient).toContain("Developer API keys &amp; webhooks");
    expect(studioClient).toContain('role="status"');

    const leadsClient = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "leads", "leads-client.tsx"), "utf8");
    expect(leadsClient).toContain('document.getElementById("lead-name")?.focus()');

    const eventsClient = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "events", "events-client.tsx"), "utf8");
    expect(eventsClient).toContain('document.getElementById("ev-title")?.focus()');
  });

  it("portals QuickJump modal to body, widens Guardian select, unifies Receipt back-link, and highlights one report preset", () => {
    const quickJump = fs.readFileSync(path.join(SRC_ROOT, "components", "quick-jump.tsx"), "utf8");
    expect(quickJump).toContain("createPortal");

    const phase6 = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "students", "[id]", "student-phase6.tsx"), "utf8");
    expect(phase6).toContain("sm:col-span-2");
    expect(phase6).not.toContain("sm:grid-cols-3");

    const receiptPage = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "fees", "receipts", "[id]", "page.tsx"), "utf8");
    expect(receiptPage).toContain('className="back-link self-start"');

    const reportsControls = fs.readFileSync(path.join(SRC_ROOT, "app", "(app)", "reports", "reports-controls.tsx"), "utf8");
    expect(reportsControls).toContain("const activePreset = presets.find(");
  });

  it("isolates mobile .bottom-nav above page view-transitions without root cross-fade", () => {
    expect(css).toMatch(/\.bottom-nav\s*\{[\s\S]*?view-transition-name:\s*bottom-nav/);
    expect(css).toMatch(/\.bottom-nav\s+a\s*\{[\s\S]*?-webkit-tap-highlight-color:\s*transparent/);
    expect(css).toMatch(/::view-transition[\s\S]*?pointer-events:\s*none/);
    expect(css).toMatch(/::view-transition-old\(root\)\s*\{[\s\S]*?display:\s*none/);
    expect(css).toMatch(/::view-transition-new\(root\)\s*\{[\s\S]*?animation:\s*none/);
    expect(css).toMatch(/::view-transition-group\(bottom-nav\)\s*\{[\s\S]*?z-index:\s*20/);
    expect(css).toMatch(/::view-transition-old\(bottom-nav\)\s*\{[\s\S]*?display:\s*none/);
    expect(css).toMatch(/::view-transition-new\(bottom-nav\)\s*\{[\s\S]*?animation:\s*none/);
  });
});
