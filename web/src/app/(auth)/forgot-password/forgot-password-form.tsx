"use client";

import Link from "next/link";
import { useState, type FormEvent } from "react";
import { AuthLegalLinks } from "@/components/auth-fields";
import { ApiError, apiSend } from "@/lib/api-client";
import { looksLikeEmail } from "@/lib/auth-validation";

export function ForgotPasswordForm() {
  const [identifier, setIdentifier] = useState("");
  const [sent, setSent] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    const cleaned = identifier.trim();
    if (!cleaned) {
      setError("Enter your email address or phone number.");
      return;
    }
    setError(null);
    setBusy(true);
    try {
      await apiSend("POST", "/auth/password/forgot", { identifier: cleaned });
      setSent(true);
    } catch (err) {
      setError(
        err instanceof ApiError
          ? err.message
          : "Couldn't send reset instructions right now. Try again.",
      );
    } finally {
      setBusy(false);
    }
  }

  const resetHref = looksLikeEmail(identifier)
    ? `/reset-password?email=${encodeURIComponent(identifier.trim().toLowerCase())}`
    : "/reset-password";

  return (
    <section className="float p-6 sm:p-8" aria-labelledby="forgot-title">
      <h1 id="forgot-title" className="h-page">
        Reset password
      </h1>
      <p className="soft mt-3 mb-6 text-base">
        {sent
          ? "If an account with an email on file matches, we sent a password reset link and 6-digit code."
          : "Enter your account email or phone number and we'll email you a reset link and code."}
      </p>

      {!sent ? (
        <form onSubmit={submit} noValidate className="flex flex-col gap-4">
          <div>
            <label htmlFor="forgot-identifier" className="field-label">
              Email or phone
            </label>
            <input
              id="forgot-identifier"
              type="text"
              autoComplete="username"
              required
              autoFocus
              className="field"
              placeholder="you@studio.com or 98765 43210"
              value={identifier}
              onChange={(e) => setIdentifier(e.target.value)}
              aria-invalid={error ? "true" : undefined}
            />
          </div>

          <p role="alert" className="field-error m-0 min-h-[1.2em]">
            {error}
          </p>

          <button type="submit" className="btn btn-primary w-full" disabled={busy}>
            {busy ? "Sending…" : "Send reset instructions"}
          </button>

          <Link href="/sign-in" className="btn btn-ghost w-full">
            Back to sign in
          </Link>
        </form>
      ) : (
        <div className="flex flex-col gap-3">
          <Link href={resetHref} className="btn btn-primary w-full">
            Enter 6-digit reset code
          </Link>
          <button
            type="button"
            className="btn btn-ghost w-full"
            onClick={() => {
              setSent(false);
              setError(null);
            }}
          >
            Send again
          </button>
          <Link href="/sign-in" className="btn btn-quiet w-full">
            Back to sign in
          </Link>
        </div>
      )}

      <AuthLegalLinks />
    </section>
  );
}
