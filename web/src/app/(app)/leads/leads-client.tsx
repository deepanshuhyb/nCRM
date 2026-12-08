"use client";

import { useRouter } from "next/navigation";
import { startTransition, useState, type FormEvent } from "react";

import { LeadMessagesButton } from "@/components/lead-messages-button";
import { ClickToCallButton } from "@/components/click-to-call-button";
import { LeadEditModal } from "./kanban-board";
import { ApiError, apiSend } from "@/lib/api-client";
import { parseRupees } from "@/lib/format";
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
          Share <code>{path}</code> on Instagram or your website to capture inquiries with branch and
          style selection straight into this pipeline.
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
  const [opportunityName, setOpportunityName] = useState("");
  const [phone, setPhone] = useState("");
  const [email, setEmail] = useState("");
  const [source, setSource] = useState<LeadSource>("walk_in");
  const [sourceTag, setSourceTag] = useState("");
  const [style, setStyle] = useState("");
  const [society, setSociety] = useState("");
  const [revenueInr, setRevenueInr] = useState("");
  const [priority, setPriority] = useState("2");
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
    const cleanPhone = phone.trim();
    const cleanEmail = email.trim();
    if (!cleanPhone && !cleanEmail) {
      document.getElementById("lead-phone")?.focus();
      return setError("Enter a 10-digit mobile number or an email address.");
    }
    if (cleanPhone && cleanPhone.replace(/\D/g, "").length < 10) {
      document.getElementById("lead-phone")?.focus();
      return setError("Enter a 10-digit mobile number.");
    }
    const parsedRev = revenueInr.trim() ? parseRupees(revenueInr) : null;
    if (revenueInr.trim() && parsedRev === null) {
      document.getElementById("lead-revenue")?.focus();
      return setError("Enter expected revenue in rupees (e.g. 3000).");
    }

    setBusy(true);
    const savedName = name.trim();
    try {
      await apiSend("POST", "/leads", {
        name: savedName,
        opportunity_name: opportunityName.trim() || null,
        phone: cleanPhone || null,
        email: cleanEmail || null,
        source,
        source_tag: sourceTag.trim() || null,
        interested_style: style.trim() || null,
        society: society.trim() || null,
        expected_revenue_paise: parsedRev,
        priority: Number(priority) || 2,
        branch_id: branchId || null,
        notes: notes.trim() || null,
      });
      setName("");
      setOpportunityName("");
      setPhone("");
      setEmail("");
      setSourceTag("");
      setStyle("");
      setSociety("");
      setRevenueInr("");
      setPriority("2");
      setNotes("");
      setSaved(`Saved inquiry for ${savedName}.`);
      startTransition(() => router.refresh());
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[60px] items-center px-6 font-semibold">Add walk-in, call, or inquiry</summary>
      <form onSubmit={submit} noValidate className="flex flex-col gap-3 px-6 pb-6">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <div>
            <label htmlFor="lead-name" className="field-label">
              Contact name
            </label>
            <input id="lead-name" className="field" maxLength={120} value={name} onChange={(e) => setName(e.target.value)} />
          </div>
          <div>
            <label htmlFor="lead-opp" className="field-label">
              Opportunity name <span className="muted font-normal">(optional)</span>
            </label>
            <input
              id="lead-opp"
              className="field"
              maxLength={120}
              placeholder="Evening Kathak admission"
              value={opportunityName}
              onChange={(e) => setOpportunityName(e.target.value)}
            />
          </div>
          <div>
            <label htmlFor="lead-phone" className="field-label">
              Mobile number
            </label>
            <input id="lead-phone" type="tel" className="field" maxLength={20} value={phone} onChange={(e) => setPhone(e.target.value)} />
          </div>
        </div>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-4">
          <div>
            <label htmlFor="lead-email" className="field-label">
              Email <span className="muted font-normal">(optional)</span>
            </label>
            <input id="lead-email" type="email" className="field" maxLength={160} value={email} onChange={(e) => setEmail(e.target.value)} />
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
              <option value="call">Call</option>
              <option value="whatsapp">WhatsApp</option>
              <option value="instagram">Instagram DM</option>
              <option value="meta_lead_ad">Meta Lead Ad</option>
              <option value="form">Website form</option>
              <option value="email">Email</option>
            </select>
          </div>
          <div>
            <label htmlFor="lead-tag" className="field-label">
              Tag <span className="muted font-normal">(e.g. IG-student)</span>
            </label>
            <input id="lead-tag" className="field" maxLength={80} value={sourceTag} onChange={(e) => setSourceTag(e.target.value)} />
          </div>
          <div>
            <label htmlFor="lead-priority" className="field-label">
              Priority
            </label>
            <select
              id="lead-priority"
              className="select w-full"
              style={{ minHeight: 52 }}
              value={priority}
              onChange={(e) => setPriority(e.target.value)}
            >
              <option value="5">5 — Highest</option>
              <option value="4">4 — High</option>
              <option value="3">3 — Medium</option>
              <option value="2">2 — Normal</option>
              <option value="1">1 — Low</option>
            </select>
          </div>
        </div>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-4">
          <div>
            <label htmlFor="lead-style" className="field-label">
              Dance style <span className="muted font-normal">(optional)</span>
            </label>
            <input id="lead-style" className="field" maxLength={80} placeholder="Kathak / Hip-hop" value={style} onChange={(e) => setStyle(e.target.value)} />
          </div>
          <div>
            <label htmlFor="lead-society" className="field-label">
              Residential society <span className="muted font-normal">(optional)</span>
            </label>
            <input id="lead-society" className="field" maxLength={120} placeholder="Supertech Livingston" value={society} onChange={(e) => setSociety(e.target.value)} />
          </div>
          <div>
            <label htmlFor="lead-revenue" className="field-label">
              Expected revenue (₹)
            </label>
            <input id="lead-revenue" className="field" inputMode="decimal" placeholder="3000" value={revenueInr} onChange={(e) => setRevenueInr(e.target.value)} />
          </div>
          {branches.length > 0 ? (
            <div>
              <label htmlFor="lead-branch" className="field-label">
                Preferred branch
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
        </div>
        <div>
          <label htmlFor="lead-notes" className="field-label">
            Notes <span className="muted font-normal">(optional)</span>
          </label>
          <input id="lead-notes" className="field" maxLength={500} value={notes} onChange={(e) => setNotes(e.target.value)} />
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
  canUseInbox = false,
}: {
  lead: StudioLead;
  branches: Branch[];
  studioName?: string;
  canUseInbox?: boolean;
}) {
  const router = useRouter();
  const [branchId, setBranchId] = useState(lead.branch_id ?? branches[0]?.id ?? "");
  const [convertPhone, setConvertPhone] = useState("");
  const [needPhone, setNeedPhone] = useState(false);
  const [confirmLost, setConfirmLost] = useState(false);
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (lead.status === "converted") {
    return null;
  }

  const waUrl = lead.phone
    ? whatsAppShareUrl(
        lead.phone,
        leadWhatsAppMessage({
          leadName: lead.name,
          studioName,
          interestedStyle: lead.interested_style,
        }),
      )
    : null;

  async function setStatus(status: LeadStatus) {
    setBusy(true);
    setError(null);
    try {
      await apiSend("PUT", `/leads/${lead.id}/status`, { status });
      setConfirmLost(false);
      startTransition(() => router.refresh());
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  async function convert() {
    if (!lead.phone && !convertPhone.trim()) {
      setNeedPhone(true);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/leads/${lead.id}/convert`, {
        branch_id: branchId || null,
        phone: !lead.phone ? convertPhone.trim() : null,
      });
      startTransition(() => router.refresh());
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-wrap items-center gap-2">
      {canUseInbox ? (
        <LeadMessagesButton
          leadId={lead.id}
          leadName={lead.name}
          hasPhone={Boolean(lead.phone)}
          hasIg={Boolean(lead.ig_user_id || lead.source === "instagram")}
        />
      ) : null}
      {canUseInbox && lead.phone && !lead.do_not_call && lead.status !== "lost" ? (
        <ClickToCallButton leadId={lead.id} toPhone={lead.phone} compact />
      ) : null}
      <button type="button" className="btn btn-quiet min-h-[40px] text-sm" onClick={() => setEditing(true)}>
        Edit
      </button>
      {waUrl && lead.status !== "lost" ? (
        <a href={waUrl} target="_blank" rel="noopener noreferrer" className="btn btn-quiet min-h-[40px] text-sm">
          WhatsApp
        </a>
      ) : null}
      {lead.status === "new" ? (
        <button type="button" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy} onClick={() => setStatus("qualified")}>
          Qualify
        </button>
      ) : null}
      {(lead.status === "new" || lead.status === "qualified") ? (
        <button type="button" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy} onClick={() => setStatus("trial_booked")}>
          Book trial
        </button>
      ) : null}
      {lead.status === "trial_booked" ? (
        <button type="button" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy} onClick={() => setStatus("trial_attended")}>
          Trial attended
        </button>
      ) : null}
      {lead.status === "trial_attended" ? (
        <button type="button" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy} onClick={() => setStatus("follow_up")}>
          Follow up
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
      {needPhone && !lead.phone ? (
        <input
          type="tel"
          aria-label={`Mobile number for ${lead.name}`}
          placeholder="10-digit mobile"
          className="field min-h-[40px] w-40 text-sm"
          value={convertPhone}
          onChange={(e) => setConvertPhone(e.target.value)}
        />
      ) : null}
      <button type="button" className="btn btn-primary min-h-[40px] text-sm" disabled={busy} onClick={convert}>
        {busy ? "Converting…" : "Confirm admission"}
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
      {editing ? (
        <LeadEditModal
          lead={lead}
          branches={branches}
          onClose={() => setEditing(false)}
          onSaved={() => {
            setEditing(false);
            startTransition(() => router.refresh());
          }}
        />
      ) : null}
    </div>
  );
}
