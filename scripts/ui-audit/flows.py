"""Walk the main jobs on a phone-sized screen as the demo manager and say which steps work:
add a student (the empty form must complain first), put them in a class, take a
payment and open the receipt, switch profile tabs, mark a class, add a class,
search, add a room, open a team editor, answer a parent in the WhatsApp inbox,
switch the bot off and on, switch theme, sign out.

usage:  python3 scripts/ui-audit/flows.py

It ADDS a test student, a class, a room and a payment to the demo studio every
time it runs. See common.py for what it needs.
"""
import re, time
from playwright.sync_api import sync_playwright, expect
from common import URL as B, OUT, MANAGER, allow_more_codes, database_url, sign_in

allow_more_codes()
results = []
def step(name, fn):
    try:
        out = fn(); results.append(("ok", name, out or "")); print("ok  ", name, "|", out or "")
    except Exception as e:
        results.append(("FAIL", name, str(e).split("\n")[0][:200])); print("FAIL", name, "|", str(e).split("\n")[0][:200])
        try: pg.screenshot(path=str(OUT / f"flow_FAIL_{len(results)}.png"), full_page=True)
        except Exception: pass
with sync_playwright() as p:
    b = p.chromium.launch()
    ctx = b.new_context(viewport={"width": 390, "height": 844}, has_touch=True)
    pg = sign_in(ctx, MANAGER)
    errs = []
    pg.on("console", lambda m: errs.append(m.text[:200]) if m.type == "error" else None)
    pg.on("pageerror", lambda e: errs.append("PAGEERROR " + str(e)[:200]))
    shot = lambda n: pg.screenshot(path=str(OUT / f"flow_{n}.png"), full_page=True)
    name = f"Test Student {int(time.time()) % 100000}"

    def add_student():
        pg.goto(B + "/students", wait_until="networkidle")
        pg.get_by_role("link", name="Add student").click(); pg.wait_for_url(re.compile("/students/new"))
        pg.get_by_role("button", name="Add student").click(); pg.wait_for_timeout(400); shot("student_errors")
        pg.get_by_label("Full name").fill(name)
        pg.get_by_label("Contact name").fill("Test Parent")
        pg.get_by_label("WhatsApp number").fill("98111 " + str(int(time.time()) % 100000).zfill(5))
        pg.get_by_role("button", name="Add student").click()
        pg.wait_for_url(re.compile(r"/students/[0-9a-f-]{36}"), timeout=20000)
        return pg.locator("h1").inner_text()
    step("add a student (empty form shows errors, then saves)", add_student)
    profile = pg.url.split("#")[0]

    def join_class():
        pg.get_by_role("button", name="Put in a class").click(); pg.wait_for_timeout(300); shot("put_in_class")
        pg.get_by_label("Class", exact=True).select_option(index=1)
        pay = pg.get_by_label("How they pay")
        opts = pay.locator("option").all_inner_texts(); pay.select_option(index=1 if len(opts) > 1 else 0)
        pg.get_by_role("button", name="Add to class").click()
        pg.get_by_role("button", name=re.compile("^Take .* out of the class")).first.wait_for(timeout=15000)
        return f"paying: {opts[1 if len(opts) > 1 else 0]}"
    step("put them in a class", join_class)

    def pay():
        pg.get_by_role("tab", name=re.compile("Fees")).click(); pg.wait_for_timeout(500); shot("fees_tab")
        btn = pg.get_by_role("button", name=re.compile("^Record"))
        if not btn.count():
            pg.locator("summary", has_text=re.compile("payment", re.I)).first.click(); pg.wait_for_timeout(300)
        amount = pg.get_by_label(re.compile("Amount received"))
        if not amount.input_value(): amount.fill("500")
        pg.get_by_role("button", name=re.compile("^Record")).click()
        link = pg.get_by_role("link", name=re.compile("^Receipt")).first; link.wait_for(timeout=15000)
        assert pg.get_by_role("tab", selected=True).inner_text().strip().startswith("Fees"), "left the Fees tab after saving"
        link.click(); pg.wait_for_url(re.compile("/fees/receipts/")); shot("receipt")
        return pg.locator(".receipt").inner_text().replace("\n", " ")[:90]
    step("take a payment and open the receipt", pay)

    def tabs():
        pg.goto(profile + "#details", wait_until="networkidle"); pg.wait_for_timeout(400); shot("details_tab")
        sel = pg.get_by_role("tab", selected=True).inner_text()
        pg.get_by_role("button", name="Rename").first.click()
        pg.get_by_label("Contact name").first.fill("Test Parent Updated")
        pg.get_by_role("button", name="Save").first.click()
        expect(pg.get_by_text("Test Parent Updated").first).to_be_visible(timeout=15000)
        assert pg.get_by_role("tab", selected=True).inner_text().strip().startswith("Details"), "left the Details tab after renaming contact"
        pg.get_by_role("tab", name=re.compile("Attendance")).click(); pg.wait_for_timeout(300); shot("attendance_tab")
        return f"deep link opened: {sel.strip()} | renamed contact"
    step("profile tabs, contact rename, and deep link", tabs)

    def mark():
        pg.goto(B + "/attendance", wait_until="networkidle")
        pg.locator(".day-strip a, a[href^='/attendance/']").last.click()
        pg.wait_for_url(re.compile("/attendance/[0-9a-f-]{36}"))
        everyone = pg.get_by_role("button", name="Everyone's here")
        if not everyone.count(): return "already marked on an earlier run; skipped"
        everyone.click()
        pg.get_by_role("group", name=re.compile("^Mark ")).nth(1).get_by_role("button", name="Absent").click()
        pg.wait_for_timeout(200); shot("marking")
        pg.get_by_role("button", name="Save attendance").click()
        expect(pg.get_by_text("Saved.")).to_be_visible(timeout=15000)
        pg.get_by_role("button", name="Teacher was here").click(); pg.wait_for_timeout(1200)
        pressed = pg.get_by_role("button", name="Teacher was here").get_attribute("aria-pressed")
        shot("marked")
        return pg.locator("#roster-title").inner_text() + f" | teacher pressed={pressed}"
    step("mark a class and the teacher", mark)

    def new_class():
        pg.goto(B + "/classes/new", wait_until="networkidle")
        pg.get_by_label("Name", exact=True).fill(f"Test Class {int(time.time()) % 1000}")
        pg.get_by_label("Branch", exact=True).select_option(index=1); pg.wait_for_timeout(300)
        # No room: a room can't hold two classes at once, and this script runs more than once.
        pg.locator("label.day-toggle", has_text="Sat").click()
        pg.wait_for_timeout(200); shot("new_class")
        pg.get_by_role("button", name="Add class").click()
        pg.wait_for_url(re.compile(r"/classes/[0-9a-f-]{36}"), timeout=20000)
        return pg.locator("h1").inner_text().replace("\n", " ")
    step("add a class", new_class)

    def search():
        pg.goto(B + "/students", wait_until="networkidle")
        pg.get_by_placeholder("Name or phone number").fill("Test Student"); pg.get_by_role("button", name="Search").click()
        pg.wait_for_url(re.compile("q=")); pg.wait_for_timeout(500); shot("search")
        return pg.locator("main").get_by_text(re.compile(r"\d+ (student|match)")).first.inner_text()
    step("search students", search)

    def room():
        pg.goto(B + "/branches", wait_until="networkidle")
        pg.locator("summary", has_text="Add a room").first.click(); pg.wait_for_timeout(300); shot("add_room")
        pg.get_by_label("Room name").first.fill(f"Room {int(time.time()) % 1000}")
        pg.get_by_role("button", name="Add room").first.click(); pg.wait_for_timeout(1500)
        return "added" if pg.get_by_text(re.compile(r"^Room \d+$")).count() else "not shown"
    step("add a room", room)

    def team():
        pg.goto(B + "/team", wait_until="networkidle")
        pg.locator("summary").first.click(); pg.wait_for_timeout(300); shot("team_edit")
        return f"{pg.locator('summary').count()} editable people"
    step("open a team member's editor", team)

    def inbox():
        # A parent writes (through the same code the webhook uses), the bot
        # doesn't understand, and the manager answers from the inbox.
        import subprocess, pathlib
        root = pathlib.Path(__file__).resolve().parents[2]
        said = f"Is the studio open on the 26th? ({int(time.time()) % 100000})"
        done = subprocess.run([str(root / "target/debug/ncrm-admin"), "whatsapp", "say", "rhythm-house", "60001 00003", said],
                              capture_output=True, text=True, env={**__import__("os").environ, "DATABASE_URL": database_url()})
        assert done.returncode == 0, done.stderr[-200:]
        pg.goto(B + "/inbox", wait_until="networkidle")
        row = pg.locator("a.row", has_text="Needs you").first
        row.click(); pg.wait_for_url(re.compile(r"/inbox/[0-9a-f-]{36}"))
        expect(pg.get_by_text(said)).to_be_visible(timeout=10000)
        pg.get_by_label(re.compile("^Reply to")).fill("Yes, we're open as usual.")
        pg.get_by_role("button", name="Send on WhatsApp").click()
        expect(pg.locator(".bubble[data-from='us']", has_text="Yes, we're open as usual.").last).to_be_visible(timeout=15000)
        pg.wait_for_timeout(1500); pg.reload(wait_until="networkidle"); shot("inbox_thread")
        status = pg.locator(".bubble[data-from='us'] .bubble-meta").last.inner_text()
        pg.get_by_role("button", name="Hand back to the bot").click(); pg.wait_for_timeout(1200)
        gone = pg.get_by_role("button", name="Hand back to the bot").count() == 0
        return f"reply shown: {status.strip()} | handed back: {gone}"
    step("answer a parent in the inbox", inbox)

    def bot_mode():
        pg.goto(B + "/inbox", wait_until="networkidle")
        pg.locator("summary", has_text="The bot").click()
        pg.get_by_role("button", name="Off", exact=True).click(); pg.wait_for_timeout(1200)
        pg.reload(wait_until="networkidle")
        off = pg.locator("summary", has_text="The bot").inner_text().replace("\n", " ")
        pg.locator("summary", has_text="The bot").click()
        pg.get_by_role("button", name="Menu", exact=True).click(); pg.wait_for_timeout(1200); shot("inbox")
        return f"after switching off: {off.strip()}"
    step("switch the bot off and back to the menu", bot_mode)

    def leads_intake_import_export():
        uniq = int(time.time()) % 100000
        pg.goto(B + "/inquire/rhythm-house", wait_until="networkidle")
        pg.get_by_label("Student or parent name").fill(f"Public Lead {uniq}")
        pg.get_by_label("WhatsApp or mobile number").fill(f"98111{uniq:05d}")
        pg.get_by_label("Email").fill(f"lead{uniq}@example.com")
        pg.get_by_label("Residential society").fill("Supertech Livingston")
        pg.get_by_role("button", name="Request a trial").click()
        expect(pg.get_by_text("Inquiry received")).to_be_visible(timeout=10000)

        pg.goto(B + "/leads/import", wait_until="networkidle")
        csv_payload = (
            "Name,Opportunity Name,Phone,Email,Residential Society,Source,Expected Revenue,Priority\n"
            f"Sheet Lead {uniq},Kathak Kids,98222{uniq:05d},sheet{uniq}@example.com,Cleo County,Call,3000,4\n"
        ).encode()
        pg.locator("#lead-file-input").set_input_files({
            "name": "leads.csv",
            "mimeType": "text/csv",
            "buffer": csv_payload,
        })
        expect(pg.get_by_text("1 ready of 1 rows")).to_be_visible(timeout=10000)
        pg.get_by_role("button", name="Import 1 leads").click()
        expect(pg.get_by_text("1 lead imported")).to_be_visible(timeout=10000)

        pg.goto(B + "/leads", wait_until="networkidle")
        expect(pg.get_by_text(f"Sheet Lead {uniq}")).to_be_visible(timeout=10000)
        with pg.expect_download() as dl:
            pg.get_by_role("link", name="Export Excel").click()
        assert dl.value.suggested_filename.endswith(".xlsx")
        shot("leads_phase_a")
        return "inquire, bulk lead import, xlsx export ok"
    step("phase A: lead inquiry, bulk import, and Excel export", leads_intake_import_export)

    def kanban_trials_and_analytics():
        uniq = int(time.time()) % 100000
        lead_name = f"Kanban Trial {uniq}"
        pg.set_viewport_size({"width": 1400, "height": 900})
        try:
            pg.goto(B + "/leads", wait_until="networkidle")
            pg.get_by_role("button", name="+ Add enquiry").click()
            pg.get_by_label("Quick lead name").fill(lead_name)
            pg.get_by_label("Quick lead mobile").fill(f"98333{uniq:05d}")
            pg.get_by_label("Quick lead society").fill("Eldeco Utopia")
            pg.get_by_label("Quick lead expected revenue").fill("3000")
            pg.get_by_role("button", name="Save").click()
            card = pg.locator("article", has_text=lead_name).first
            expect(card).to_be_visible(timeout=10000)

            pg.get_by_role("button", name="About New Enquiry stage").click()
            expect(pg.get_by_text("All incoming inquiries from forms")).to_be_visible()

            card.get_by_label(f"Move stage for {lead_name}").select_option("qualified")
            pg.wait_for_timeout(400)
            qual_col = pg.locator("section[aria-label='Qualified']")
            expect(qual_col.get_by_text(lead_name)).to_be_visible(timeout=10000)

            qual_card = qual_col.locator("article", has_text=lead_name).first
            qual_card.get_by_role("button", name="Book trial").click()
            dialog = pg.get_by_role("dialog")
            expect(dialog).to_be_visible(timeout=10000)
            dialog.locator("button:not([disabled])", has_text="Book trial").first.click()
            trial_col = pg.locator("section[aria-label='TRIAL BOOKED']")
            expect(trial_col.get_by_text(lead_name)).to_be_visible(timeout=10000)

            trial_card = trial_col.locator("article", has_text=lead_name).first
            trial_card.get_by_label(f"Move stage for {lead_name}").select_option("follow_up")
            follow_col = pg.locator("section[aria-label='Follow Up']")
            expect(follow_col.get_by_text(lead_name)).to_be_visible(timeout=10000)

            follow_col.locator("article", has_text=lead_name).first.get_by_role("button", name="Admit").click()
            conv_dialog = pg.get_by_role("dialog")
            expect(conv_dialog).to_be_visible()
            conv_dialog.get_by_role("button", name="Confirm admission").click()
            conv_col = pg.locator("section[aria-label='Admission Confirmed']")
            expect(conv_col.get_by_text(lead_name)).to_be_visible(timeout=10000)
            shot("leads_kanban_desktop")

            pg.goto(B + "/leads?view=analytics", wait_until="networkidle")
            expect(pg.get_by_text("7-stage funnel breakdown")).to_be_visible()
            expect(pg.get_by_text("Lead attribution by source")).to_be_visible()
            shot("leads_analytics")
        finally:
            pg.set_viewport_size({"width": 390, "height": 844})
        return "7-col kanban, stage move, trial booking, convert, analytics ok"
    step("phase B: kanban pipeline, trial booking, and analytics", kanban_trials_and_analytics)

    def operational_dashboards():
        # 1. Unified Red/Green Fees Dashboard & Month-wise recovery
        pg.goto(B + "/fees", wait_until="networkidle")
        expect(pg.get_by_role("heading", name=re.compile("fee (status|recovery)"))).to_be_visible()
        pg.get_by_role("link", name="Paid", exact=True).click()
        pg.wait_for_url(re.compile("status=paid"))
        expect(pg.locator(".tag-good", has_text="Paid").first).to_be_visible(timeout=10000)

        pg.get_by_role("link", name="Pending", exact=True).click()
        pg.wait_for_url(re.compile("status=pending"))
        pg.get_by_label("Recovery cycle").select_option(index=1)
        pg.get_by_role("button", name="Apply").click()
        pg.wait_for_url(re.compile("month="))
        with pg.expect_download() as dl:
            pg.get_by_role("link", name="Export Excel").click()
        assert dl.value.suggested_filename.endswith(".xlsx")
        shot("fees_phase_c")

        # 2. Teacher Attendance Dashboard & Leaves CRUD
        pg.goto(B + "/attendance/teachers", wait_until="networkidle")
        expect(pg.get_by_role("heading", name="Teacher Attendance")).to_be_visible()
        expect(pg.get_by_text("Instructor attendance log")).to_be_visible()
        leave_reason = f"Playwright Leave {int(time.time()) % 10000}"
        pg.get_by_label("Reason (optional)").fill(leave_reason)
        pg.get_by_role("button", name="Record leave").click()
        expect(pg.get_by_text(leave_reason)).to_be_visible(timeout=10000)
        pg.locator("li", has_text=leave_reason).get_by_role("button", name="Remove").click()
        expect(pg.get_by_text(leave_reason)).to_be_hidden(timeout=10000)
        shot("teacher_attendance")

        # 3. Reports branch filter, 6-month rollup, and Attendance Excel export
        pg.goto(B + "/reports", wait_until="networkidle")
        expect(pg.get_by_text("6-month comparative roll-up")).to_be_visible()
        with pg.expect_download() as rep_dl:
            pg.get_by_role("link", name="Attendance Excel").click()
        assert rep_dl.value.suggested_filename.endswith(".xlsx")
        shot("reports_phase_c")
        return "fees red/green & month filter, teacher leaves, reports rollup & xlsx ok"
    step("phase C: fees recovery, teacher attendance, and reports", operational_dashboards)

    def chatbox_and_quick_replies():
        pg.goto(B + "/leads", wait_until="networkidle")
        pg.get_by_role("button", name=re.compile("Chatbox")).click()
        dlg = pg.get_by_role("dialog", name="Academy Chatbox")
        expect(dlg).to_be_visible()
        # Open the first conversation in the Chatbox popover.
        first_thread = dlg.locator("ul li button").first
        expect(first_thread).to_be_visible(timeout=10000)
        first_thread.click()
        qr_btn = dlg.get_by_role("button", name=re.compile("Quick replies"))
        if qr_btn.count() > 0:
            qr_btn.click()
            expect(dlg.get_by_placeholder("Search saved replies…")).to_be_visible(timeout=10000)
        shot("chatbox_popover")
        dlg.get_by_role("button", name="Close").click()
        expect(dlg).to_be_hidden()

        # Manage and use Saved Quick Replies on /inbox/[id]
        pg.goto(B + "/inbox", wait_until="networkidle")
        pg.locator("a[href^='/inbox/']").first.click()
        pg.wait_for_url(re.compile("/inbox/[0-9a-f-]+"), timeout=10000)
        qr_title = f"Trial Invite {int(time.time()) % 10000}"
        pg.get_by_role("button", name="Add template").click()
        pg.get_by_label("Template title").fill(qr_title)
        pg.get_by_label(re.compile("Message text")).fill("Hi {{name}}, book a trial at {{studio}} via {{inquiry_url}}")
        pg.get_by_role("button", name="Save quick reply").click()
        qr_row = pg.locator("li", has_text=qr_title)
        expect(qr_row).to_be_visible(timeout=10000)
        qr_row.get_by_role("button", name="Insert").click()
        expect(pg.locator("#reply-text")).to_have_value(re.compile("Rhythm House"))
        qr_row.get_by_role("button", name="Delete").click()
        expect(qr_row).to_be_hidden(timeout=10000)
        shot("inbox_quick_replies")

        # Verify student profile #messages tab renders Communication log
        pg.goto(profile + "#messages", wait_until="networkidle")
        pg.get_by_role("tab", name=re.compile("Messages")).click()
        expect(pg.get_by_role("heading", name="Communication log")).to_be_visible()
        shot("student_messages_tab")
        return "chatbox popover, quick replies CRUD+insert, student #messages ok"
    step("phase D: chatbox popover, quick replies, and student messages", chatbox_and_quick_replies)

    def instagram_omnichannel():
        import subprocess, pathlib
        root = pathlib.Path(__file__).resolve().parents[2]
        ig_handle = f"rhea.dance.{int(time.time()) % 10000}"
        ig_msg = f"Can you share custom batch pricing for my group? ({int(time.time()) % 10000})"
        subprocess.run(
            [str(root / "target/debug/ncrm-admin"), "instagram", "say", "rhythm-house", ig_handle, ig_msg],
            check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=15,
        )
        # Verify Instagram DM auto-lead on /leads already has Messages button before phone linking
        pg.goto(B + "/leads?view=list&q=" + ig_handle, wait_until="networkidle")
        expect(pg.get_by_role("button", name="Messages").first).to_be_visible(timeout=15000)

        pg.goto(B + "/inbox?filter=instagram", wait_until="networkidle")
        ig_row = pg.locator("main ul a", has_text=ig_handle).first
        expect(ig_row).to_be_visible(timeout=15000)
        expect(ig_row.get_by_text("Instagram")).to_be_visible()
        ig_row.click()
        pg.wait_for_url(re.compile("/inbox/[0-9a-f-]+"), timeout=15000)
        expect(pg.get_by_text(ig_msg)).to_be_visible(timeout=10000)
        pg.locator("#reply-text").fill("Sure! We will share custom group pricing shortly.")
        pg.get_by_role("button", name="Send on Instagram").click()
        expect(pg.get_by_text("Sure! We will share custom group pricing shortly.")).to_be_visible(timeout=15000)
        # Link phone number onto IG conversation
        link_input = pg.get_by_label(re.compile("Link mobile number"))
        if link_input.count() > 0:
            link_input.fill("9877712345")
            pg.get_by_role("button", name="Link phone").click()
            expect(pg.get_by_text("+91 98777 12345")).to_be_visible(timeout=15000)
        shot("instagram_inbox")
        return f"@{ig_handle} DM reply + link phone ok"
    step("phase E: instagram omnichannel DM, auto-lead, reply, and link", instagram_omnichannel)

    def calls_telephony():
        import subprocess, pathlib
        root = pathlib.Path(__file__).resolve().parents[2]
        pg.goto(B + "/calls", wait_until="networkidle")
        expect(pg.get_by_role("heading", name=re.compile("Calls & campaigns"))).to_be_visible()

        # 1. Click-to-call dialer
        dial_num = "9822299887"
        pg.get_by_label("Recipient phone").fill(dial_num)
        pg.get_by_role("button", name="Dial now").click()
        expect(pg.get_by_text(re.compile(r"\+91\s?98222\s?99887")).first).to_be_visible(timeout=15000)

        # 2. Preview bulk campaign audience & create campaign if leads matched
        pg.get_by_role("button", name="Preview audience").click()
        expect(pg.get_by_text(re.compile(r"Matched \d+ callable"))).to_be_visible(timeout=15000)
        matched_text = pg.get_by_text(re.compile(r"Matched \d+ callable")).inner_text()
        if not matched_text.startswith("Matched 0 "):
            cname = f"Flow Bulk {int(time.time()) % 10000}"
            pg.get_by_label("Campaign name").fill(cname)
            pg.get_by_role("button", name="Create & start").click()
            camp_item = pg.locator("li", has_text=cname).first
            expect(camp_item).to_be_visible(timeout=15000)
            expect(camp_item.get_by_text("completed")).to_be_visible(timeout=15000)

        # 3. Simulated inbound WhatsApp Voice call triggers pop-up banner & closes cleanly
        subprocess.run(
            [
                str(root / "target/debug/ncrm-admin"),
                "call",
                "ring",
                "rhythm-house",
                dial_num,
                "whatsapp_voice",
                "Inbound WA Caller",
            ],
            check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=15,
        )
        pg.reload(wait_until="networkidle")
        popup_region = pg.get_by_role("region", name="Incoming calls")
        expect(popup_region).to_be_visible(timeout=15000)
        expect(popup_region.get_by_text("WhatsApp Voice")).to_be_visible()
        expect(popup_region.get_by_text("Inbound WA Caller")).to_be_visible()
        shot("calls_phase_f")
        popup_region.get_by_role("button", name="Log & close").click()
        expect(popup_region).to_be_hidden(timeout=15000)
        return "quick dial, campaign preview/create, and inbound WA call popup ok"
    step("phase F: cloud telephony /calls dial, bulk campaign, and simulated inbound popup", calls_telephony)

    def theme():
        pg.goto(B + "/", wait_until="networkidle")
        before = pg.evaluate("document.documentElement.dataset.theme || ''")
        pg.locator(".topbar button").first.click(); pg.wait_for_timeout(500)
        after = pg.evaluate("document.documentElement.dataset.theme || ''"); shot("home_other_theme")
        pg.locator(".topbar button").first.click(); pg.wait_for_timeout(300)
        return f"{before} -> {after}"
    step("switch theme", theme)

    def more_and_out():
        pg.locator(".bottom-nav a", has_text="More").click(); pg.wait_for_url(re.compile("/more")); shot("more")
        pg.get_by_role("button", name="Sign out").click(); pg.wait_for_url(re.compile("/sign-in"), timeout=15000)
        return "signed out"
    step("More, then sign out", more_and_out)
    print("console errors:", errs[:6])
    b.close()
print(sum(1 for r in results if r[0] == "ok"), "of", len(results), "steps passed")
