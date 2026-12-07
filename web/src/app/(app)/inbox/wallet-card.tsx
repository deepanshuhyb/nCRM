"use client";

import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { formatRupees } from "@/lib/format";
import type { MessageWallet } from "@/lib/types";

/** Per-studio WhatsApp message metering balance and top-up / paid checkout (owners). */
export function MessageWalletCard({ wallet, canTopUp }: { wallet: MessageWallet; canTopUp: boolean }) {
  const router = useRouter();
  const [credits, setCredits] = useState("100");
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function topUp(e: FormEvent) {
    e.preventDefault();
    const amount = Number(credits);
    if (!Number.isInteger(amount) || amount < 1) return setError("Enter a positive credit count.");
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", "/messaging/wallet/top-up", {
        credits: amount,
        note: note.trim() || null,
      });
      setNote("");
      router.refresh();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't add credits.");
    } finally {
      setBusy(false);
    }
  }

  async function buyPack(packCode: string) {
    setBusy(true);
    setError(null);
    try {
      const res = await apiSend<{ checkout_url: string }>("POST", "/messaging/wallet/checkout", {
        pack_code: packCode,
      });
      window.location.assign(res.checkout_url);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Could not start credit checkout.");
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center gap-3 px-5 font-semibold">
        <span>Message wallet</span>
        <span className="ml-auto flex items-center gap-2">
          <span className={`tag ${wallet.credits_balance < 25 ? "tag-attn" : "tag-quiet"} tabular-nums`}>
            {wallet.credits_balance} left
          </span>
          <span className="soft hidden text-xs sm:inline">{wallet.used_this_month} sent this month</span>
        </span>
      </summary>
      <div className="flex flex-col gap-3 px-5 pb-5">
        {canTopUp ? (
          wallet.live_billing ? (
            <div className="flex flex-wrap gap-2">
              {wallet.packs.map((pack) => (
                <button
                  key={pack.code}
                  type="button"
                  className="btn btn-ghost min-h-[44px] text-sm"
                  disabled={busy}
                  onClick={() => buyPack(pack.code)}
                >
                  Buy {pack.credits} credits ({formatRupees(pack.price_paise)})
                </button>
              ))}
            </div>
          ) : (
            <form onSubmit={topUp} className="flex flex-wrap items-end gap-3">
              <label className="flex flex-col gap-1">
                <span className="field-label">Add credits</span>
                <input
                  className="field w-28"
                  type="number"
                  min={1}
                  max={50000}
                  value={credits}
                  onChange={(e) => setCredits(e.target.value)}
                />
              </label>
              <label className="flex flex-1 flex-col gap-1 min-w-[160px]">
                <span className="field-label">Note (optional)</span>
                <input
                  className="field"
                  placeholder="Monthly recharge"
                  value={note}
                  onChange={(e) => setNote(e.target.value)}
                />
              </label>
              <button type="submit" className="btn btn-ghost" disabled={busy}>
                {busy ? "Adding…" : "Add credits"}
              </button>
            </form>
          )
        ) : (
          <p className="caption m-0">Only the studio owner can add message credits.</p>
        )}
        {error ? <p role="alert" className="field-error m-0">{error}</p> : null}
        {wallet.entries.length > 0 ? (
          <ul className="m-0 flex list-none flex-col gap-1 p-0 text-xs">
            {wallet.entries.slice(0, 8).map((e) => (
              <li key={e.id} className="soft flex items-center justify-between border-t border-(--line) pt-1">
                <span>
                  {e.kind}
                  {e.category ? ` · ${e.category}` : ""}
                  {e.note ? ` · ${e.note}` : ""}
                </span>
                <span className="font-semibold tabular-nums">{e.credits > 0 ? `+${e.credits}` : e.credits}</span>
              </li>
            ))}
          </ul>
        ) : null}
      </div>
    </details>
  );
}
