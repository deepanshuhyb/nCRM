"use client";

import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { leadWhatsAppMessage } from "@/lib/leads-filter";
import type { Branch, LeadSource, LeadStatus, StudioLead } from "@/lib/types";
import { whatsAppShareUrl } from "@/lib/whatsapp";

function msg(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Try again.";
}

export function PublicInquiryCard({ slug }: { slug: string }) {
  const [copied, setCopied] = useState(false);
  const path = `/inquire/${slug}`;

  async function copyLink() {
    setCopied(false);
    const full = `${window.location.origin}${path}`;
    try {
      await navigator.clipboard.writeText(full);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  }

  return (
    <div className="panel flex flex-wrap items-center justify-between gap-3 px-5 py-4">
      <div className="min-w-0 flex-1">
        <p className="m-0 text-sm font-bold">Public inquiry form</p>
        <p className="muted m-0 mt-0.5 text-sm">
          Share <code>{path}</code> on Instagram or your website to capture inquiries straight into
          this list.
        </p>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <button type="button" className="btn btn-ghost min-h-[40px] text-sm" onClick={copyLink}>
          {copied ? "Copied link" : "Copy link"}
        </button>
        <a href={path} target="_blank" rel="noreferrer" className="btn btn-quiet min-h-[40px] text-sm">
          Open form
        </a>
      </div>
    </div>
  );
}

export function NewLeadForm({ branches }: { branches: Branch[] }) {
  const router = useRouter();
  const [name, setName] = useState("");
  const [phone, setPhone] = useState("");
  const [source, setSource] = useState<LeadSource>("walk_in");
  const [style, setStyle] = useState("");
  const [branchId, setBranchId] = useState(branches[0]?.id ?? "");
  const [notes, setNotes] = useState("");
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSaved(null);
    if (!name.trim()) {
      document.getElementById("lead-name")?.focus();
      return setError("Enter their name.");
    }
    if (phone.replace(/\D/g, "").length < 10) {
      document.getElementById("lead-phone")?.focus();
      return setError("Enter a 10-digit mobile number.");
    }
    setBusy(true);
    const savedName = name.trim();
    try {
      await apiSend("POST", "/leads", {
        name: savedName,
        phone: phone.trim(),
        source,
        interested_style: style.trim() || null,
        branch_id: branchId || null,
        notes: notes.trim() || null,
      });
      setName("");
      setPhone("");
      setStyle("");
      setNotes("");
      setSaved(`Saved inquiry for ${savedName}.`);
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[60px] items-center px-6 font-semibold">Add walk-in or inquiry</summary>
      <form onSubmit={submit} noValidate className="flex flex-col gap-3 px-6 pb-6">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <div>
            <label htmlFor="lead-name" className="field-label">
              Name
            </label>
            <input id="lead-name" className="field" maxLength={120} value={name} onChange={(e) => setName(e.target.value)} />
          </div>
          <div>
            <label htmlFor="lead-phone" className="field-label">
              Mobile number
            </label>
            <input id="lead-phone" type="tel" className="field" maxLength={20} value={phone} onChange={(e) => setPhone(e.target.value)} />
          </div>
          <div>
            <label htmlFor="lead-source" className="field-label">
              Source
            </label>
            <select
              id="lead-source"
              className="select w-full"
              style={{ minHeight: 52 }}
              value={source}
              onChange={(e) => setSource(e.target.value as LeadSource)}
            >
              <option value="walk_in">Walk-in</option>
              <option value="instagram">Instagram DM</option>
              <option value="meta_lead_ad">Meta Lead Ad</option>
              <option value="whatsapp">WhatsApp</option>
              <option value="form">Website form</option>
            </select>
          </div>
        </div>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <div>
            <label htmlFor="lead-style" className="field-label">
              Style interest <span className="muted font-normal">(optional)</span>
            </label>
            <input id="lead-style" className="field" maxLength={80} placeholder="Kathak / Hip-hop" value={style} onChange={(e) => setStyle(e.target.value)} />
          </div>
          {branches.length > 0 ? (
            <div>
              <label htmlFor="lead-branch" className="field-label">
                Branch <span className="muted font-normal">(optional)</span>
              </label>
              <select
                id="lead-branch"
                className="select w-full"
                style={{ minHeight: 52 }}
                value={branchId}
                onChange={(e) => setBranchId(e.target.value)}
              >
                <option value="">Any branch</option>
                {branches.map((b) => (
                  <option key={b.id} value={b.id}>
                    {b.name}
                  </option>
                ))}
              </select>
            </div>
          ) : null}
          <div>
            <label htmlFor="lead-notes" className="field-label">
              Notes <span className="muted font-normal">(optional)</span>
            </label>
            <input id="lead-notes" className="field" maxLength={500} value={notes} onChange={(e) => setNotes(e.target.value)} />
          </div>
        </div>
        <p role="alert" className="field-error m-0 empty:hidden">
          {error}
        </p>
        <p role="status" className="accent-text m-0 text-sm font-semibold empty:hidden">
          {saved}
        </p>
        <div>
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {busy ? "Saving…" : "Save lead"}
          </button>
        </div>
      </form>
    </details>
  );
}

export function LeadRowActions({
  lead,
  branches,
  studioName = "Studio",
}: {
  lead: StudioLead;
  branches: Branch[];
  studioName?: string;
}) {
  const router = useRouter();
  const [branchId, setBranchId] = useState(lead.branch_id ?? branches[0]?.id ?? "");
  const [confirmLost, setConfirmLost] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (lead.status === "converted") {
    return null;
  }

  const waUrl = whatsAppShareUrl(
    lead.phone,
    leadWhatsAppMessage({
      leadName: lead.name,
      studioName,
      interestedStyle: lead.interested_style,
    }),
  );

  async function setStatus(status: LeadStatus) {
    setBusy(true);
    setError(null);
    try {
      await apiSend("PUT", `/leads/${lead.id}/status`, { status });
      setConfirmLost(false);
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  async function convert() {
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/leads/${lead.id}/convert`, {
        branch_id: branchId || null,
      });
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-wrap items-center gap-2">
      {waUrl && lead.status !== "lost" ? (
        <a href={waUrl} target="_blank" rel="noopener noreferrer" className="btn btn-quiet min-h-[40px] text-sm">
          WhatsApp
        </a>
      ) : null}
      {lead.status === "new" ? (
        <button type="button" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy} onClick={() => setStatus("contacted")}>
          Mark contacted
        </button>
      ) : null}
      {lead.status !== "trial_scheduled" && lead.status !== "lost" ? (
        <button type="button" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy} onClick={() => setStatus("trial_scheduled")}>
          Book trial
        </button>
      ) : null}
      {branches.length > 0 ? (
        <select
          aria-label={`Branch for ${lead.name}`}
          className="select text-sm"
          style={{ minHeight: 40 }}
          value={branchId}
          onChange={(e) => setBranchId(e.target.value)}
        >
          <option value="">No branch</option>
          {branches.map((b) => (
            <option key={b.id} value={b.id}>
              {b.name}
            </option>
          ))}
        </select>
      ) : null}
      <button type="button" className="btn btn-primary min-h-[40px] text-sm" disabled={busy} onClick={convert}>
        {busy ? "Converting…" : "Convert to student"}
      </button>
      {lead.status !== "lost" ? (
        confirmLost ? (
          <span className="inline-flex flex-wrap items-center gap-1.5">
            <button type="button" className="btn btn-dark min-h-[40px] text-sm" disabled={busy} onClick={() => setStatus("lost")}>
              Confirm lost
            </button>
            <button type="button" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy} onClick={() => setConfirmLost(false)}>
              Keep
            </button>
          </span>
        ) : (
          <button type="button" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy} onClick={() => setConfirmLost(true)}>
            Lost
          </button>
        )
      ) : null}
      {error ? <span className="field-error text-sm">{error}</span> : null}
    </div>
  );
}
