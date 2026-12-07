import type { Metadata } from "next";
import Link from "next/link";

import { Icon } from "@/components/icons";
import { Page, PageHeader } from "@/components/ui";
import { getMe } from "@/lib/api-server";
import { BOTTOM_NAV_SLOTS, navFor } from "@/lib/nav";
import { ROLE_LABEL } from "@/lib/types";
import { AccountSettingsPanel } from "./account-settings";

export const metadata: Metadata = { title: "More" };

/** The pages that don't fit in the phone's bottom bar, plus signed-in studio identity. */
export default async function MorePage() {
  const me = await getMe();
  const studio = me.studio!;
  const rest = navFor(studio.capabilities).slice(BOTTOM_NAV_SLOTS);
  return (
    <Page narrow>
      <PageHeader
        title="More"
        lead={`${studio.staff_name} · ${ROLE_LABEL[studio.role]} at ${studio.org_name}`}
      />
      <ul className="panel m-0 flex list-none flex-col gap-1.5 p-2">
        {rest.map((item) => (
          <li key={item.href}>
            <Link href={item.href} className="row flex min-h-[60px] items-center gap-3.5 px-3.5 py-3 no-underline">
              <span className="tag tag-quiet shrink-0 p-2">
                <Icon name={item.icon} size={20} />
              </span>
              <span className="min-w-0">
                <span className="block font-bold">{item.label}</span>
                <span className="caption block">{item.description}</span>
              </span>
            </Link>
          </li>
        ))}
      </ul>
      <AccountSettingsPanel
        phone={me.phone}
        initialEmail={me.email}
        initialEmailVerified={me.email_verified}
        initialHasPassword={me.has_password}
        initialGoogleLinked={me.google_linked ?? false}
      />
    </Page>
  );
}
