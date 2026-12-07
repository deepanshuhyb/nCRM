"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { AuthLegalLinks } from "@/components/auth-fields";
import { ApiError, apiSend } from "@/lib/api-client";
import { isValidEmailInput, normalizeEmailInput } from "@/lib/auth-validation";
import { safeNextPath } from "@/lib/safe-redirect";
import type { AccountSnapshot } from "@/lib/types";

export function VerifyEmailForm({
  initialToken = "",
  initialEmail = "",
  sent = false,
  next = "/",
}: {
  initialToken?: string;
  initialEmail?: string;
  sent?: boolean;
  next?: string;
}) {
  const router = useRouter();
  const attemptedTokenRef = useRef<string | null>(null);
  const [email, setEmail] = useState(initialEmail);
  const [code, setCode] = useState("");
  const [verifiedEmail, setVerifiedEmail] = useState<string | null>(null);
  const [resentNotice, setResentNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(Boolean(initialToken));
  const [error, setError] = useState<string | null>(null);

  const destination = safeNextPath(next);

  useEffect(() => {
    if (!initialToken) return;
    if (typeof window !== "undefined") {
      window.history.replaceState(null, "", "/verify-email");
    }
    if (attemptedTokenRef.current === initialToken) return;
    attemptedTokenRef.current = initialToken;

    void (async () => {
      try {
        const res = await apiSend<AccountSnapshot>("POST", "/auth/email/verify", {
          token: initialToken,
        });
        setVerifiedEmail(res.email ?? initialEmail ?? "your email");
        setError(null);
      } catch (err) {
        setError(
          err instanceof ApiError
            ? err.message
            : "This verification link has expired. Enter the 6-digit code or request a new email.",
        );
      } finally {
        setBusy(false);
      }
    })();
  }, [initialToken, initialEmail]);

  async function submitCode(e: FormEvent) {
    e.preventDefault();
    const cleanedEmail = normalizeEmailInput(email);
    const digits = code.replace(/\D/g, "");
    if (!isValidEmailInput(cleanedEmail)) {
      setError("Enter the email address you want to verify.");
      return;
    }
    if (digits.length !== 6) {
      setError("Enter the 6-digit verification code.");
      return;
    }

    setError(null);
    setBusy(true);
    try {
      const res = await apiSend<AccountSnapshot>("POST", "/auth/email/verify", {
        email: cleanedEmail,
        code: digits,
      });
      setVerifiedEmail(res.email ?? cleanedEmail);
      router.refresh();
    } catch (err) {
      setError(
        err instanceof ApiError
          ? err.message
          : "That code didn't work. Check the digits and try again.",
      );
      setCode("");
    } finally {
      setBusy(false);
    }
  }

  async function resendEmail() {
    setError(null);
    setResentNotice(null);
    setBusy(true);
    try {
      const cleaned = normalizeEmailInput(email);
      const res = await apiSend<{ sent: boolean; email: string }>(
        "POST",
        "/auth/email/send-verification",
        cleaned && isValidEmailInput(cleaned) ? { email: cleaned } : {},
      );
      setEmail(res.email);
      setResentNotice(`Verification email sent to ${res.email}.`);
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) {
        setError("Sign in first so we know which account to send a verification email for.");
      } else {
        setError(
          err instanceof ApiError
            ? err.message
            : "Couldn't send the verification email right now.",
        );
      }
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="float p-6 sm:p-8" aria-labelledby="verify-email-title">
      <h1 id="verify-email-title" className="h-page">
        {verifiedEmail ? "Email verified" : "Verify your email"}
      </h1>
      <p className="soft mt-3 mb-6 text-base">
        {verifiedEmail
          ? `Your email (${verifiedEmail}) is verified for password resets and account recovery.`
          : busy && initialToken
            ? "Checking your verification link…"
            : email
              ? `Enter the 6-digit code sent to ${email}, or click the link in that email.`
              : "Enter your email address and the 6-digit verification code from your inbox."}
      </p>

      {verifiedEmail ? (
        <div className="flex flex-col gap-3">
          <Link href={destination} className="btn btn-primary w-full">
            Continue to studio
          </Link>
        </div>
      ) : (
        <form onSubmit={submitCode} noValidate className="flex flex-col gap-4">
          <div>
            <label htmlFor="verify-email-input" className="field-label">
              Email address
            </label>
            <input
              id="verify-email-input"
              type="email"
              autoComplete="email"
              required
              className="field"
              placeholder="you@studio.com"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
            />
          </div>

          <div>
            <label htmlFor="verify-code" className="field-label">
              6-digit verification code
            </label>
            <input
              id="verify-code"
              type="text"
              inputMode="numeric"
              autoComplete="one-time-code"
              maxLength={6}
              required
              className="field field-code"
              placeholder="••••••"
              value={code}
              onChange={(e) => setCode(e.target.value.replace(/\D/g, "").slice(0, 6))}
            />
          </div>

          {resentNotice ? (
            <p className="tag tag-good m-0 justify-center py-2 text-center text-sm">
              {resentNotice}
            </p>
          ) : null}

          <p role="alert" className="field-error m-0 min-h-[1.2em]">
            {error}
          </p>

          <button type="submit" className="btn btn-primary w-full" disabled={busy}>
            {busy ? "Verifying…" : "Verify email"}
          </button>

          <button
            type="button"
            className="btn btn-ghost w-full"
            onClick={() => void resendEmail()}
            disabled={busy}
          >
            Resend verification email
          </button>

          {sent ? (
            <Link href={destination} className="btn btn-quiet w-full">
              Skip for now — go to studio
            </Link>
          ) : (
            <Link href="/sign-in" className="btn btn-quiet w-full">
              Back to sign in
            </Link>
          )}
        </form>
      )}

      <AuthLegalLinks />
    </section>
  );
}
