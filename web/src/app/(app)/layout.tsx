import { cookies } from "next/headers";
import Link from "next/link";
import { redirect } from "next/navigation";

import { ChatboxPopover } from "@/components/chatbox-popover";
import { CallPopupBanner } from "@/components/call-popup-banner";
import { QuickJump } from "@/components/quick-jump";
import { BottomNav, SideNav, SignOutButton, StudioSwitcher, ThemeToggle } from "@/components/shell-controls";
import { getMe, getStudio } from "@/lib/api-server";
import { groupedNavFor, navFor } from "@/lib/nav";
import { ROLE_LABEL } from "@/lib/types";

/**
 * The signed-in app. The API confirms the session on every render; anyone
 * whose session is invalid is sent to sign in, anyone without a studio to
 * the picker. Client components only receive the few fields they show.
 *
 * Desktop has a sidebar; phones have a slim top bar and a bottom bar. Both
 * are built from the same list (lib/nav.ts) and only one is displayed.
 */
export default async function AppLayout({ children }: LayoutProps<"/">) {
  const me = await getMe();
  if (!me.studio) redirect("/choose-studio");
  const theme = (await cookies()).get("ncrm_theme")?.value === "emerald" ? "emerald" : "daylight";
  const nav = navFor(me.studio.capabilities);
  const navGroups = groupedNavFor(me.studio.capabilities);
  const canSearchStudents = me.studio.capabilities.includes("manage_students");
  const canUseInbox = me.studio.capabilities.includes("use_inbox");
  const canManageMessaging = me.studio.capabilities.includes("manage_messaging");
  const studio = canUseInbox ? await getStudio().catch(() => null) : null;
  const studios = me.memberships.map((m) => ({ orgId: m.org_id, name: m.org_name }));

  return (
    <div className="app">
      <a href="#main" className="sr-only focus:not-sr-only">
        Skip to content
      </a>
      <aside className="sidebar" aria-label="Studio">
        <Link href="/" className="brand px-3 pb-1">
          ncrm
        </Link>
        <div className="mb-3 px-3">
          <p className="caption m-0 truncate font-semibold">{me.studio.org_name}</p>
          <p className="muted m-0 mt-0.5 truncate text-[13px]">
            {me.studio.staff_name} · {ROLE_LABEL[me.studio.role]}
          </p>
        </div>
        <QuickJump items={nav} canSearchStudents={canSearchStudents} />
        <SideNav groups={navGroups} />
        <div className="flex-1" />
        <StudioSwitcher current={me.studio.org_id} studios={studios} />
        <div className="flex items-center justify-between gap-2">
          <SignOutButton />
          <ThemeToggle initial={theme} />
        </div>
      </aside>
      <div className="min-w-0">
        <header className="topbar">
          <Link href="/" className="brand">
            ncrm
          </Link>
          <div className="flex-1" />
          <StudioSwitcher current={me.studio.org_id} studios={studios} />
          <ThemeToggle initial={theme} />
          <QuickJump items={nav} canSearchStudents={canSearchStudents} compact />
          <SignOutButton />
        </header>
        {canUseInbox ? (
          <>
            <div className="no-print mx-auto flex w-full max-w-[1240px] items-center justify-end px-4 pt-2 lg:px-9 lg:pt-4">
              <ChatboxPopover
                studioName={me.studio.org_name}
                studioSlug={studio?.slug ?? ""}
                canManageMessaging={canManageMessaging}
              />
            </div>
            <CallPopupBanner />
          </>
        ) : null}
        <main id="main" className="main">
          {!me.studio.subscription_active ? (
            <div
              role="status"
              className="panel mb-5 flex flex-wrap items-center justify-between gap-3 border-[var(--attn)] p-4"
            >
              <div className="min-w-0 flex-1">
                <p className="m-0 font-bold">
                  {me.studio.subscription_status === "trialing"
                    ? "Your 14-day free trial has ended."
                    : "Your studio subscription is inactive or past due."}
                </p>
                <p className="caption m-0 mt-0.5">
                  {me.studio.capabilities.includes("manage_billing")
                    ? "Dashboard data stays readable, while adding students, classes, and messages is paused until you choose or renew a plan."
                    : "Ask your studio owner to renew the subscription under Studio settings."}
                </p>
              </div>
              {me.studio.capabilities.includes("manage_billing") ? (
                <Link href="/studio" className="btn btn-primary min-h-[44px] shrink-0">
                  Choose plan
                </Link>
              ) : null}
            </div>
          ) : null}
          {!me.email_verified ? (
            <div
              role="status"
              className="panel mb-5 flex flex-wrap items-center justify-between gap-3 px-4 py-3"
            >
              <p className="caption m-0 min-w-0 flex-1">
                {me.email
                  ? "Verify your email address so you can reset your password and recover your account."
                  : "Add and verify an email address so you can sign in and reset your password."}
              </p>
              <Link
                href={
                  me.email
                    ? `/verify-email?email=${encodeURIComponent(me.email)}&next=/`
                    : "/more#account"
                }
                className="btn btn-ghost min-h-[44px] shrink-0"
              >
                {me.email ? "Verify email" : "Add email"}
              </Link>
            </div>
          ) : null}
          {children}
        </main>
      </div>
      <BottomNav items={nav} />
    </div>
  );
}
