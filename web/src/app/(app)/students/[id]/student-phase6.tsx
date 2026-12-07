"use client";

import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { formatDate } from "@/lib/format";
import {
  PROGRESS_LEVEL_LABEL,
  type ConsentMethod,
  type ConsentStatus,
  type ContactLink,
  type ParentalConsent,
  type ProgressLevel,
  type StudentEnrollment,
  type StudentProgress,
} from "@/lib/types";

function msg(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Try again.";
}

const CONSENT_LABEL: Record<ConsentStatus, string> = {
  not_required: "Adult / not required",
  pending: "Consent pending",
  verified: "Consent verified",
  withdrawn: "Consent withdrawn",
};

const METHOD_LABEL: Record<ConsentMethod, string> = {
  whatsapp_otp: "WhatsApp OTP",
  signed_form: "Signed form",
  verified_guardian: "Verified in person",
};

export function ParentalConsentCard({
  studentId,
  isMinor,
  status,
  contacts,
  consents,
}: {
  studentId: string;
  isMinor: boolean;
  status: ConsentStatus;
  contacts: ContactLink[];
  consents: ParentalConsent[];
}) {
  const router = useRouter();
  const [guardianId, setGuardianId] = useState(contacts[0]?.contact_id ?? "");
  const [method, setMethod] = useState<ConsentMethod>("whatsapp_otp");
  const [nextStatus, setNextStatus] = useState<"verified" | "pending" | "withdrawn">("verified");
  const [proofNote, setProofNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      await apiSend("POST", `/students/${studentId}/consent`, {
        guardian_contact_id: guardianId || null,
        method,
        status: nextStatus,
        proof_note: proofNote.trim() || null,
      });
      setProofNote("");
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  const tagClass =
    status === "verified" || status === "not_required"
      ? "tag tag-good"
      : status === "withdrawn"
        ? "tag tag-attn"
        : "tag tag-quiet";

  return (
    <section aria-labelledby="consent-title" className="panel flex flex-col gap-3 p-5 sm:p-6">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="consent-title" className="h-section">
          Parental consent (DPDP)
        </h2>
        <span className={tagClass}>{CONSENT_LABEL[status]}</span>
      </div>
      {isMinor && status !== "verified" ? (
        <p className="attn-text m-0 text-sm font-semibold">
          Student is under 18. Record verifiable parent/guardian consent before sharing or promoting media.
        </p>
      ) : null}
      <form onSubmit={submit} className="flex flex-col gap-3">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="sm:col-span-2">
            <label htmlFor="consent-guardian" className="field-label">
              Guardian
            </label>
            <select
              id="consent-guardian"
              className="select w-full"
              style={{ minHeight: 46 }}
              value={guardianId}
              onChange={(e) => setGuardianId(e.target.value)}
            >
              <option value="">No contact selected</option>
              {contacts.map((c) => (
                <option key={c.contact_id} value={c.contact_id}>
                  {c.name} ({c.phone})
                </option>
              ))}
            </select>
          </div>
          <div>
            <label htmlFor="consent-method" className="field-label">
              Verification method
            </label>
            <select
              id="consent-method"
              className="select w-full"
              style={{ minHeight: 46 }}
              value={method}
              onChange={(e) => setMethod(e.target.value as ConsentMethod)}
            >
              <option value="whatsapp_otp">WhatsApp OTP</option>
              <option value="signed_form">Signed consent form</option>
              <option value="verified_guardian">Verified guardian ID</option>
            </select>
          </div>
          <div>
            <label htmlFor="consent-status" className="field-label">
              Consent decision
            </label>
            <select
              id="consent-status"
              className="select w-full"
              style={{ minHeight: 46 }}
              value={nextStatus}
              onChange={(e) => setNextStatus(e.target.value as "verified" | "pending" | "withdrawn")}
            >
              <option value="verified">Verified</option>
              <option value="pending">Pending</option>
              <option value="withdrawn">Withdrawn</option>
            </select>
          </div>
        </div>
        <div>
          <label htmlFor="consent-proof" className="field-label">
            Proof reference <span className="muted font-normal">(optional)</span>
          </label>
          <input
            id="consent-proof"
            className="field"
            maxLength={200}
            placeholder="OTP confirmation time or signed form reference"
            value={proofNote}
            onChange={(e) => setProofNote(e.target.value)}
          />
        </div>
        <p role="alert" className="field-error m-0 empty:hidden">
          {error}
        </p>
        <div>
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {busy ? "Saving…" : "Save consent record"}
          </button>
        </div>
      </form>
      {consents.length > 0 ? (
        <ul className="m-0 flex list-none flex-col gap-1.5 p-0 pt-1" aria-label="Consent history">
          {consents.slice(0, 4).map((c) => (
            <li key={c.id} className="row flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-sm">
              <span>
                <strong>{METHOD_LABEL[c.method]}</strong> · {c.status}
                {c.proof_note ? ` — ${c.proof_note}` : ""}
              </span>
              <span className="caption">{c.created_at.slice(0, 10)}</span>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}

export function IssueMakeupButton({
  studentId,
  attendanceId,
}: {
  studentId: string;
  attendanceId: string;
}) {
  const router = useRouter();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function issue() {
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/students/${studentId}/credits/makeup`, {
        attendance_id: attendanceId,
        reason: "Make-up credit for excused absence",
      });
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <span className="inline-flex items-center gap-2">
      <button type="button" className="btn btn-quiet min-h-[40px] text-xs" disabled={busy} onClick={issue}>
        {busy ? "Issuing…" : "+ Make-up credit"}
      </button>
      {error ? <span className="field-error text-xs">{error}</span> : null}
    </span>
  );
}

export function StudentProgressPanel({
  studentId,
  enrollments,
  items,
  today,
}: {
  studentId: string;
  enrollments: StudentEnrollment[];
  items: StudentProgress[];
  today: string;
}) {
  const router = useRouter();
  const [batchId, setBatchId] = useState(enrollments[0]?.batch_id ?? "");
  const [skill, setSkill] = useState("");
  const [level, setLevel] = useState<ProgressLevel>("developing");
  const [notes, setNotes] = useState("");
  const [recordedOn, setRecordedOn] = useState(today);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    if (!skill.trim()) return setError("Describe the skill or milestone.");
    setBusy(true);
    try {
      await apiSend("POST", `/students/${studentId}/progress`, {
        batch_id: batchId || null,
        skill: skill.trim(),
        level,
        notes: notes.trim() || null,
        recorded_on: recordedOn || today,
      });
      setSkill("");
      setNotes("");
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="grid grid-cols-1 items-start gap-[18px] lg:grid-cols-5">
      <section aria-labelledby="progress-log-title" className="panel flex flex-col gap-3 p-5 sm:p-6 lg:col-span-3">
        <h2 id="progress-log-title" className="h-section">
          Progress log
        </h2>
        {items.length === 0 ? (
          <p className="soft m-0">No milestones recorded yet.</p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {items.map((p) => (
              <li key={p.id} className="row flex flex-wrap items-start justify-between gap-2 p-3.5">
                <div className="min-w-0 flex-1">
                  <p className="m-0 font-bold">{p.skill}</p>
                  <p className="muted m-0 mt-0.5 text-[13px]">
                    {formatDate(p.recorded_on)}
                    {p.batch_name ? ` · ${p.batch_name}` : ""}
                    {` · ${p.recorded_by_name}`}
                  </p>
                  {p.notes ? <p className="soft m-0 mt-1 text-sm">{p.notes}</p> : null}
                </div>
                <span className={p.level === "performance_ready" || p.level === "proficient" ? "tag tag-good" : "tag tag-quiet"}>
                  {PROGRESS_LEVEL_LABEL[p.level]}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>
      <section aria-labelledby="progress-add-title" className="panel flex flex-col gap-3 p-5 sm:p-6 lg:col-span-2">
        <h2 id="progress-add-title" className="h-section">
          Record milestone
        </h2>
        <form onSubmit={submit} className="flex flex-col gap-3">
          <div>
            <label htmlFor="prog-skill" className="field-label">
              Skill or technique
            </label>
            <input
              id="prog-skill"
              className="field"
              maxLength={120}
              placeholder="Tatkaar footwork / Turns & spotting"
              value={skill}
              onChange={(e) => setSkill(e.target.value)}
            />
          </div>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div>
              <label htmlFor="prog-level" className="field-label">
                Level
              </label>
              <select
                id="prog-level"
                className="select w-full"
                style={{ minHeight: 46 }}
                value={level}
                onChange={(e) => setLevel(e.target.value as ProgressLevel)}
              >
                {(Object.keys(PROGRESS_LEVEL_LABEL) as ProgressLevel[]).map((l) => (
                  <option key={l} value={l}>
                    {PROGRESS_LEVEL_LABEL[l]}
                  </option>
                ))}
              </select>
            </div>
            <div>
              <label htmlFor="prog-date" className="field-label">
                Date
              </label>
              <input
                id="prog-date"
                type="date"
                className="field"
                max={today}
                value={recordedOn}
                onChange={(e) => setRecordedOn(e.target.value)}
              />
            </div>
          </div>
          {enrollments.length > 0 ? (
            <div>
              <label htmlFor="prog-batch" className="field-label">
                Class <span className="muted font-normal">(optional)</span>
              </label>
              <select
                id="prog-batch"
                className="select w-full"
                style={{ minHeight: 46 }}
                value={batchId}
                onChange={(e) => setBatchId(e.target.value)}
              >
                <option value="">General studio evaluation</option>
                {enrollments.map((en) => (
                  <option key={en.id} value={en.batch_id}>
                    {en.batch_name}
                  </option>
                ))}
              </select>
            </div>
          ) : null}
          <div>
            <label htmlFor="prog-notes" className="field-label">
              Notes <span className="muted font-normal">(optional)</span>
            </label>
            <textarea
              id="prog-notes"
              className="field min-h-[72px] py-2"
              maxLength={500}
              placeholder="Feedback for parents or next class"
              value={notes}
              onChange={(e) => setNotes(e.target.value)}
            />
          </div>
          <p role="alert" className="field-error m-0 empty:hidden">
            {error}
          </p>
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {busy ? "Saving…" : "Add milestone"}
          </button>
        </form>
      </section>
    </div>
  );
}
