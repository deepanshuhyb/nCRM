"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { startTransition, useRef, useState } from "react";

import { ApiError, apiUpload } from "@/lib/api-client";
import { formatPhone } from "@/lib/format";
import {
  LEAD_SOURCE_LABEL,
  LEAD_STATUS_LABEL,
  type ImportOutcome,
  type LeadImportPreview,
  type LeadImportResult,
} from "@/lib/types";

const MAX_BYTES = 2 * 1024 * 1024;

const OUTCOME: Record<ImportOutcome, { label: string; tag: string }> = {
  ready: { label: "Ready", tag: "tag tag-good" },
  already_here: { label: "Already in leads", tag: "tag tag-quiet" },
  repeated: { label: "Duplicate in file", tag: "tag tag-quiet" },
  cannot_import: { label: "Can't import", tag: "tag tag-attn" },
};

function message(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Try again.";
}

export function LeadsImportFlow({ branches }: { branches: { id: string; name: string }[] }) {
  const router = useRouter();
  const input = useRef<HTMLInputElement>(null);
  const [branchId, setBranchId] = useState(branches.length === 1 ? branches[0].id : "");
  const [file, setFile] = useState<File | null>(null);
  const [preview, setPreview] = useState<LeadImportPreview | null>(null);
  const [result, setResult] = useState<LeadImportResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<"reading" | "adding" | null>(null);

  const query = (b: string) => (b ? `?branch_id=${encodeURIComponent(b)}` : "");

  async function read(next: File, branch: string) {
    setError(null);
    setPreview(null);
    setResult(null);
    if (next.size > MAX_BYTES) {
      setFile(null);
      return setError("That file is larger than 2 MB. Split it into smaller files.");
    }
    setFile(next);
    setBusy("reading");
    try {
      setPreview(await apiUpload<LeadImportPreview>(`/leads/import/preview${query(branch)}`, next));
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(null);
    }
  }

  async function commitImport() {
    if (!file) return;
    setError(null);
    setBusy("adding");
    try {
      setResult(await apiUpload<LeadImportResult>(`/leads/import${query(branchId)}`, file));
      setPreview(null);
      startTransition(() => router.refresh());
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(null);
    }
  }

  if (result) {
    return (
      <section className="panel flex flex-col gap-3 p-6" aria-live="polite">
        <h2 className="h-section">
          {result.added} {result.added === 1 ? "lead" : "leads"} imported
        </h2>
        <p className="soft m-0">
          {result.skipped === 0
            ? "Every row was added to your pipeline."
            : `${result.skipped} ${result.skipped === 1 ? "row was" : "rows were"} skipped cleanly.`}
        </p>
        <div className="flex flex-wrap gap-2">
          <Link href="/leads" className="btn btn-primary">
            Open leads pipeline
          </Link>
          <button
            type="button"
            className="btn btn-ghost"
            onClick={() => {
              setFile(null);
              setPreview(null);
              setResult(null);
              if (input.current) input.current.value = "";
            }}
          >
            Import another sheet
          </button>
        </div>
      </section>
    );
  }

  return (
    <div className="flex flex-col gap-[18px]">
      <section className="panel flex flex-col gap-4 p-6" aria-labelledby="lead-file-title">
        <h2 id="lead-file-title" className="h-section">
          Upload sheet
        </h2>
        {branches.length > 0 ? (
          <div>
            <label htmlFor="lead-import-branch" className="field-label">
              Default branch when row has none
            </label>
            <select
              id="lead-import-branch"
              className="select w-full"
              style={{ minHeight: 52 }}
              value={branchId}
              onChange={(e) => {
                setBranchId(e.target.value);
                if (file) void read(file, e.target.value);
              }}
            >
              <option value="">No default branch</option>
              {branches.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.name}
                </option>
              ))}
            </select>
          </div>
        ) : null}
        <div>
          <label htmlFor="lead-file-input" className="field-label">
            Excel (.xlsx) or CSV (.csv) file
          </label>
          <input
            ref={input}
            id="lead-file-input"
            type="file"
            accept=".xlsx,.csv,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet,text/csv"
            className="field pt-3"
            onChange={(e) => {
              const f = e.target.files?.[0];
              if (f) void read(f, branchId);
            }}
          />
        </div>
        {busy === "reading" ? <p className="soft m-0">Checking columns and duplicates…</p> : null}
        <p role="alert" className="field-error m-0 empty:hidden">
          {error}
        </p>
      </section>

      {preview ? (
        <section className="panel flex flex-col gap-4 p-6" aria-live="polite">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h2 className="h-section m-0">
                {preview.ready} ready of {preview.total} rows
              </h2>
              <p className="muted m-0 mt-1 text-sm">
                {preview.already_here} already in leads · {preview.repeated} duplicate in file ·{" "}
                {preview.cannot_import} skipped
              </p>
            </div>
            <button
              type="button"
              className="btn btn-primary"
              disabled={busy !== null || preview.ready === 0}
              onClick={commitImport}
            >
              {busy === "adding" ? "Importing…" : `Import ${preview.ready} leads`}
            </button>
          </div>
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {preview.rows.slice(0, 15).map((r) => (
              <li key={r.row} className="row flex flex-wrap items-center justify-between gap-2 p-3 text-sm">
                <span className="min-w-0">
                  <strong>{r.name || `Row ${r.row}`}</strong>{" "}
                  <span className="muted">
                    {[r.phone ? formatPhone(r.phone) : null, r.email, LEAD_SOURCE_LABEL[r.source], LEAD_STATUS_LABEL[r.status]]
                      .filter(Boolean)
                      .join(" · ")}
                  </span>
                  {r.notes.length > 0 ? <span className="block text-xs">{r.notes.join(" ")}</span> : null}
                </span>
                <span className={OUTCOME[r.outcome].tag}>{OUTCOME[r.outcome].label}</span>
              </li>
            ))}
          </ul>
        </section>
      ) : null}
    </div>
  );
}
