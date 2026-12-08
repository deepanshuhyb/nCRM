import type { Metadata } from "next";
import Link from "next/link";

import { NotAllowed } from "@/components/not-allowed";
import { Page } from "@/components/ui";
import { getMe, listBranches } from "@/lib/api-server";

import { LeadsImportFlow } from "./leads-import-flow";

export const metadata: Metadata = { title: "Import leads" };

const COLUMNS: { name: string; note: string }[] = [
  { name: "Name", note: "or Contact Name" },
  { name: "Opportunity Name", note: "optional" },
  { name: "Phone", note: "mobile / WhatsApp" },
  { name: "Email", note: "optional" },
  { name: "Residential Society", note: "society / locality" },
  { name: "Branch", note: "by name" },
  { name: "Dance Style", note: "optional" },
  { name: "Source", note: "Call, WhatsApp, Instagram…" },
  { name: "Source Tag", note: "e.g. IG-student" },
  { name: "Stage", note: "New Enquiry, Qualified…" },
  { name: "Expected Revenue", note: "in ₹" },
  { name: "Priority", note: "1–5 or High/Low" },
  { name: "Notes", note: "" },
];

export default async function ImportLeadsPage() {
  const me = await getMe();
  if (!me.studio!.capabilities.includes("manage_students")) return <NotAllowed what="lead import" />;
  const branches = await listBranches();
  const open = branches.filter((b) => b.active).map((b) => ({ id: b.id, name: b.name }));

  return (
    <Page>
      <Link href="/leads" className="back-link self-start">
        All leads
      </Link>
      <div>
        <h1 className="h-page">Bulk import leads or calling sheets</h1>
        <p className="soft mt-2 mb-0 max-w-[68ch]">
          Upload an Excel (.xlsx) or CSV sheet (up to 5,000 leads per file). You&apos;ll preview matched columns and
          duplicates before anything is saved.
        </p>
      </div>

      <div className="flex flex-wrap items-start gap-[18px]">
        <div className="min-w-0 flex-[2_1_520px]">
          <LeadsImportFlow branches={open} />
        </div>
        <section aria-labelledby="lead-columns-title" className="panel flex min-w-0 flex-[1_1_300px] flex-col gap-3 p-6">
          <h2 id="lead-columns-title" className="h-section">
            Supported columns
          </h2>
          <p className="soft m-0 text-sm">
            Column titles go in the first row. Download a ready template or upload your Google Sheet export directly.
          </p>
          <ul className="m-0 flex list-none flex-wrap gap-1.5 p-0" aria-label="Lead columns we read">
            {COLUMNS.map((c) => (
              <li key={c.name} className="chip">
                {c.name}
                {c.note ? <span className="muted ml-1.5 font-normal">{c.note}</span> : null}
              </li>
            ))}
          </ul>
          <div className="flex flex-wrap gap-2 pt-1">
            <a href="/api/leads/import/template?format=xlsx" download className="btn btn-ghost">
              Excel template
            </a>
            <a href="/api/leads/import/template?format=csv" download className="btn btn-quiet">
              CSV template
            </a>
          </div>
        </section>
      </div>
    </Page>
  );
}
