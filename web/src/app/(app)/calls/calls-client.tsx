"use client";

import { useRouter } from "next/navigation";
import { startTransition, useEffect, useState, type FormEvent } from "react";

import { Icon } from "@/components/icons";
import { SectionHeader } from "@/components/ui";
import { ApiError, apiSend } from "@/lib/api-client";
import { CALL_DISPOSITIONS, callChannelLabel, campaignProgressPct, dispositionBadgeTone } from "@/lib/calls";
import { formatPhone } from "@/lib/format";
import type {
  CallCampaign,
  CallLog,
  CampaignAction,
  CampaignPreview,
  LeadSource,
  LeadStatus,
} from "@/lib/types";

const STAGE_OPTIONS: { status: LeadStatus; label: string }[] = [
  { status: "new", label: "New Enquiry" },
  { status: "qualified", label: "Qualified" },
  { status: "trial_booked", label: "Trial Booked" },
  { status: "trial_attended", label: "Trial Attended" },
  { status: "follow_up", label: "Follow Up" },
];

const SOURCE_OPTIONS: { source: LeadSource; label: string }[] = [
  { source: "whatsapp", label: "WhatsApp" },
  { source: "instagram", label: "Instagram" },
  { source: "call", label: "Phone call" },
  { source: "form", label: "Website" },
  { source: "meta_lead_ad", label: "Meta Lead Ad" },
  { source: "walk_in", label: "Walk-in" },
  { source: "email", label: "Email" },
];

function msg(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Try again.";
}

export function CallsClient({
  initialCampaigns,
  initialLogs,
  branches,
}: {
  initialCampaigns: CallCampaign[];
  initialLogs: CallLog[];
  branches: { id: string; name: string }[];
}) {
  const router = useRouter();
  const hasRunningCampaign = initialCampaigns.some((c) => c.status === "running");

  useEffect(() => {
    if (!hasRunningCampaign) return;
    const id = setInterval(() => {
      startTransition(() => router.refresh());
    }, 4_000);
    return () => clearInterval(id);
  }, [hasRunningCampaign, router]);

  // Quick Dialer state
  const [dialPhone, setDialPhone] = useState("");
  const [agentPhone, setAgentPhone] = useState("");
  const [dialBusy, setDialBusy] = useState(false);
  const [dialStatus, setDialStatus] = useState<string | null>(null);
  const [dialError, setDialError] = useState<string | null>(null);

  // Campaign Builder state
  const [campName, setCampName] = useState("");
  const [selectedStages, setSelectedStages] = useState<LeadStatus[]>([]);
  const [branchId, setBranchId] = useState("");
  const [source, setSource] = useState<"" | LeadSource>("");
  const [q, setQ] = useState("");
  const [limit, setLimit] = useState(3000);
  const [cpm, setCpm] = useState(30);
  const [campAgentPhone, setCampAgentPhone] = useState("");
  const [preview, setPreview] = useState<CampaignPreview | null>(null);
  const [campBusy, setCampBusy] = useState(false);
  const [campNotice, setCampNotice] = useState<string | null>(null);
  const [campError, setCampError] = useState<string | null>(null);
  const [actionBusyId, setActionBusyId] = useState<string | null>(null);

  // Call Log editor state
  const [logEdits, setLogEdits] = useState<Record<string, { disposition: string; notes: string }>>({});
  const [logBusyId, setLogBusyId] = useState<string | null>(null);
  const [logError, setLogError] = useState<string | null>(null);

  function toggleStage(st: LeadStatus) {
    setSelectedStages((prev) => (prev.includes(st) ? prev.filter((s) => s !== st) : [...prev, st]));
  }

  function currentFilter() {
    return {
      statuses: selectedStages.length > 0 ? selectedStages : undefined,
      branch_id: branchId || undefined,
      source: source || undefined,
      q: q.trim() || undefined,
      limit,
    };
  }

  async function onQuickDial(e: FormEvent) {
    e.preventDefault();
    if (!dialPhone.trim()) {
      setDialError("Enter a 10-digit mobile number or E.164 phone.");
      return;
    }
    setDialBusy(true);
    setDialError(null);
    setDialStatus(null);
    try {
      const log = await apiSend<CallLog>("POST", "/calls/dial", {
        to_phone: dialPhone.trim(),
        agent_phone: agentPhone.trim() || null,
      });
      setDialStatus(`Call logged (${log.status}) to ${log.to_phone ?? dialPhone.trim()}`);
      setDialPhone("");
      window.dispatchEvent(new Event("ncrm:calls-changed"));
      startTransition(() => router.refresh());
    } catch (err) {
      setDialError(msg(err));
    } finally {
      setDialBusy(false);
    }
  }

  async function previewAudience() {
    setCampBusy(true);
    setCampError(null);
    setCampNotice(null);
    try {
      const res = await apiSend<CampaignPreview>("POST", "/calls/campaigns/preview", currentFilter());
      setPreview(res);
    } catch (err) {
      setCampError(msg(err));
    } finally {
      setCampBusy(false);
    }
  }

  async function createCampaign(startImmediately: boolean) {
    if (!campName.trim()) {
      setCampError("Enter a campaign name.");
      return;
    }
    setCampBusy(true);
    setCampError(null);
    setCampNotice(null);
    try {
      const created = await apiSend<CallCampaign>("POST", "/calls/campaigns", {
        name: campName.trim(),
        filter: currentFilter(),
        calls_per_minute: cpm,
        agent_phone: campAgentPhone.trim() || null,
        start_immediately: startImmediately,
      });
      setCampName("");
      setPreview(null);
      setCampNotice(
        `Campaign "${created.name}" queued ${created.total_items} leads (${created.status}).`,
      );
      startTransition(() => router.refresh());
    } catch (err) {
      setCampError(msg(err));
    } finally {
      setCampBusy(false);
    }
  }

  async function controlCampaign(id: string, action: CampaignAction) {
    setActionBusyId(id);
    setCampError(null);
    try {
      await apiSend<CallCampaign>("POST", `/calls/campaigns/${id}/action`, { action });
      startTransition(() => router.refresh());
    } catch (err) {
      setCampError(msg(err));
    } finally {
      setActionBusyId(null);
    }
  }

  async function saveLog(log: CallLog, markDnd = false) {
    const draft = logEdits[log.id];
    const disposition = markDnd
      ? "Do Not Call"
      : (draft?.disposition ?? log.disposition ?? "Callback");
    const notes = draft?.notes ?? log.notes ?? "";
    setLogBusyId(log.id);
    setLogError(null);
    try {
      await apiSend<CallLog>("PATCH", `/calls/logs/${log.id}`, {
        disposition,
        notes: notes.trim() || null,
        mark_do_not_call: markDnd || disposition === "Do Not Call",
        status: log.status === "ringing" ? "completed" : undefined,
      });
      window.dispatchEvent(new Event("ncrm:calls-changed"));
      startTransition(() => router.refresh());
    } catch (err) {
      setLogError(msg(err));
    } finally {
      setLogBusyId(null);
    }
  }

  return (
    <div className="flex flex-col gap-[18px]">
      <div className="grid grid-cols-1 gap-[18px] lg:grid-cols-5">
        <section
          aria-labelledby="dialer-title"
          className="panel flex flex-col gap-3 p-5 sm:p-6 lg:col-span-2"
        >
          <SectionHeader
            id="dialer-title"
            title="Click-to-call dialer"
            aside="Bridge any phone number through the studio telephony provider."
          />
          <form onSubmit={(e) => void onQuickDial(e)} className="flex flex-col gap-3">
            <label className="flex flex-col gap-1">
              <span className="text-sm font-semibold">Recipient phone</span>
              <input
                aria-label="Recipient phone"
                className="field"
                placeholder="9811199999 or +919811199999"
                value={dialPhone}
                onChange={(e) => setDialPhone(e.target.value)}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-sm font-semibold">Agent callback phone (optional)</span>
              <input
                aria-label="Agent callback phone"
                className="field"
                placeholder="Uses logged-in staff phone by default"
                value={agentPhone}
                onChange={(e) => setAgentPhone(e.target.value)}
              />
            </label>
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="submit"
                className="btn btn-primary min-h-[44px]"
                disabled={dialBusy}
              >
                <Icon name="phone" size={16} />
                {dialBusy ? "Dialing…" : "Dial now"}
              </button>
              {dialStatus ? (
                <span role="status" className="tag tag-good text-xs">
                  {dialStatus}
                </span>
              ) : null}
            </div>
            {dialError ? (
              <p role="alert" className="field-error m-0 text-sm">
                {dialError}
              </p>
            ) : null}
          </form>
        </section>

        <section
          aria-labelledby="campaign-builder-title"
          className="panel flex flex-col gap-3 p-5 sm:p-6 lg:col-span-3"
        >
          <SectionHeader
            id="campaign-builder-title"
            title="Bulk outbound campaign"
            aside="Filter up to 5,000 leads (Do Not Call and Lost leads excluded automatically)."
          />
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <label className="flex flex-col gap-1 sm:col-span-2">
              <span className="text-sm font-semibold">Campaign name</span>
              <input
                aria-label="Campaign name"
                className="field"
                maxLength={120}
                placeholder="e.g. Q4 Supertech Societies Follow-Up"
                value={campName}
                onChange={(e) => setCampName(e.target.value)}
              />
            </label>

            <div className="flex flex-col gap-1 sm:col-span-2">
              <span className="text-sm font-semibold">Lead stages (leave empty for all open)</span>
              <div className="flex flex-wrap gap-1.5">
                {STAGE_OPTIONS.map((st) => {
                  const active = selectedStages.includes(st.status);
                  return (
                    <button
                      key={st.status}
                      type="button"
                      aria-pressed={active}
                      className={`btn min-h-[40px] px-3 text-xs ${active ? "btn-primary" : "btn-ghost"}`}
                      onClick={() => toggleStage(st.status)}
                    >
                      {st.label}
                    </button>
                  );
                })}
              </div>
            </div>

            <label className="flex flex-col gap-1">
              <span className="text-sm font-semibold">Branch</span>
              <select
                aria-label="Filter campaign by branch"
                className="select"
                value={branchId}
                onChange={(e) => setBranchId(e.target.value)}
              >
                <option value="">All branches</option>
                {branches.map((b) => (
                  <option key={b.id} value={b.id}>
                    {b.name}
                  </option>
                ))}
              </select>
            </label>

            <label className="flex flex-col gap-1">
              <span className="text-sm font-semibold">Lead source</span>
              <select
                aria-label="Filter campaign by source"
                className="select"
                value={source}
                onChange={(e) => setSource(e.target.value as "" | LeadSource)}
              >
                <option value="">All sources</option>
                {SOURCE_OPTIONS.map((s) => (
                  <option key={s.source} value={s.source}>
                    {s.label}
                  </option>
                ))}
              </select>
            </label>

            <label className="flex flex-col gap-1">
              <span className="text-sm font-semibold">Search name / society</span>
              <input
                aria-label="Filter campaign search query"
                className="field"
                placeholder="Supertech, Aditi, etc."
                value={q}
                onChange={(e) => setQ(e.target.value)}
              />
            </label>

            <div className="grid grid-cols-2 gap-2">
              <label className="flex flex-col gap-1">
                <span className="text-sm font-semibold">Max leads</span>
                <select
                  aria-label="Max leads in campaign"
                  className="select"
                  value={String(limit)}
                  onChange={(e) => setLimit(Number(e.target.value))}
                >
                  <option value="100">100</option>
                  <option value="500">500</option>
                  <option value="1000">1,000</option>
                  <option value="3000">3,000</option>
                  <option value="5000">5,000</option>
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-sm font-semibold">Calls/min</span>
                <select
                  aria-label="Calls per minute pace"
                  className="select"
                  value={String(cpm)}
                  onChange={(e) => setCpm(Number(e.target.value))}
                >
                  <option value="10">10 / min</option>
                  <option value="20">20 / min</option>
                  <option value="30">30 / min</option>
                  <option value="60">60 / min</option>
                </select>
              </label>
            </div>

            <label className="flex flex-col gap-1 sm:col-span-2">
              <span className="text-sm font-semibold">Agent callback phone (optional)</span>
              <input
                aria-label="Campaign agent phone"
                className="field"
                placeholder="Defaults to owner or studio caller ID"
                value={campAgentPhone}
                onChange={(e) => setCampAgentPhone(e.target.value)}
              />
            </label>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              className="btn btn-ghost min-h-[44px]"
              disabled={campBusy}
              onClick={() => void previewAudience()}
            >
              Preview audience
            </button>
            <button
              type="button"
              className="btn btn-primary min-h-[44px]"
              disabled={campBusy}
              onClick={() => void createCampaign(true)}
            >
              Create &amp; start
            </button>
            <button
              type="button"
              className="btn btn-quiet min-h-[44px]"
              disabled={campBusy}
              onClick={() => void createCampaign(false)}
            >
              Save draft
            </button>
          </div>

          {preview ? (
            <div className="row flex flex-col gap-2 p-3 text-sm">
              <div className="font-bold">
                Matched {preview.matched_count.toLocaleString("en-IN")} callable{" "}
                {preview.matched_count === 1 ? "lead" : "leads"}
              </div>
              {preview.sample.length > 0 ? (
                <div className="flex flex-wrap gap-1.5">
                  {preview.sample.slice(0, 8).map((s) => (
                    <span key={s.lead_id} className="tag tag-quiet text-xs">
                      {s.name} ({formatPhone(s.phone)})
                    </span>
                  ))}
                </div>
              ) : (
                <p className="muted m-0 text-xs">No callable leads matched those filters.</p>
              )}
            </div>
          ) : null}

          {campNotice ? (
            <p role="status" className="good-text m-0 text-sm font-semibold">
              {campNotice}
            </p>
          ) : null}
          {campError ? (
            <p role="alert" className="field-error m-0 text-sm">
              {campError}
            </p>
          ) : null}
        </section>
      </div>

      <section aria-labelledby="campaigns-list-title" className="panel flex flex-col gap-3 p-5 sm:p-6">
        <SectionHeader
          id="campaigns-list-title"
          title="Outbound campaigns"
          aside="Background worker paces batches safely across concurrent servers."
        />
        {initialCampaigns.length === 0 ? (
          <p className="soft m-0 text-sm">
            No calling campaigns created yet. Build a filtered lead campaign above.
          </p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-2.5 p-0">
            {initialCampaigns.map((c) => {
              const pct = campaignProgressPct(c.total_items, c.completed_items);
              const busy = actionBusyId === c.id;
              return (
                <li key={c.id} className="row flex flex-col gap-2.5 p-4">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <strong className="text-base">{c.name}</strong>
                        <span className={`tag tag-${dispositionBadgeTone(c.status)}`}>
                          {c.status}
                        </span>
                      </div>
                      <p className="caption m-0 mt-0.5 tabular-nums">
                        {c.completed_items.toLocaleString("en-IN")} of{" "}
                        {c.total_items.toLocaleString("en-IN")} processed ({pct}%) ·{" "}
                        {c.answered_items} answered · {c.failed_items} failed ·{" "}
                        {c.calls_per_minute} calls/min
                      </p>
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {c.status === "draft" ? (
                        <button
                          type="button"
                          className="btn btn-primary min-h-[40px] text-sm"
                          disabled={busy}
                          onClick={() => void controlCampaign(c.id, "start")}
                        >
                          Start
                        </button>
                      ) : null}
                      {c.status === "running" ? (
                        <button
                          type="button"
                          className="btn btn-ghost min-h-[40px] text-sm"
                          disabled={busy}
                          onClick={() => void controlCampaign(c.id, "pause")}
                        >
                          Pause
                        </button>
                      ) : null}
                      {c.status === "paused" ? (
                        <button
                          type="button"
                          className="btn btn-primary min-h-[40px] text-sm"
                          disabled={busy}
                          onClick={() => void controlCampaign(c.id, "resume")}
                        >
                          Resume
                        </button>
                      ) : null}
                      {c.status !== "completed" && c.status !== "cancelled" ? (
                        <button
                          type="button"
                          className="btn btn-quiet min-h-[40px] text-sm"
                          disabled={busy}
                          onClick={() => void controlCampaign(c.id, "cancel")}
                        >
                          Cancel
                        </button>
                      ) : null}
                    </div>
                  </div>
                  <div
                    aria-label={`${c.name} progress ${pct}%`}
                    className="h-2.5 w-full overflow-hidden rounded-full bg-[var(--track)]"
                  >
                    <div
                      className="h-full bg-[var(--accent)] transition-all"
                      style={{ width: `${pct}%` }}
                    />
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      <section aria-labelledby="call-logs-title" className="panel flex flex-col gap-3 p-5 sm:p-6">
        <SectionHeader
          id="call-logs-title"
          title="Call logs & dispositions"
          aside="Log outcomes or mark Do Not Call to protect leads from future campaigns."
        />
        {logError ? (
          <p role="alert" className="field-error m-0 text-sm">
            {logError}
          </p>
        ) : null}
        {initialLogs.length === 0 ? (
          <p className="soft m-0 text-sm">No calls recorded yet.</p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-2.5 p-0">
            {initialLogs.map((log) => {
              const displayPhone =
                log.direction === "inbound" ? log.from_phone : log.to_phone;
              const draft = logEdits[log.id];
              const dispVal = draft?.disposition ?? log.disposition ?? "Callback";
              const notesVal = draft?.notes ?? log.notes ?? "";
              const saving = logBusyId === log.id;

              return (
                <li
                  key={log.id}
                  className="row grid grid-cols-1 gap-3 p-4 lg:grid-cols-12 lg:items-center"
                >
                  <div className="min-w-0 lg:col-span-5">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="tag tag-quiet text-xs">
                        {log.direction === "inbound" ? "Inbound" : "Outbound"} ·{" "}
                        {callChannelLabel(log.channel)}
                      </span>
                      <span className={`tag tag-${dispositionBadgeTone(log.status)} text-xs`}>
                        {log.status}
                      </span>
                      {log.disposition ? (
                        <span className={`tag tag-${dispositionBadgeTone(log.disposition)} text-xs`}>
                          {log.disposition}
                        </span>
                      ) : null}
                    </div>
                    <div className="mt-1 font-bold">
                      {log.caller_name ?? (displayPhone ? formatPhone(displayPhone) : "Unknown")}
                      {log.caller_name && displayPhone ? (
                        <span className="muted ml-2 text-sm font-normal tabular-nums">
                          {formatPhone(displayPhone)}
                        </span>
                      ) : null}
                    </div>
                  </div>

                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:col-span-5">
                    <select
                      aria-label={`Disposition for call ${log.id}`}
                      className="select min-h-[40px] text-sm"
                      value={dispVal}
                      onChange={(e) =>
                        setLogEdits((prev) => ({
                          ...prev,
                          [log.id]: { disposition: e.target.value, notes: notesVal },
                        }))
                      }
                    >
                      {CALL_DISPOSITIONS.map((d) => (
                        <option key={d} value={d}>
                          {d}
                        </option>
                      ))}
                    </select>
                    <input
                      aria-label={`Call notes for ${log.id}`}
                      className="field min-h-[40px] text-sm"
                      placeholder="Callback notes…"
                      maxLength={400}
                      value={notesVal}
                      onChange={(e) =>
                        setLogEdits((prev) => ({
                          ...prev,
                          [log.id]: { disposition: dispVal, notes: e.target.value },
                        }))
                      }
                    />
                  </div>

                  <div className="flex flex-wrap gap-1.5 lg:col-span-2 lg:justify-end">
                    <button
                      type="button"
                      className="btn btn-primary min-h-[40px] text-xs"
                      disabled={saving}
                      onClick={() => void saveLog(log, false)}
                    >
                      {saving ? "Saving…" : "Save"}
                    </button>
                    <button
                      type="button"
                      className="btn btn-quiet min-h-[40px] text-xs"
                      disabled={saving || log.disposition === "Do Not Call"}
                      onClick={() => void saveLog(log, true)}
                    >
                      DND
                    </button>
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </section>
    </div>
  );
}
