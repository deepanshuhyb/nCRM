"use client";

import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ContactFields, emptyContact, type ContactDraft } from "@/components/contact-fields";
import { BackdatableDate } from "@/components/backdatable-date";
import { ApiError, apiSend } from "@/lib/api-client";
import { formatPhone, addDays, formatDate } from "@/lib/format";
import { STATUS_LABEL, type ContactSummary, type StudentBreak, type StudentStatus } from "@/lib/types";

function message(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Try again.";
}

export function ContactActions({
  studentId,
  contactId,
  name,
  studentCount,
}: {
  studentId: string;
  contactId: string;
  name: string;
  studentCount: number;
}) {
  const router = useRouter();
  const [mode, setMode] = useState<"idle" | "rename" | "merge" | "remove">("idle");
  const [nextName, setNextName] = useState(name);
  const [query, setQuery] = useState("");
  const [matches, setMatches] = useState<ContactSummary[] | null>(null);
  const [selected, setSelected] = useState<ContactSummary | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function submitRename(e: FormEvent) {
    e.preventDefault();
    setError(null);
    if (!nextName.trim()) return setError("Give the contact a name.");
    setBusy(true);
    try {
      await apiSend("PUT", `/contacts/${contactId}`, { name: nextName.trim() });
      setMode("idle");
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  async function searchMatches(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSelected(null);
    setBusy(true);
    try {
      const qs = query.trim() ? `?q=${encodeURIComponent(query.trim())}` : "";
      const found = await apiSend<ContactSummary[]>("GET", `/contacts${qs}`);
      setMatches(found.filter((c) => c.id !== contactId));
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  async function confirmMerge() {
    if (!selected) return;
    setError(null);
    setBusy(true);
    try {
      await apiSend("POST", `/contacts/${contactId}/merge`, { source_contact_id: selected.id });
      setMode("idle");
      setMatches(null);
      setSelected(null);
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  if (mode === "idle") {
    return (
      <span className="flex flex-wrap gap-1.5">
        <button
          type="button"
          className="btn btn-quiet"
          onClick={() => {
            setNextName(name);
            setError(null);
            setMode("rename");
          }}
        >
          Rename
        </button>
        <button
          type="button"
          className="btn btn-quiet"
          onClick={() => {
            setError(null);
            setMatches(null);
            setSelected(null);
            setMode("merge");
          }}
        >
          Merge
        </button>
        <button type="button" className="btn btn-quiet" onClick={() => setMode("remove")} aria-label={`Remove ${name}`}>
          Remove
        </button>
      </span>
    );
  }

  if (mode === "remove") {
    return (
      <span className="flex flex-wrap gap-2">
        <button
          type="button"
          className="btn btn-dark min-h-[44px]"
          disabled={busy}
          onClick={async () => {
            setBusy(true);
            try {
              await apiSend("DELETE", `/students/${studentId}/contacts/${contactId}`);
              router.refresh();
            } finally {
              setBusy(false);
              setMode("idle");
            }
          }}
        >
          {busy ? "Removing…" : `Remove ${name}`}
        </button>
        <button type="button" className="btn btn-quiet" onClick={() => setMode("idle")}>
          Keep
        </button>
      </span>
    );
  }

  if (mode === "rename") {
    return (
      <form onSubmit={submitRename} noValidate className="flex w-full flex-col gap-2 pt-2">
        <div className="flex flex-wrap gap-2">
          <label htmlFor={`rename-contact-${contactId}`} className="sr-only">
            Contact name
          </label>
          <input
            id={`rename-contact-${contactId}`}
            className="field min-w-0 flex-1"
            value={nextName}
            maxLength={120}
            onChange={(e) => setNextName(e.target.value)}
          />
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {busy ? "Saving…" : "Save"}
          </button>
          <button type="button" className="btn btn-quiet" onClick={() => setMode("idle")}>
            Cancel
          </button>
        </div>
        {studentCount > 1 ? (
          <p className="caption m-0">Renames {name} across all {studentCount} linked students.</p>
        ) : null}
        <p role="alert" className="field-error m-0 empty:hidden">
          {error}
        </p>
      </form>
    );
  }

  return (
    <div className="flex w-full flex-col gap-2 pt-2">
      <p className="caption m-0">Find another contact record that belongs to {name} to merge into this number:</p>
      <form onSubmit={searchMatches} className="flex flex-wrap gap-2">
        <label htmlFor={`merge-q-${contactId}`} className="sr-only">
          Search contact to merge
        </label>
        <input
          id={`merge-q-${contactId}`}
          className="field min-w-0 flex-1"
          placeholder="Name or 4+ digits"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        <button type="submit" className="btn btn-ghost" disabled={busy}>
          {busy ? "Searching…" : "Find"}
        </button>
        <button type="button" className="btn btn-quiet" onClick={() => setMode("idle")}>
          Cancel
        </button>
      </form>
      {matches && matches.length === 0 ? <p className="caption m-0">No other matching contacts.</p> : null}
      {matches && matches.length > 0 ? (
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {matches.slice(0, 6).map((m) => (
            <li key={m.id}>
              <button
                type="button"
                className={`row flex min-h-[44px] w-full items-center justify-between gap-2 px-3 py-2 text-left ${
                  selected?.id === m.id ? "ring-2 ring-[var(--accent)]" : ""
                }`}
                onClick={() => setSelected(m)}
              >
                <span className="min-w-0">
                  <span className="block truncate font-semibold">{m.name}</span>
                  <span className="caption block truncate">
                    {formatPhone(m.phone)}
                    {m.student_names.length > 0 ? ` · ${m.student_names.join(", ")}` : ""}
                  </span>
                </span>
                <span className="tag tag-quiet shrink-0">{selected?.id === m.id ? "Chosen" : "Pick"}</span>
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      {selected ? (
        <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
          <p className="caption m-0">
            Moves all links from <strong>{selected.name}</strong> ({formatPhone(selected.phone)}) onto <strong>{name}</strong> and removes the duplicate.
          </p>
          <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void confirmMerge()}>
            {busy ? "Merging…" : "Merge into this contact"}
          </button>
        </div>
      ) : null}
      <p role="alert" className="field-error m-0 empty:hidden">
        {error}
      </p>
    </div>
  );
}

export function AddContactForm({ studentId }: { studentId: string }) {
  const router = useRouter();
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<ContactDraft>(emptyContact());
  const [primary, setPrimary] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  if (!open) {
    return (
      <button type="button" className="btn btn-ghost self-start" onClick={() => setOpen(true)}>
        Add a contact
      </button>
    );
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    if (!draft.name.trim() || !draft.phone.trim()) return setError("Add a name and a number.");
    setBusy(true);
    try {
      await apiSend("POST", `/students/${studentId}/contacts`, { ...draft, is_primary: primary });
      setDraft(emptyContact());
      setPrimary(false);
      setOpen(false);
      router.refresh();
    } catch (err) {
      setError(err instanceof ApiError && err.code === "conflict" ? "That number is already a contact for this student." : message(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={submit} noValidate className="row flex flex-col gap-3 p-4">
      <ContactFields idPrefix="new-contact" value={draft} onChange={setDraft} />
      <label className="flex min-h-[44px] items-center gap-2 font-semibold">
        <input type="checkbox" checked={primary} onChange={(e) => setPrimary(e.target.checked)} className="size-5" />
        Make this the main contact
      </label>
      <p role="alert" className="field-error m-0 min-h-[1.2em]">
        {error}
      </p>
      <div className="flex flex-wrap gap-2">
        <button type="submit" className="btn btn-primary" disabled={busy}>
          {busy ? "Adding…" : "Add contact"}
        </button>
        <button type="button" className="btn btn-quiet" onClick={() => setOpen(false)}>
          Cancel
        </button>
      </div>
    </form>
  );
}

type EditableStudent = {
  id: string;
  name: string;
  email: string | null;
  society: string | null;
  date_of_birth: string | null;
  branch_id: string | null;
  status: StudentStatus;
  notes: string | null;
  joined_on: string;
  entered_on: string;
  version: number;
};

export function EditStudentForm({
  student,
  branches,
  today,
}: {
  student: EditableStudent;
  branches: { id: string; name: string }[];
  /** The studio's date, not the browser's: they differ around midnight. */
  today: string;
}) {
  const router = useRouter();
  const [form, setForm] = useState({
    name: student.name,
    email: student.email ?? "",
    society: student.society ?? "",
    date_of_birth: student.date_of_birth ?? "",
    branch_id: student.branch_id ?? "",
    status: student.status,
    notes: student.notes ?? "",
    joined_on: student.joined_on,
  });
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);
  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSaved(false);
    if (!form.name.trim()) {
      document.getElementById("edit-name")?.focus();
      return setError("The name can't be empty.");
    }
    if (!form.joined_on) {
      document.getElementById("edit-joined")?.focus();
      return setError("Add the date they joined.");
    }
    setBusy(true);
    try {
      await apiSend("PUT", `/students/${student.id}`, {
        name: form.name.trim(),
        email: form.email.trim() || null,
        society: form.society.trim() || null,
        date_of_birth: form.date_of_birth || null,
        branch_id: form.branch_id || null,
        status: form.status,
        notes: form.notes.trim() || null,
        joined_on: form.joined_on,
        version: student.version,
      });
      setSaved(true);
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[60px] items-center px-6 font-semibold">Edit details or status</summary>
      <form onSubmit={submit} noValidate className="flex flex-col gap-4 px-6 pb-6">
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div>
            <label htmlFor="edit-name" className="field-label">
              Full name
            </label>
            <input id="edit-name" className="field" value={form.name} maxLength={120} onChange={(e) => setForm({ ...form, name: e.target.value })} />
          </div>
          <div>
            <label htmlFor="edit-status" className="field-label">
              Status
            </label>
            <select id="edit-status" className="select w-full" style={{ minHeight: 52 }} value={form.status} onChange={(e) => setForm({ ...form, status: e.target.value as StudentStatus })}>
              {(Object.keys(STATUS_LABEL) as StudentStatus[]).map((s) => (
                <option key={s} value={s}>
                  {STATUS_LABEL[s]}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label htmlFor="edit-dob" className="field-label">
              Date of birth
            </label>
            <input id="edit-dob" type="date" className="field" value={form.date_of_birth} max={today} min="1900-01-01" onChange={(e) => setForm({ ...form, date_of_birth: e.target.value })} />
          </div>
          <BackdatableDate
            id="edit-joined"
            label="Joined on"
            value={form.joined_on}
            onChange={(joined_on) => setForm({ ...form, joined_on })}
            max={today}
            enteredOn={student.entered_on}
          />
          <div>
            <label htmlFor="edit-branch" className="field-label">
              Branch
            </label>
            <select id="edit-branch" className="select w-full" style={{ minHeight: 52 }} value={form.branch_id} onChange={(e) => setForm({ ...form, branch_id: e.target.value })}>
              <option value="">Not set</option>
              {branches.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.name}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label htmlFor="edit-email" className="field-label">
              Email
            </label>
            <input id="edit-email" type="email" className="field" value={form.email} maxLength={160} onChange={(e) => setForm({ ...form, email: e.target.value })} />
          </div>
          <div>
            <label htmlFor="edit-society" className="field-label">
              Residential society
            </label>
            <input id="edit-society" className="field" value={form.society} maxLength={120} onChange={(e) => setForm({ ...form, society: e.target.value })} />
          </div>
        </div>
        <div>
          <label htmlFor="edit-notes" className="field-label">
            Notes <span className="muted font-normal">(staff only)</span>
          </label>
          <textarea id="edit-notes" className="field py-3" style={{ minHeight: 96 }} maxLength={2000} value={form.notes} onChange={(e) => setForm({ ...form, notes: e.target.value })} />
        </div>
        <p role="alert" className="field-error m-0 min-h-[1.2em]">
          {error}
        </p>
        <p role="status" className="accent-text m-0 font-semibold empty:hidden">
          {saved ? "Changes saved." : ""}
        </p>
        <button type="submit" className="btn btn-primary self-start" disabled={busy}>
          {busy ? "Saving…" : "Save changes"}
        </button>
      </form>
    </details>
  );
}

/** Schedule and manage breaks between two dates so rosters skip the student. */
export function StudentBreaks({
  studentId,
  today,
  breaks,
  left,
}: {
  studentId: string;
  today: string;
  breaks: StudentBreak[];
  left: boolean;
}) {
  const router = useRouter();
  const [open, setOpen] = useState(false);
  const [startsOn, setStartsOn] = useState(today);
  const [endsOn, setEndsOn] = useState(addDays(today, 7));
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function addBreak(e: FormEvent) {
    e.preventDefault();
    setError(null);
    if (!startsOn || !endsOn) return setError("Pick both dates.");
    if (endsOn < startsOn) return setError("The break can't end before it starts.");
    setBusy(true);
    try {
      await apiSend("POST", `/students/${studentId}/breaks`, {
        starts_on: startsOn,
        ends_on: endsOn,
        reason: reason.trim() || null,
      });
      setReason("");
      setOpen(false);
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  async function removeBreak(id: string) {
    setError(null);
    setBusy(true);
    try {
      await apiSend("DELETE", `/breaks/${id}`);
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section aria-labelledby="breaks-title" className="panel flex min-w-0 flex-col gap-3 p-5 sm:p-6">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="breaks-title" className="h-section">
          Breaks
        </h2>
        {!left && !open ? (
          <button type="button" className="btn btn-ghost" onClick={() => setOpen(true)}>
            Add a break
          </button>
        ) : null}
      </div>

      {breaks.length === 0 ? (
        <p className="soft m-0 text-sm">No breaks scheduled. Rosters expect them on their normal class days.</p>
      ) : (
        <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
          {breaks.slice(0, 6).map((b) => {
            const removable = b.ends_on >= today;
            const past = b.ends_on < today;
            return (
              <li key={b.id} className="row flex flex-wrap items-center justify-between gap-2 p-3">
                <span className="min-w-0">
                  <span className="block font-semibold">
                    {formatDate(b.starts_on)} to {formatDate(b.ends_on)}
                    {b.active_now ? <span className="tag tag-good ml-2">Now</span> : past ? <span className="tag tag-quiet ml-2">Past</span> : null}
                  </span>
                  {b.reason ? <span className="muted text-[13px]">{b.reason}</span> : null}
                </span>
                {removable ? (
                  <button type="button" className="btn btn-quiet" disabled={busy} onClick={() => removeBreak(b.id)}>
                    {b.starts_on >= today ? "Cancel break" : "End break"}
                  </button>
                ) : null}
              </li>
            );
          })}
        </ul>
      )}

      {open ? (
        <form onSubmit={addBreak} noValidate className="row flex flex-col gap-3 p-4">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div>
              <label htmlFor="break-from" className="field-label">
                From
              </label>
              <input id="break-from" type="date" className="field" value={startsOn} onChange={(e) => setStartsOn(e.target.value)} />
            </div>
            <div>
              <label htmlFor="break-to" className="field-label">
                To
              </label>
              <input id="break-to" type="date" className="field" value={endsOn} min={startsOn} onChange={(e) => setEndsOn(e.target.value)} />
            </div>
          </div>
          <div>
            <label htmlFor="break-reason" className="field-label">
              Reason <span className="muted font-normal">(optional)</span>
            </label>
            <input id="break-reason" className="field" maxLength={200} value={reason} placeholder="Family travel or exams" onChange={(e) => setReason(e.target.value)} />
          </div>
          <p role="alert" className="field-error m-0 min-h-[1.2em]">
            {error}
          </p>
          <div className="flex flex-wrap gap-2">
            <button type="submit" className="btn btn-primary" disabled={busy}>
              {busy ? "Saving…" : "Save break"}
            </button>
            <button type="button" className="btn btn-quiet" onClick={() => setOpen(false)}>
              Cancel
            </button>
          </div>
        </form>
      ) : error ? (
        <p role="alert" className="field-error m-0">
          {error}
        </p>
      ) : null}
    </section>
  );
}
