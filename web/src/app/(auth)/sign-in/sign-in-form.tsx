"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";
import {
  AuthDivider,
  AuthLegalLinks,
  GoogleAuthButton,
  PasswordField,
} from "@/components/auth-fields";
import { ApiError, apiSend } from "@/lib/api-client";
import { looksLikeEmail } from "@/lib/auth-validation";
import { safeNextPath } from "@/lib/safe-redirect";
import type { Me } from "@/lib/types";

export function SignInForm({
  next,
  initialPhone = "",
  initialIdentifier = "",
  signupEnabled = false,
  googleEnabled = false,
}: {
  next: string;
  initialPhone?: string;
  initialIdentifier?: string;
  signupEnabled?: boolean;
  googleEnabled?: boolean;
}) {
  const router = useRouter();
  const [mode, setMode] = useState<"password" | "code">("password");
  const [identifier, setIdentifier] = useState(initialIdentifier || initialPhone);
  const [password, setPassword] = useState("");
  const [codeSent, setCodeSent] = useState(false);
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const destination = safeNextPath(next);

  async function submitPassword(e: FormEvent) {
    e.preventDefault();
    const cleaned = identifier.trim();
    if (!cleaned) {
      setError("Enter your email address or phone number.");
      return;
    }
    if (!password) {
      setError("Enter your password.");
      return;
    }
    setError(null);
    setBusy(true);
    try {
      await apiSend<Me>("POST", "/auth/login", { identifier: cleaned, password });
      router.replace(destination);
      router.refresh();
    } catch (err) {
      setError(
        err instanceof ApiError
          ? err.message
          : "Couldn't sign in right now. Try again.",
      );
      setBusy(false);
    }
  }

  async function requestCode(e: FormEvent) {
    e.preventDefault();
    const cleaned = identifier.trim();
    if (!cleaned) {
      setError("Enter your verified email or WhatsApp phone number.");
      return;
    }
    setError(null);
    setBusy(true);
    try {
      await apiSend("POST", "/auth/code", { identifier: cleaned });
      setCodeSent(true);
    } catch (err) {
      setError(
        err instanceof ApiError
          ? err.message
          : "Couldn't send a code right now. Try again.",
      );
    } finally {
      setBusy(false);
    }
  }

  async function submitCode(digits: string) {
    const cleaned = identifier.trim();
    setError(null);
    setBusy(true);
    try {
      await apiSend<Me>("POST", "/auth/verify", { identifier: cleaned, code: digits });
      router.replace(destination);
      router.refresh();
    } catch (err) {
      setError(
        err instanceof ApiError ? err.message : "That code didn't work. Try again.",
      );
      setCode("");
      setBusy(false);
    }
  }

  function verifyCode(e: FormEvent) {
    e.preventDefault();
    const digits = code.replace(/\D/g, "");
    if (digits.length < 6) {
      setError("Enter the 6-digit code.");
      return;
    }
    void submitCode(digits);
  }

  function switchMode(nextMode: "password" | "code") {
    setMode(nextMode);
    setCodeSent(false);
    setCode("");
    setError(null);
  }

  return (
    <section className="float p-6 sm:p-8" aria-labelledby="sign-in-title">
      <div>
        <h1 id="sign-in-title" className="h-page">
          {mode === "code" && codeSent ? "Enter the 6-digit code" : "Sign in"}
        </h1>
        <p className="soft mt-3 mb-6 text-base">
          {mode === "password"
            ? "Sign in with your studio email or phone number and password."
            : codeSent
              ? `We sent a 6-digit code to ${
                  looksLikeEmail(identifier) ? identifier.trim() : "your WhatsApp or verified contact"
                }.`
              : "Get a one-time 6-digit code on your verified email or studio WhatsApp."}
        </p>
      </div>

      {googleEnabled && !(mode === "code" && codeSent) ? (
        <>
          <GoogleAuthButton
            label="Continue with Google"
            next={destination}
            disabled={busy}
            onError={setError}
          />
          <AuthDivider label="or" />
        </>
      ) : null}

      {mode === "password" ? (
        <form onSubmit={submitPassword} noValidate className="flex flex-col gap-4">
          <div>
            <label htmlFor="identifier" className="field-label">
              Email or phone
            </label>
            <input
              id="identifier"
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

          <PasswordField
            id="password"
            label="Password"
            value={password}
            onChange={setPassword}
            autoComplete="current-password"
            placeholder="Your password"
            error={Boolean(error)}
          />

          <div className="-mt-2.5 -mb-1.5 flex justify-end">
            <Link
              href="/forgot-password"
              className="soft inline-flex min-h-[44px] items-center text-sm font-semibold underline"
            >
              Forgot password?
            </Link>
          </div>

          <p role="alert" className="field-error m-0 empty:hidden">
            {error}
          </p>

          <button type="submit" className="btn btn-primary w-full" disabled={busy}>
            {busy ? "Signing in…" : "Sign in"}
          </button>

          <button
            type="button"
            className="btn btn-ghost w-full"
            onClick={() => switchMode("code")}
            disabled={busy}
          >
            Use a 6-digit code instead
          </button>
        </form>
      ) : !codeSent ? (
        <form onSubmit={requestCode} noValidate className="flex flex-col gap-4">
          <div>
            <label htmlFor="code-identifier" className="field-label">
              Email or WhatsApp phone
            </label>
            <input
              id="code-identifier"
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

          <p role="alert" className="field-error m-0 empty:hidden">
            {error}
          </p>

          <button type="submit" className="btn btn-primary w-full" disabled={busy}>
            {busy ? "Sending…" : "Send 6-digit code"}
          </button>

          <button
            type="button"
            className="btn btn-ghost w-full"
            onClick={() => switchMode("password")}
            disabled={busy}
          >
            Use password instead
          </button>
        </form>
      ) : (
        <form onSubmit={verifyCode} noValidate className="flex flex-col gap-4">
          <div>
            <label htmlFor="code" className="field-label">
              6-digit code
            </label>
            <input
              id="code"
              type="text"
              inputMode="numeric"
              autoComplete="one-time-code"
              maxLength={6}
              autoFocus
              className="field field-code"
              placeholder="••••••"
              value={code}
              onChange={(e) => {
                const digits = e.target.value.replace(/\D/g, "").slice(0, 6);
                setCode(digits);
                if (digits.length === 6 && !busy) void submitCode(digits);
              }}
              aria-invalid={error ? "true" : undefined}
            />
          </div>

          <p role="alert" className="field-error m-0 empty:hidden">
            {error}
          </p>

          <button type="submit" className="btn btn-primary w-full" disabled={busy}>
            {busy ? "Checking…" : "Verify & sign in"}
          </button>

          <button
            type="button"
            className="btn btn-ghost w-full"
            disabled={busy}
            onClick={() => {
              setCodeSent(false);
              setCode("");
              setError(null);
            }}
          >
            Use a different contact
          </button>

          <button
            type="button"
            className="btn btn-quiet w-full"
            disabled={busy}
            onClick={() => switchMode("password")}
          >
            Use password instead
          </button>
        </form>
      )}

      {signupEnabled ? (
        <p className="soft m-0 mt-4 text-center text-sm">
          New to ncrm?{" "}
          <Link href="/sign-up" className="font-semibold underline">
            Create a studio
          </Link>
        </p>
      ) : null}

      <AuthLegalLinks />
    </section>
  );
}
