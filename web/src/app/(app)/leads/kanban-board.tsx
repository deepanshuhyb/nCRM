"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { startTransition, useEffect, useMemo, useState, type DragEvent, type FormEvent } from "react";

import { LeadMessagesButton } from "@/components/lead-messages-button";
import { ClickToCallButton } from "@/components/click-to-call-button";
import { ApiError, apiSend } from "@/lib/api-client";
import { formatDate, formatPhone, formatRupees } from "@/lib/format";
import {
  KANBAN_STAGES,
  canDragToStage,
  groupLeadsByStage,
  leadWhatsAppMessage,
  priorityStars,
  stageRevenuePaise,
} from "@/lib/leads-filter";
import {
  LEAD_SOURCE_LABEL,
  LEAD_STATUS_LABEL,
  type Branch,
  type LeadAnalytics,
  type LeadStatus,
  type StudioLead,
  type TrialSessionOption,
} from "@/lib/types";
import { whatsAppShareUrl } from "@/lib/whatsapp";

function msg(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Please try again.";
}

function StageHelp({ title, description }: { title: string; description: string }) {
  const [clickOpen, setClickOpen] = useState(false);
  const [hoverOpen, setHoverOpen] = useState(false);
  const open = clickOpen || hoverOpen;
  return (
    <div
      className="relative inline-block"
      onMouseEnter={() => setHoverOpen(true)}
      onMouseLeave={() => setHoverOpen(false)}
    >
      <button
        type="button"
        className="btn btn-quiet min-h-[40px] min-w-[40px] px-2 text-xs font-bold"
        aria-expanded={open}
        aria-label={`About ${title} stage`}
        title={description}
        onClick={() => setClickOpen((v) => !v)}
      >
        ?
      </button>
      {open ? (
        <div
          role="region"
          aria-label={`${title} guide`}
          className="row mt-1.5 rounded-xl p-2.5 text-xs leading-snug"
        >
          <p className="m-0">{description}</p>
        </div>
      ) : null}
    </div>
  );
}

function ColumnQuickAdd({
  branches,
  onCreated,
}: {
  branches: Branch[];
  onCreated: (created: StudioLead) => void;
}) {
  const router = useRouter();
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [phone, setPhone] = useState("");
  const [email, setEmail] = useState("");
  const [style, setStyle] = useState("");
  const [society, setSociety] = useState("");
  const [revenueRupees, setRevenueRupees] = useState("");
  const [priority, setPriority] = useState(3);
  const [branchId, setBranchId] = useState(branches[0]?.id ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!open) {
    return (
      <button
        type="button"
        className="btn btn-ghost w-full min-h-[40px] justify-center text-xs font-semibold"
        onClick={() => setOpen(true)}
      >
        + Add enquiry
      </button>
    );
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!name.trim()) {
      setError("Enter a contact name.");
      return;
    }
    if (!phone.trim() && !email.trim()) {
      setError("Enter a mobile number or email.");
      return;
    }
    const revNum = revenueRupees.trim() ? Number(revenueRupees) : null;
    if (revNum !== null && (!Number.isFinite(revNum) || revNum < 0)) {
      setError("Expected revenue must be 0 or higher.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const created = await apiSend<StudioLead>("POST", "/leads", {
        name: name.trim(),
        phone: phone.trim() || null,
        email: email.trim() || null,
        interested_style: style.trim() || null,
        society: society.trim() || null,
        expected_revenue_paise: revNum !== null ? Math.round(revNum * 100) : null,
        priority,
        branch_id: branchId || null,
        source: "walk_in",
      });
      setName("");
      setPhone("");
      setEmail("");
      setStyle("");
      setSociety("");
      setRevenueRupees("");
      setOpen(false);
      onCreated(created);
      startTransition(() => router.refresh());
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={submit} noValidate className="row flex flex-col gap-2 rounded-xl p-2.5">
      <input
        type="text"
        aria-label="Quick lead name"
        placeholder="Contact name *"
        className="field min-h-[40px] text-sm"
        value={name}
        maxLength={120}
        onChange={(e) => setName(e.target.value)}
      />
      <input
        type="tel"
        aria-label="Quick lead mobile"
        placeholder="Mobile (+91 or 10 digits)"
        className="field min-h-[40px] text-sm"
        value={phone}
        maxLength={32}
        onChange={(e) => setPhone(e.target.value)}
      />
      <input
        type="email"
        aria-label="Quick lead email"
        placeholder="Email (optional)"
        className="field min-h-[40px] text-sm"
        value={email}
        maxLength={160}
        onChange={(e) => setEmail(e.target.value)}
      />
      <input
        type="text"
        aria-label="Quick lead dance style"
        placeholder="Dance style"
        className="field min-h-[40px] text-sm"
        value={style}
        maxLength={80}
        onChange={(e) => setStyle(e.target.value)}
      />
      <input
        type="text"
        aria-label="Quick lead society"
        placeholder="Society"
        className="field min-h-[40px] text-sm"
        value={society}
        maxLength={120}
        onChange={(e) => setSociety(e.target.value)}
      />
      <input
        type="number"
        min={0}
        aria-label="Quick lead expected revenue"
        placeholder="Expected ₹"
        className="field min-h-[40px] text-sm"
        value={revenueRupees}
        onChange={(e) => setRevenueRupees(e.target.value)}
      />
      <select
        aria-label="Quick lead priority"
        className="select min-h-[40px] text-sm"
        value={priority}
        onChange={(e) => setPriority(Number(e.target.value))}
      >
        {[1, 2, 3, 4, 5].map((p) => (
          <option key={p} value={p}>
            Priority {p}/5
          </option>
        ))}
      </select>
      {branches.length > 0 ? (
        <select
          aria-label="Quick lead branch"
          className="select min-h-[40px] text-sm"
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
      ) : null}
      {error ? (
        <p role="alert" className="field-error m-0 text-xs">
          {error}
        </p>
      ) : null}
      <div className="flex flex-wrap gap-1.5">
        <button type="submit" className="btn btn-primary min-h-[40px] flex-1 text-xs" disabled={busy}>
          {busy ? "Saving…" : "Save"}
        </button>
        <button type="button" className="btn btn-quiet min-h-[40px] text-xs" onClick={() => setOpen(false)}>
          Cancel
        </button>
      </div>
    </form>
  );
}

function BookTrialModal({
  lead,
  onClose,
  onBooked,
}: {
  lead: StudioLead;
  onClose: () => void;
  onBooked: (updated: StudioLead) => void;
}) {
  const router = useRouter();
  const [fetchState, setFetchState] = useState<{
    key: string;
    sessions: TrialSessionOption[];
    error: string | null;
  } | null>(null);
  const [showAllBranches, setShowAllBranches] = useState(!lead.branch_id);
  const [notes, setNotes] = useState(lead.notes ?? "");
  const [busyId, setBusyId] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);

  const fetchKey = `${lead.id}:${showAllBranches || !lead.branch_id ? "all" : lead.branch_id}`;

  useEffect(() => {
    let active = true;
    const branchQuery: `/${string}` =
      !showAllBranches && lead.branch_id
        ? `/leads/trial-sessions?branch_id=${encodeURIComponent(lead.branch_id)}`
        : "/leads/trial-sessions";
    apiSend<TrialSessionOption[]>("GET", branchQuery)
      .then((rows) => {
        if (active) setFetchState({ key: fetchKey, sessions: rows, error: null });
      })
      .catch((err: unknown) => {
        if (active) setFetchState({ key: fetchKey, sessions: [], error: msg(err) });
      });
    return () => {
      active = false;
    };
  }, [fetchKey, lead.branch_id, showAllBranches]);

  const loading = fetchState?.key !== fetchKey;
  const sessions = fetchState?.key === fetchKey ? fetchState.sessions : [];
  const error = submitError ?? (fetchState?.key === fetchKey ? fetchState.error : null);

  async function book(sessionId: string) {
    setBusyId(sessionId);
    setSubmitError(null);
    try {
      const updated = await apiSend<StudioLead>("POST", `/leads/${lead.id}/trial`, {
        session_id: sessionId,
        notes: notes.trim() || null,
      });
      onBooked(updated);
      startTransition(() => router.refresh());
    } catch (err) {
      setSubmitError(msg(err));
    } finally {
      setBusyId(null);
    }
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="trial-modal-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4"
    >
      <div className="panel flex max-h-[90dvh] w-full max-w-xl flex-col gap-4 overflow-y-auto p-5 sm:p-6">
        <div className="flex items-start justify-between gap-3">
          <div>
            <h2 id="trial-modal-title" className="h-section m-0">
              Book trial for {lead.name}
            </h2>
            <p className="muted m-0 mt-1 text-sm">
              Choose an upcoming class meeting over the next 14 days. Attendance can be marked on the class sheet.
            </p>
          </div>
          <button type="button" className="btn btn-quiet min-h-[40px]" onClick={onClose}>
            Close
          </button>
        </div>

        {lead.branch_id ? (
          <label className="inline-flex min-h-[40px] cursor-pointer items-center gap-2 text-sm font-medium">
            <input
              type="checkbox"
              checked={showAllBranches}
              onChange={(e) => setShowAllBranches(e.target.checked)}
            />
            Show classes across all branches
          </label>
        ) : null}

        <div>
          <label htmlFor="trial-notes" className="field-label">
            Trial note (optional)
          </label>
          <input
            id="trial-notes"
            type="text"
            className="field"
            maxLength={500}
            value={notes}
            placeholder="Shoe size, song request, parent attending"
            onChange={(e) => setNotes(e.target.value)}
          />
        </div>

        {error ? (
          <p role="alert" className="field-error m-0">
            {error}
          </p>
        ) : null}

        {loading ? (
          <p className="soft m-0 text-sm">Loading upcoming classes…</p>
        ) : sessions.length === 0 ? (
          <p className="soft m-0 text-sm">
            No upcoming scheduled classes found. Add classes or check weekly schedule first.
          </p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {sessions.map((s) => {
              const full = s.capacity !== null && s.spots_taken >= s.capacity;
              const spotsText =
                s.capacity === null
                  ? "Open capacity"
                  : full
                    ? "Full"
                    : `${Math.max(0, s.capacity - s.spots_taken)} spots left`;
              return (
                <li key={s.id} className="row flex flex-wrap items-center justify-between gap-3 p-3">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-bold">{s.batch_name}</span>
                      {s.style ? <span className="tag tag-quiet">{s.style}</span> : null}
                      <span className={`tag ${full ? "tag-attn" : "tag-good"}`}>{spotsText}</span>
                    </div>
                    <p className="muted m-0 mt-1 text-sm">
                      {formatDate(s.on_date)} · {s.starts_at}–{s.ends_at} · {s.branch_name}
                      {s.instructor_name ? ` · ${s.instructor_name}` : ""}
                    </p>
                  </div>
                  <button
                    type="button"
                    className="btn btn-primary min-h-[40px] text-sm"
                    disabled={full || busyId === s.id}
                    onClick={() => void book(s.id)}
                  >
                    {busyId === s.id ? "Booking…" : "Book trial"}
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </div>
  );
}

export function LeadEditModal({
  lead,
  branches,
  onClose,
  onSaved,
}: {
  lead: StudioLead;
  branches: Branch[];
  onClose: () => void;
  onSaved: (updated: StudioLead) => void;
}) {
  const router = useRouter();
  const [name, setName] = useState(lead.name);
  const [opportunityName, setOpportunityName] = useState(lead.opportunity_name ?? "");
  const [phone, setPhone] = useState(lead.phone ?? "");
  const [email, setEmail] = useState(lead.email ?? "");
  const [society, setSociety] = useState(lead.society ?? "");
  const [style, setStyle] = useState(lead.interested_style ?? "");
  const [sourceTag, setSourceTag] = useState(lead.source_tag ?? "");
  const [branchId, setBranchId] = useState(lead.branch_id ?? "");
  const [priority, setPriority] = useState(lead.priority);
  const [revenueRupees, setRevenueRupees] = useState(
    lead.expected_revenue_paise !== null ? String(Math.round(lead.expected_revenue_paise / 100)) : "",
  );
  const [status, setStatus] = useState<LeadStatus>(lead.status);
  const [notes, setNotes] = useState(lead.notes ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function save(e: FormEvent) {
    e.preventDefault();
    if (!name.trim()) {
      setError("Name cannot be empty.");
      return;
    }
    const revTrimmed = revenueRupees.trim();
    const revNum = revTrimmed ? Number(revTrimmed) : null;
    if (revNum !== null && (!Number.isFinite(revNum) || revNum < 0)) {
      setError("Expected revenue must be 0 or higher.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const updated = await apiSend<StudioLead>("PATCH", `/leads/${lead.id}`, {
        name: name.trim(),
        opportunity_name: opportunityName.trim(),
        phone: phone.trim(),
        email: email.trim(),
        society: society.trim(),
        interested_style: style.trim(),
        source_tag: sourceTag.trim(),
        branch_id: branchId || null,
        clear_branch: !branchId,
        priority,
        expected_revenue_paise: revNum !== null ? Math.round(revNum * 100) : null,
        clear_expected_revenue: revNum === null,
        notes: notes.trim(),
        ...(lead.status !== "converted" ? { status } : {}),
      });
      onSaved(updated);
      startTransition(() => router.refresh());
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="edit-lead-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4"
    >
      <form
        onSubmit={save}
        noValidate
        className="panel flex max-h-[90dvh] w-full max-w-xl flex-col gap-3 overflow-y-auto p-5 sm:p-6"
      >
        <div className="flex items-start justify-between gap-3">
          <h2 id="edit-lead-title" className="h-section m-0">
            Edit inquiry
          </h2>
          <button type="button" className="btn btn-quiet min-h-[40px]" onClick={onClose}>
            Close
          </button>
        </div>

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div>
            <label htmlFor="edit-name" className="field-label">
              Contact name
            </label>
            <input id="edit-name" className="field" value={name} maxLength={120} onChange={(e) => setName(e.target.value)} />
          </div>
          <div>
            <label htmlFor="edit-opp" className="field-label">
              Opportunity name
            </label>
            <input
              id="edit-opp"
              className="field"
              value={opportunityName}
              maxLength={120}
              onChange={(e) => setOpportunityName(e.target.value)}
            />
          </div>
          <div>
            <label htmlFor="edit-phone" className="field-label">
              Mobile number
            </label>
            <input id="edit-phone" type="tel" className="field" value={phone} maxLength={32} onChange={(e) => setPhone(e.target.value)} />
          </div>
          <div>
            <label htmlFor="edit-email" className="field-label">
              Email
            </label>
            <input id="edit-email" type="email" className="field" value={email} maxLength={160} onChange={(e) => setEmail(e.target.value)} />
          </div>
          <div>
            <label htmlFor="edit-society" className="field-label">
              Residential society
            </label>
            <input id="edit-society" className="field" value={society} maxLength={120} onChange={(e) => setSociety(e.target.value)} />
          </div>
          <div>
            <label htmlFor="edit-style" className="field-label">
              Dance style
            </label>
            <input id="edit-style" className="field" value={style} maxLength={80} onChange={(e) => setStyle(e.target.value)} />
          </div>
          <div>
            <label htmlFor="edit-rev" className="field-label">
              Expected revenue (₹)
            </label>
            <input
              id="edit-rev"
              type="number"
              min={0}
              className="field"
              value={revenueRupees}
              onChange={(e) => setRevenueRupees(e.target.value)}
            />
          </div>
          <div>
            <label htmlFor="edit-priority" className="field-label">
              Priority rating
            </label>
            <select
              id="edit-priority"
              className="select w-full"
              style={{ minHeight: 46 }}
              value={priority}
              onChange={(e) => setPriority(Number(e.target.value))}
            >
              {[1, 2, 3, 4, 5].map((p) => (
                <option key={p} value={p}>
                  {p}/5 · {priorityStars(p)}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label htmlFor="edit-branch" className="field-label">
              Preferred branch
            </label>
            <select
              id="edit-branch"
              className="select w-full"
              style={{ minHeight: 46 }}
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
          <div>
            <label htmlFor="edit-tag" className="field-label">
              Source tag
            </label>
            <input id="edit-tag" className="field" value={sourceTag} maxLength={80} onChange={(e) => setSourceTag(e.target.value)} />
          </div>
          {lead.status !== "converted" ? (
            <div className="sm:col-span-2">
              <label htmlFor="edit-stage" className="field-label">
                Pipeline stage
              </label>
              <select
                id="edit-stage"
                className="select w-full"
                style={{ minHeight: 46 }}
                value={status}
                onChange={(e) => setStatus(e.target.value as LeadStatus)}
              >
                {KANBAN_STAGES.filter((s) => s.status !== "converted").map((s) => (
                  <option key={s.status} value={s.status}>
                    {s.title}
                  </option>
                ))}
              </select>
            </div>
          ) : null}
          <div className="sm:col-span-2">
            <label htmlFor="edit-notes" className="field-label">
              Notes
            </label>
            <textarea
              id="edit-notes"
              className="field min-h-[72px]"
              value={notes}
              maxLength={500}
              onChange={(e) => setNotes(e.target.value)}
            />
          </div>
        </div>

        {error ? (
          <p role="alert" className="field-error m-0">
            {error}
          </p>
        ) : null}

        <div className="flex flex-wrap gap-2">
          <button type="submit" className="btn btn-primary min-h-[44px]" disabled={busy}>
            {busy ? "Saving…" : "Save changes"}
          </button>
          <button type="button" className="btn btn-quiet min-h-[44px]" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </div>
  );
}

function ConvertLeadModal({
  lead,
  branches,
  onClose,
  onConverted,
}: {
  lead: StudioLead;
  branches: Branch[];
  onClose: () => void;
  onConverted: (updated: StudioLead) => void;
}) {
  const router = useRouter();
  const [branchId, setBranchId] = useState(lead.branch_id ?? branches[0]?.id ?? "");
  const [phone, setPhone] = useState(lead.phone ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function confirm(e: FormEvent) {
    e.preventDefault();
    if (!lead.phone && !phone.trim()) {
      setError("Enter a 10-digit mobile number to enroll this student.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const updated = await apiSend<StudioLead>("POST", `/leads/${lead.id}/convert`, {
        branch_id: branchId || null,
        phone: !lead.phone ? phone.trim() : null,
      });
      onConverted(updated);
      startTransition(() => router.refresh());
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="convert-modal-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4"
    >
      <form onSubmit={confirm} noValidate className="panel flex w-full max-w-md flex-col gap-3 p-5 sm:p-6">
        <div className="flex items-start justify-between gap-2">
          <h2 id="convert-modal-title" className="h-section m-0">
            Confirm admission: {lead.name}
          </h2>
          <button type="button" className="btn btn-quiet min-h-[40px]" onClick={onClose}>
            Close
          </button>
        </div>
        <p className="soft m-0 text-sm">
          This creates an active student profile carrying over contact details, email, and residential society.
        </p>
        {branches.length > 0 ? (
          <div>
            <label htmlFor="conv-branch" className="field-label">
              Assign branch
            </label>
            <select
              id="conv-branch"
              className="select w-full"
              style={{ minHeight: 46 }}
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
          </div>
        ) : null}
        {!lead.phone ? (
          <div>
            <label htmlFor="conv-phone" className="field-label">
              Mobile number
            </label>
            <input
              id="conv-phone"
              type="tel"
              className="field"
              placeholder="10-digit mobile"
              value={phone}
              onChange={(e) => setPhone(e.target.value)}
            />
          </div>
        ) : null}
        {error ? (
          <p role="alert" className="field-error m-0">
            {error}
          </p>
        ) : null}
        <div className="flex flex-wrap gap-2">
          <button type="submit" className="btn btn-primary min-h-[44px]" disabled={busy}>
            {busy ? "Enrolling…" : "Confirm admission"}
          </button>
          <button type="button" className="btn btn-quiet min-h-[44px]" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </div>
  );
}

export function KanbanBoard({
  initialLeads,
  branches,
  studioName,
  canViewFinancials,
  canUseInbox = false,
}: {
  initialLeads: StudioLead[];
  branches: Branch[];
  studioName: string;
  canViewFinancials: boolean;
  canUseInbox?: boolean;
}) {
  const router = useRouter();
  const [leadOverride, setLeadOverride] = useState<{ base: StudioLead[]; items: StudioLead[] } | null>(null);
  const [mobileStage, setMobileStage] = useState<LeadStatus>("new");
  const [draggingId, setDraggingId] = useState<string | null>(null);
  const [dropStage, setDropStage] = useState<LeadStatus | null>(null);
  const [editingLead, setEditingLead] = useState<StudioLead | null>(null);
  const [trialLead, setTrialLead] = useState<StudioLead | null>(null);
  const [convertingLead, setConvertingLead] = useState<StudioLead | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [boardError, setBoardError] = useState<string | null>(null);

  const leads = leadOverride?.base === initialLeads ? leadOverride.items : initialLeads;

  function setLeads(updater: (prev: StudioLead[]) => StudioLead[]) {
    setLeadOverride((cur) => {
      const current = cur?.base === initialLeads ? cur.items : initialLeads;
      return { base: initialLeads, items: updater(current) };
    });
  }

  const branchName = useMemo(() => {
    const m = new Map<string, string>();
    for (const b of branches) m.set(b.id, b.name);
    return m;
  }, [branches]);

  const grouped = useMemo(() => groupLeadsByStage(leads), [leads]);

  function replaceLead(updated: StudioLead) {
    setLeads((prev) => prev.map((l) => (l.id === updated.id ? updated : l)));
  }

  async function moveLeadTo(lead: StudioLead, targetStatus: LeadStatus) {
    if (targetStatus === "converted") {
      setConvertingLead(lead);
      return;
    }
    if (!canDragToStage(lead.status, targetStatus)) return;
    setBusyId(lead.id);
    setBoardError(null);
    const optimistic = { ...lead, status: targetStatus };
    replaceLead(optimistic);
    try {
      const updated = await apiSend<StudioLead>("PATCH", `/leads/${lead.id}`, { status: targetStatus });
      replaceLead(updated);
      startTransition(() => router.refresh());
    } catch (err) {
      replaceLead(lead);
      setBoardError(msg(err));
    } finally {
      setBusyId(null);
    }
  }

  function handleDrop(e: DragEvent<HTMLElement>, targetStage: LeadStatus) {
    e.preventDefault();
    setDropStage(null);
    const id = draggingId || e.dataTransfer.getData("text/plain");
    setDraggingId(null);
    if (!id) return;
    const lead = leads.find((l) => l.id === id);
    if (!lead || lead.status === targetStage || lead.status === "converted") return;
    void moveLeadTo(lead, targetStage);
  }

  function renderCard(lead: StudioLead) {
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

    return (
      <article
        key={lead.id}
        draggable={lead.status !== "converted"}
        onDragStart={(e) => {
          setDraggingId(lead.id);
          e.dataTransfer.setData("text/plain", lead.id);
        }}
        onDragEnd={() => {
          setDraggingId(null);
          setDropStage(null);
        }}
        className="row flex flex-col gap-2 rounded-xl p-3.5 xl:p-2.5"
      >
        <div className="flex flex-col gap-1">
          <div className="flex flex-wrap items-start justify-between gap-1">
            <span className="text-sm font-bold leading-snug break-words xl:text-xs">{lead.name}</span>
            <span className="text-xs font-semibold" title={`Priority ${lead.priority}/5`}>
              {priorityStars(lead.priority)}
            </span>
          </div>
          {lead.opportunity_name ? (
            <p className="soft m-0 text-xs leading-snug break-words">{lead.opportunity_name}</p>
          ) : null}
        </div>

        <div className="flex flex-wrap gap-1">
          <span className="tag tag-quiet">{LEAD_SOURCE_LABEL[lead.source]}</span>
          {lead.do_not_call ? <span className="tag tag-attn">DND</span> : null}
          {lead.expected_revenue_paise !== null ? (
            <span className="tag tag-good">{formatRupees(lead.expected_revenue_paise)}</span>
          ) : null}
        </div>

        <p className="muted m-0 text-xs leading-snug break-words">
          {[
            lead.interested_style,
            lead.society,
            lead.branch_id ? branchName.get(lead.branch_id) : null,
            lead.phone ? formatPhone(lead.phone) : lead.email,
          ]
            .filter(Boolean)
            .join(" · ")}
        </p>

        {lead.trial_session_id ? (
          <p className="accent-text m-0 text-xs font-semibold leading-snug break-words">
            Trial: {lead.trial_session_date ? formatDate(lead.trial_session_date) : ""} {lead.trial_starts_at ?? ""}{" "}
            {lead.trial_class_name ? `· ${lead.trial_class_name}` : ""}
            {lead.trial_outcome ? ` (${lead.trial_outcome === "attended" ? "Attended" : lead.trial_outcome === "no_show" ? "No-show" : "Booked"})` : ""}
          </p>
        ) : null}

        {lead.converted_student_id ? (
          <Link href={`/students/${lead.converted_student_id}`} className="text-xs font-semibold underline">
            Open student →
          </Link>
        ) : null}

        <div className="flex flex-wrap items-center gap-1.5 pt-1">
          <button
            type="button"
            className="btn btn-quiet min-h-[40px] px-3 text-sm xl:px-2 xl:text-xs"
            onClick={() => setEditingLead(lead)}
          >
            Edit
          </button>
          {lead.status !== "converted" && lead.status !== "lost" ? (
            <button
              type="button"
              className="btn btn-quiet min-h-[40px] px-3 text-sm xl:px-2 xl:text-xs"
              onClick={() => setTrialLead(lead)}
            >
              Book trial
            </button>
          ) : null}
          {lead.status !== "converted" ? (
            <button
              type="button"
              className="btn btn-primary min-h-[40px] px-3 text-sm xl:px-2 xl:text-xs"
              disabled={busyId === lead.id}
              onClick={() => setConvertingLead(lead)}
            >
              Admit
            </button>
          ) : null}
          {canUseInbox ? (
            <LeadMessagesButton
              leadId={lead.id}
              leadName={lead.name}
              hasPhone={Boolean(lead.phone)}
              hasIg={Boolean(lead.ig_user_id || lead.source === "instagram")}
            />
          ) : null}
          {canUseInbox && lead.phone && !lead.do_not_call && lead.status !== "lost" && lead.status !== "converted" ? (
            <ClickToCallButton leadId={lead.id} toPhone={lead.phone} compact />
          ) : null}
          {waUrl && lead.status !== "lost" && lead.status !== "converted" ? (
            <a
              href={waUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="btn btn-quiet min-h-[40px] px-3 text-sm xl:px-2 xl:text-xs"
            >
              WhatsApp
            </a>
          ) : null}
        </div>

        {lead.status !== "converted" ? (
          <select
            aria-label={`Move stage for ${lead.name}`}
            className="select w-full min-h-[40px] text-sm xl:text-xs"
            value={lead.status}
            disabled={busyId === lead.id}
            onChange={(e) => void moveLeadTo(lead, e.target.value as LeadStatus)}
          >
            {KANBAN_STAGES.map((st) => (
              <option key={st.status} value={st.status}>
                Stage: {st.title}
              </option>
            ))}
          </select>
        ) : null}
      </article>
    );
  }

  return (
    <div className="flex flex-col gap-3">
      {boardError ? (
        <p role="alert" className="field-error m-0">
          {boardError}
        </p>
      ) : null}

      {/* Phone & Tablet stage switcher (<1280px). Columns below are a single DOM tree so nothing is duplicated. */}
      <div role="tablist" aria-label="Pipeline stages" className="segmented max-w-full flex-wrap xl:hidden">
        {KANBAN_STAGES.map((stage) => {
          const count = grouped[stage.status].length;
          return (
            <button
              key={stage.status}
              type="button"
              role="tab"
              aria-selected={stage.status === mobileStage}
              aria-current={stage.status === mobileStage ? "page" : undefined}
              className="min-h-[40px]"
              onClick={() => setMobileStage(stage.status)}
            >
              {stage.shortTitle} ({count})
            </button>
          );
        })}
      </div>

      {/* Single 7-column Kanban DOM: one selected column visible on <1280px, all 7 left-to-right on >=1280px. */}
      <div className="grid grid-cols-1 gap-3 xl:grid-cols-7 xl:items-start xl:gap-2">
        {KANBAN_STAGES.map((stage) => {
          const items = grouped[stage.status];
          const isDropTarget = dropStage === stage.status;
          const activeMobile = stage.status === mobileStage;
          return (
            <section
              key={stage.status}
              aria-label={stage.title}
              onDragOver={(e) => {
                if (!draggingId) return;
                e.preventDefault();
                if (dropStage !== stage.status) setDropStage(stage.status);
              }}
              onDragLeave={() => {
                if (dropStage === stage.status) setDropStage(null);
              }}
              onDrop={(e) => handleDrop(e, stage.status)}
              className={`panel flex-col gap-2 transition-colors xl:flex xl:min-h-[260px] xl:p-2.5 ${
                activeMobile ? "flex p-4" : "hidden"
              } ${isDropTarget ? "ring-2 ring-(--accent)" : ""}`}
            >
              <header className="flex flex-col gap-1 border-b border-(--line) pb-2">
                <div className="flex items-start justify-between gap-1">
                  <h2 className="m-0 text-sm font-bold leading-tight xl:text-xs">{stage.title}</h2>
                  <StageHelp title={stage.title} description={stage.description} />
                </div>
                <div className="flex flex-wrap items-center gap-1">
                  <span className={`tag tag-${stage.tone}`}>{items.length}</span>
                  {canViewFinancials && stageRevenuePaise(items) > 0 ? (
                    <span className="text-xs font-semibold tabular-nums">{formatRupees(stageRevenuePaise(items))}</span>
                  ) : null}
                </div>
              </header>

              {stage.status === "new" ? (
                <ColumnQuickAdd
                  branches={branches}
                  onCreated={(created) => setLeads((prev) => [created, ...prev])}
                />
              ) : null}

              <div className="flex flex-col gap-2">
                {items.length === 0 ? (
                  <p className="muted m-0 py-3 text-center text-xs">Empty</p>
                ) : (
                  items.map((l) => renderCard(l))
                )}
              </div>
            </section>
          );
        })}
      </div>

      {editingLead ? (
        <LeadEditModal
          lead={editingLead}
          branches={branches}
          onClose={() => setEditingLead(null)}
          onSaved={(updated) => {
            replaceLead(updated);
            setEditingLead(null);
          }}
        />
      ) : null}

      {trialLead ? (
        <BookTrialModal
          lead={trialLead}
          onClose={() => setTrialLead(null)}
          onBooked={(updated) => {
            replaceLead(updated);
            setTrialLead(null);
          }}
        />
      ) : null}

      {convertingLead ? (
        <ConvertLeadModal
          lead={convertingLead}
          branches={branches}
          onClose={() => setConvertingLead(null)}
          onConverted={(updated) => {
            replaceLead(updated);
            setConvertingLead(null);
          }}
        />
      ) : null}
    </div>
  );
}

export function LeadAnalyticsPanel({ analytics }: { analytics: LeadAnalytics }) {
  const maxStage = Math.max(1, ...analytics.stages.map((s) => s.count));

  return (
    <div className="flex flex-col gap-4">
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <div className="panel p-4">
          <p className="muted m-0 text-xs font-semibold uppercase tracking-wide">Total inquiries</p>
          <p className="stat-value m-0 mt-1">{analytics.total_leads}</p>
          <p className="muted m-0 mt-1 text-xs">Last 90 days</p>
        </div>
        <div className="panel p-4">
          <p className="muted m-0 text-xs font-semibold uppercase tracking-wide">Open pipeline</p>
          <p className="stat-value m-0 mt-1">{analytics.open_leads}</p>
          <p className="muted m-0 mt-1 text-xs">{analytics.lost_leads} marked lost</p>
        </div>
        <div className="panel p-4">
          <p className="muted m-0 text-xs font-semibold uppercase tracking-wide">Admission conversion</p>
          <p className="stat-value m-0 mt-1">{analytics.conversion_rate_percent}%</p>
          <p className="muted m-0 mt-1 text-xs">{analytics.converted_leads} enrolled</p>
        </div>
        {analytics.total_open_pipeline_paise !== null ? (
          <div className="panel p-4">
            <p className="muted m-0 text-xs font-semibold uppercase tracking-wide">Expected open ₹</p>
            <p className="stat-value m-0 mt-1">{formatRupees(analytics.total_open_pipeline_paise)}</p>
            <p className="muted m-0 mt-1 text-xs">
              Won: {formatRupees(analytics.won_revenue_paise ?? 0)}
            </p>
          </div>
        ) : null}
      </div>

      <section className="panel flex flex-col gap-3 p-5 sm:p-6">
        <h2 className="h-section m-0">7-stage funnel breakdown</h2>
        <div className="flex flex-col gap-2.5">
          {analytics.stages.map((st) => {
            const pct = Math.round((st.count / maxStage) * 100);
            return (
              <div key={st.status} className="flex flex-col gap-1">
                <div className="flex flex-wrap items-center justify-between gap-2 text-sm">
                  <span className="font-semibold">{LEAD_STATUS_LABEL[st.status]}</span>
                  <span className="tabular-nums">
                    {st.count} {st.count === 1 ? "lead" : "leads"}
                    {st.expected_revenue_paise !== null ? ` · ${formatRupees(st.expected_revenue_paise)}` : ""}
                  </span>
                </div>
                <div className="h-2.5 w-full rounded-full bg-(--track)">
                  <div className="h-2.5 rounded-full bg-(--accent)" style={{ width: `${pct}%` }} />
                </div>
              </div>
            );
          })}
        </div>
      </section>

      <section className="panel flex flex-col gap-3 p-5 sm:p-6">
        <h2 className="h-section m-0">Lead attribution by source</h2>
        {analytics.sources.length === 0 ? (
          <p className="soft m-0 text-sm">No leads captured in this period yet.</p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full border-collapse text-left text-sm">
              <thead>
                <tr className="border-b border-(--line) text-xs uppercase tracking-wide text-(--muted)">
                  <th className="py-2 pr-3">Source</th>
                  <th className="px-3 py-2">Leads</th>
                  <th className="px-3 py-2">Admissions</th>
                  {analytics.total_open_pipeline_paise !== null ? <th className="py-2 pl-3">Pipeline ₹</th> : null}
                </tr>
              </thead>
              <tbody>
                {analytics.sources.map((src) => (
                  <tr key={src.source} className="border-b border-(--line) last:border-0">
                    <td className="py-2.5 pr-3 font-semibold">{LEAD_SOURCE_LABEL[src.source]}</td>
                    <td className="px-3 py-2.5 tabular-nums">{src.count}</td>
                    <td className="px-3 py-2.5 tabular-nums">{src.converted_count}</td>
                    {analytics.total_open_pipeline_paise !== null ? (
                      <td className="py-2.5 pl-3 tabular-nums">
                        {formatRupees(src.expected_revenue_paise ?? 0)}
                      </td>
                    ) : null}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </div>
  );
}
