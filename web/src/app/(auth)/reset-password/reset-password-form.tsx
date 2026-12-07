"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useState, type FormEvent } from "react";
import { AuthLegalLinks, PasswordField } from "@/components/auth-fields";
import { ApiError, apiSend } from "@/lib/api-client";
import {
  isValidEmailInput,
  normalizeEmailInput,
  validatePasswordInput,
} from "@/lib/auth-validation";
import type { Me } from "@/lib/types";

export function ResetPasswordForm({
  initialToken = "",
  initialEmail = "",
}: {
  initialToken?: string;
  initialEmail?: string;
}) {
  const router = useRouter();
  const [token, setToken] = useState(initialToken);
  const [email, setEmail] = useState(initialEmail);
  const [code, setCode] = useState("");
  const [password, setPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (initialToken && typeof window !== "undefined") {
      window.history.replaceState(null, "", "/reset-password");
    }
  }, [initialToken]);

  async function submit(e: FormEvent) {
    e.preventDefault();

    const passwordProblem = validatePasswordInput(password);
    if (passwordProblem) {
      setError(passwordProblem);
      return;
    }
    if (password !== confirmPassword) {
      setError("Passwords do not match.");
      return;
    }

    const body: Record<string, string> = { password };
    if (token) {
      body.token = token;
    } else {
      const cleanedEmail = normalizeEmailInput(email);
      const digits = code.replace(/\D/g, "");
      if (!isValidEmailInput(cleanedEmail)) {
        setError("Enter the email address on your account.");
        return;
      }
      if (digits.length !== 6) {
        setError("Enter the 6-digit reset code from your email.");
        return;
      }
      body.email = cleanedEmail;
      body.code = digits;
    }

    setError(null);
    setBusy(true);
    try {
      await apiSend<Me>("POST", "/auth/password/reset", body);
      router.replace("/");
      router.refresh();
    } catch (err) {
      setError(
        err instanceof ApiError
          ? err.message
          : "That reset link or code couldn't be verified. Request a new one.",
      );
      setBusy(false);
    }
  }

  return (
    <section className="float p-6 sm:p-8" aria-labelledby="reset-title">
      <h1 id="reset-title" className="h-page">
        Choose a new password
      </h1>
      <p className="soft mt-3 mb-6 text-base">
        {token
          ? "Set a new password for your ncrm account. Any older sessions will be signed out."
          : "Enter your email address, the 6-digit code we emailed you, and your new password."}
      </p>

      <form onSubmit={submit} noValidate className="flex flex-col gap-4">
        {!token ? (
          <>
            <div>
              <label htmlFor="reset-email" className="field-label">
                Email address
              </label>
              <input
                id="reset-email"
                type="email"
                autoComplete="email"
                required
                autoFocus
                className="field"
                placeholder="you@studio.com"
                value={email}
                onChange={(e) => setEmail(e.target.value)}
              />
            </div>

            <div>
              <label htmlFor="reset-code" className="field-label">
                6-digit reset code
              </label>
              <input
                id="reset-code"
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
          </>
        ) : null}

        <PasswordField
          id="new-password"
          label="New password"
          value={password}
          onChange={setPassword}
          autoComplete="new-password"
          minLength={8}
          hint="Use 8 or more characters."
        />

        <PasswordField
          id="confirm-password"
          label="Confirm new password"
          value={confirmPassword}
          onChange={setConfirmPassword}
          autoComplete="new-password"
          placeholder="Re-enter your password"
          minLength={8}
        />

        <p role="alert" className="field-error m-0 min-h-[1.2em]">
          {error}
        </p>

        <button type="submit" className="btn btn-primary w-full" disabled={busy}>
          {busy ? "Updating password…" : "Save password & sign in"}
        </button>

        {token ? (
          <button
            type="button"
            className="btn btn-ghost w-full"
            onClick={() => {
              setToken("");
              setError(null);
            }}
            disabled={busy}
          >
            Enter 6-digit code instead
          </button>
        ) : (
          <Link href="/forgot-password" className="btn btn-ghost w-full">
            Request a new code
          </Link>
        )}

        <Link href="/sign-in" className="btn btn-quiet w-full">
          Back to sign in
        </Link>
      </form>

      <AuthLegalLinks />
    </section>
  );
}
