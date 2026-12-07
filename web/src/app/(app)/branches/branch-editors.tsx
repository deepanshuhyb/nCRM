"use client";

import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import type { Branch, Studio } from "@/lib/types";

function message(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Try again.";
}

export function EditBranchForm({ branch }: { branch: Branch }) {
  const router = useRouter();
  const [name, setName] = useState(branch.name);
  const [address, setAddress] = useState(branch.address ?? "");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function save(active: boolean) {
    setError(null);
    if (!name.trim()) return setError("Give the branch a name.");
    setBusy(true);
    try {
      await apiSend("PUT", `/branches/${branch.id}`, {
        name: name.trim(),
        address: address.trim() || null,
        active,
      });
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="disclosure row">
      <summary className="flex min-h-[48px] items-center px-3.5 text-sm font-semibold">Edit branch</summary>
      <form
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          void save(branch.active);
        }}
        noValidate
        className="flex flex-col gap-3 px-3.5 pb-3.5"
      >
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <div>
            <label htmlFor={`edit-branch-name-${branch.id}`} className="field-label">
              Name
            </label>
            <input
              id={`edit-branch-name-${branch.id}`}
              className="field"
              value={name}
              maxLength={80}
              onChange={(e) => setName(e.target.value)}
            />
          </div>
          <div>
            <label htmlFor={`edit-branch-addr-${branch.id}`} className="field-label">
              Address
            </label>
            <input
              id={`edit-branch-addr-${branch.id}`}
              className="field"
              value={address}
              maxLength={200}
              onChange={(e) => setAddress(e.target.value)}
            />
          </div>
        </div>
        <p role="alert" className="field-error m-0 min-h-[1.2em] empty:hidden">
          {error}
        </p>
        <div className="flex flex-wrap gap-2">
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {busy ? "Saving…" : "Save branch"}
          </button>
          <button type="button" className="btn btn-quiet" disabled={busy} onClick={() => void save(!branch.active)}>
            {branch.active ? "Close branch" : "Reopen branch"}
          </button>
        </div>
      </form>
    </details>
  );
}

export function StudioForm({ studio }: { studio: Studio }) {
  const router = useRouter();
  const [name, setName] = useState(studio.name);
  const [timezone, setTimezone] = useState(studio.timezone);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSaved(false);
    if (!name.trim()) return setError("Give the studio a name.");
    if (!timezone.trim()) return setError("Give a timezone (for example Asia/Kolkata).");
    setBusy(true);
    try {
      await apiSend("PUT", "/studio", {
        name: name.trim(),
        timezone: timezone.trim(),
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
      <summary className="flex min-h-[56px] items-center justify-between px-6 font-semibold">
        <span>Studio name &amp; clock</span>
        <span className="caption font-normal">{studio.name}</span>
      </summary>
      <form onSubmit={submit} noValidate className="flex flex-col gap-3 px-6 pb-6">
        <div>
          <label htmlFor="studio-name" className="field-label">
            Studio name
          </label>
          <input id="studio-name" className="field" value={name} maxLength={120} onChange={(e) => setName(e.target.value)} />
        </div>
        <div>
          <label htmlFor="studio-tz" className="field-label">
            Timezone
          </label>
          <input id="studio-tz" className="field" value={timezone} maxLength={80} placeholder="Asia/Kolkata" onChange={(e) => setTimezone(e.target.value)} />
          <p className="caption m-0 mt-1">Decides &ldquo;today&rdquo; and message times across the studio.</p>
        </div>
        <p role="alert" className="field-error m-0 min-h-[1.2em] empty:hidden">
          {error}
        </p>
        <p role="status" className="accent-text m-0 font-semibold empty:hidden">
          {saved ? "Studio updated." : ""}
        </p>
        <button type="submit" className="btn btn-primary self-start" disabled={busy}>
          {busy ? "Saving…" : "Save studio"}
        </button>
      </form>
    </details>
  );
}
