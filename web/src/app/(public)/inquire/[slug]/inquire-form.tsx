"use client";

import { useRef, useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";

export function InquireForm({
  slug,
  studioName,
  branches = [],
  styles = [],
}: {
  slug: string;
  studioName: string;
  branches?: { id: string; name: string }[];
  styles?: string[];
}) {
  const [name, setName] = useState("");
  const [opportunityName, setOpportunityName] = useState("");
  const [phone, setPhone] = useState("");
  const [email, setEmail] = useState("");
  const [branchId, setBranchId] = useState(branches.length === 1 ? branches[0].id : "");
  const [society, setSociety] = useState("");
  const [style, setStyle] = useState("");
  const [notes, setNotes] = useState("");
  const [website, setWebsite] = useState("");
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const nameRef = useRef<HTMLInputElement>(null);
  const phoneRef = useRef<HTMLInputElement>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    if (!name.trim()) {
      nameRef.current?.focus();
      return setError("Enter your name.");
    }
    const cleanPhone = phone.trim();
    const cleanEmail = email.trim();
    if (!cleanPhone && !cleanEmail) {
      phoneRef.current?.focus();
      return setError("Enter your 10-digit WhatsApp/mobile number or email.");
    }
    if (cleanPhone && cleanPhone.replace(/\D/g, "").length < 10) {
      phoneRef.current?.focus();
      return setError("Enter your 10-digit WhatsApp or mobile number.");
    }
    setBusy(true);
    try {
      await apiSend("POST", `/public/leads/${encodeURIComponent(slug)}`, {
        name: name.trim(),
        opportunity_name: opportunityName.trim() || null,
        phone: cleanPhone || null,
        email: cleanEmail || null,
        branch_id: branchId || null,
        society: society.trim() || null,
        interested_style: style.trim() || null,
        notes: notes.trim() || null,
        website,
      });
      setDone(true);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Could not send inquiry. Please try again.");
    } finally {
      setBusy(false);
    }
  }

  if (done) {
    return (
      <section className="panel flex w-full min-w-0 flex-col gap-3 p-5 sm:p-8" aria-live="polite">
        <span className="tag tag-good self-start">Inquiry received</span>
        <h1 className="h-page break-words">Thanks, we&apos;ve shared this with {studioName}.</h1>
        <p className="soft m-0 break-words">
          Their front desk team has your contact details and will reach out soon on WhatsApp or by
          phone.
        </p>
        <div>
          <button
            type="button"
            className="btn btn-quiet text-sm"
            onClick={() => {
              setName("");
              setOpportunityName("");
              setPhone("");
              setEmail("");
              setSociety("");
              setStyle("");
              setNotes("");
              setDone(false);
            }}
          >
            Send another inquiry
          </button>
        </div>
      </section>
    );
  }

  return (
    <section className="panel flex w-full min-w-0 flex-col gap-4 p-5 sm:p-8" aria-labelledby="inquire-title">
      <header>
        <p className="caption m-0">Class inquiry</p>
        <h1 id="inquire-title" className="h-page mt-1">
          Try a class at {studioName}
        </h1>
        <p className="soft m-0 mt-2">
          Leave your details and the studio team will help you pick the right branch and batch.
        </p>
      </header>
      <form onSubmit={submit} noValidate className="flex flex-col gap-4">
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div>
            <label htmlFor="inq-name" className="field-label">
              Student or parent name
            </label>
            <input
              ref={nameRef}
              id="inq-name"
              className="field"
              maxLength={120}
              autoComplete="name"
              placeholder="Aarav Sharma"
              value={name}
              onChange={(e) => setName(e.target.value)}
              required
            />
          </div>
          <div>
            <label htmlFor="inq-opp" className="field-label">
              Enquiry title <span className="muted font-normal">(optional)</span>
            </label>
            <input
              id="inq-opp"
              className="field"
              maxLength={120}
              placeholder="Kids Kathak Evening Batch"
              value={opportunityName}
              onChange={(e) => setOpportunityName(e.target.value)}
            />
          </div>
        </div>
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div>
            <label htmlFor="inq-phone" className="field-label">
              WhatsApp or mobile number
            </label>
            <input
              ref={phoneRef}
              id="inq-phone"
              type="tel"
              inputMode="tel"
              autoComplete="tel"
              className="field"
              maxLength={20}
              placeholder="98765 43210"
              value={phone}
              onChange={(e) => setPhone(e.target.value)}
            />
          </div>
          <div>
            <label htmlFor="inq-email" className="field-label">
              Email <span className="muted font-normal">(optional)</span>
            </label>
            <input
              id="inq-email"
              type="email"
              autoComplete="email"
              className="field"
              maxLength={160}
              placeholder="parent@example.com"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
            />
          </div>
        </div>
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
          {branches.length > 0 ? (
            <div>
              <label htmlFor="inq-branch" className="field-label">
                Preferred branch
              </label>
              <select
                id="inq-branch"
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
            <label htmlFor="inq-style" className="field-label">
              Dance style <span className="muted font-normal">(optional)</span>
            </label>
            <input
              id="inq-style"
              className="field"
              list="inq-styles-list"
              maxLength={80}
              placeholder="Kathak, Hip-hop, Bollywood…"
              value={style}
              onChange={(e) => setStyle(e.target.value)}
            />
            {styles.length > 0 ? (
              <datalist id="inq-styles-list">
                {styles.map((s) => (
                  <option key={s} value={s} />
                ))}
              </datalist>
            ) : null}
          </div>
          <div>
            <label htmlFor="inq-society" className="field-label">
              Residential society <span className="muted font-normal">(optional)</span>
            </label>
            <input
              id="inq-society"
              className="field"
              maxLength={120}
              placeholder="Supertech Livingston…"
              value={society}
              onChange={(e) => setSociety(e.target.value)}
            />
          </div>
        </div>
        <div>
          <label htmlFor="inq-notes" className="field-label">
            Preferred days or questions <span className="muted font-normal">(optional)</span>
          </label>
          <textarea
            id="inq-notes"
            rows={3}
            className="field"
            maxLength={400}
            placeholder="Looking for evening beginner classes"
            value={notes}
            onChange={(e) => setNotes(e.target.value)}
          />
        </div>
        {/* Anti-spam honeypot field ignored by real visitors. */}
        <div className="sr-only" aria-hidden="true">
          <label htmlFor="inq-website">Website</label>
          <input
            id="inq-website"
            name="website"
            type="text"
            tabIndex={-1}
            autoComplete="off"
            value={website}
            onChange={(e) => setWebsite(e.target.value)}
          />
        </div>
        <p role="alert" className="field-error m-0 empty:hidden">
          {error}
        </p>
        <div>
          <button type="submit" className="btn btn-primary w-full sm:w-auto" disabled={busy}>
            {busy ? "Sending inquiry…" : "Request a trial"}
          </button>
        </div>
      </form>
    </section>
  );
}
