"use client";

import { useRef, useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";

export function InquireForm({ slug, studioName }: { slug: string; studioName: string }) {
  const [name, setName] = useState("");
  const [phone, setPhone] = useState("");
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
    if (phone.replace(/\D/g, "").length < 10) {
      phoneRef.current?.focus();
      return setError("Enter your 10-digit WhatsApp or mobile number.");
    }
    setBusy(true);
    try {
      await apiSend("POST", `/public/leads/${encodeURIComponent(slug)}`, {
        name: name.trim(),
        phone: phone.trim(),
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
              setPhone("");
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
          Leave your details and the studio team will help you pick the right batch.
        </p>
      </header>
      <form onSubmit={submit} noValidate className="flex flex-col gap-4">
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
            required
          />
        </div>
        <div>
          <label htmlFor="inq-style" className="field-label">
            Style or batch interest <span className="muted font-normal">(optional)</span>
          </label>
          <input
            id="inq-style"
            className="field"
            maxLength={80}
            placeholder="Kathak, Hip-hop, Kids batch…"
            value={style}
            onChange={(e) => setStyle(e.target.value)}
          />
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
