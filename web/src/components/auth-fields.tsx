"use client";

import Link from "next/link";
import { useState, useSyncExternalStore, type ReactNode } from "react";
import { ApiError, apiSend } from "@/lib/api-client";

const emptySubscribe = () => () => {};

/** Renders an email string only after hydration so upstream proxies cannot rewrite SSR text nodes. */
export function ClientEmailText({ email }: { email: string }) {
  const hydrated = useSyncExternalStore(
    emptySubscribe,
    () => true,
    () => false,
  );
  if (!hydrated) return null;
  return <>{email}</>;
}

export function GoogleAuthButton({
  label = "Continue with Google",
  next = "/",
  disabled = false,
  onError,
}: {
  label?: string;
  next?: string;
  disabled?: boolean;
  onError?: (msg: string | null) => void;
}) {
  const [busy, setBusy] = useState(false);

  async function launch() {
    onError?.(null);
    setBusy(true);
    try {
      const redirectUri = `${window.location.origin}/auth/google/callback`;
      const res = await apiSend<{ auth_url: string }>("POST", "/auth/google/start", {
        redirect_uri: redirectUri,
        next,
      });
      window.location.assign(res.auth_url);
    } catch (err) {
      onError?.(
        err instanceof ApiError
          ? err.message
          : "Couldn't start Google sign-in right now. Try again.",
      );
      setBusy(false);
    }
  }

  return (
    <button
      type="button"
      className="btn btn-ghost w-full"
      disabled={disabled || busy}
      onClick={() => void launch()}
    >
      <svg width="18" height="18" viewBox="0 0 18 18" aria-hidden="true">
        <path
          fill="#4285F4"
          d="M17.64 9.2c0-.64-.06-1.25-.16-1.84H9v3.48h4.84a4.14 4.14 0 0 1-1.8 2.72v2.26h2.92c1.7-1.57 2.68-3.88 2.68-6.62Z"
        />
        <path
          fill="#34A853"
          d="M9 18c2.43 0 4.47-.8 5.96-2.18l-2.92-2.26c-.8.54-1.84.86-3.04.86-2.34 0-4.32-1.58-5.03-3.7H.96v2.33A9 9 0 0 0 9 18Z"
        />
        <path
          fill="#FBBC05"
          d="M3.97 10.72A5.4 5.4 0 0 1 3.69 9c0-.6.1-1.17.28-1.72V4.95H.96A9 9 0 0 0 0 9c0 1.45.35 2.83.96 4.05l3.01-2.33Z"
        />
        <path
          fill="#EA4335"
          d="M9 3.58c1.32 0 2.5.45 3.44 1.35l2.58-2.58C13.46.89 11.43 0 9 0A9 9 0 0 0 .96 4.95l3.01 2.33C4.68 5.16 6.66 3.58 9 3.58Z"
        />
      </svg>
      <span>{busy ? "Connecting to Google…" : label}</span>
    </button>
  );
}

export function AuthDivider({ label = "or" }: { label?: string }) {
  return (
    <div className="my-4 flex items-center gap-3">
      <span className="h-px flex-1 bg-[var(--line)]" aria-hidden="true" />
      <span className="muted text-xs font-semibold uppercase tracking-wider">{label}</span>
      <span className="h-px flex-1 bg-[var(--line)]" aria-hidden="true" />
    </div>
  );
}

export function PasswordField({
  id,
  label,
  value,
  onChange,
  autoComplete,
  placeholder = "At least 8 characters",
  minLength,
  maxLength = 128,
  required = true,
  hint,
  error,
}: {
  id: string;
  label: string;
  value: string;
  onChange: (value: string) => void;
  autoComplete: "current-password" | "new-password";
  placeholder?: string;
  minLength?: number;
  maxLength?: number;
  required?: boolean;
  hint?: ReactNode;
  error?: boolean;
}) {
  const [shown, setShown] = useState(false);

  return (
    <div>
      <label htmlFor={id} className="field-label">
        {label}
      </label>
      <div className="relative">
        <input
          id={id}
          type={shown ? "text" : "password"}
          autoComplete={autoComplete}
          required={required}
          minLength={minLength}
          maxLength={maxLength}
          className="field pr-20"
          placeholder={placeholder}
          value={value}
          onChange={(e) => onChange(e.target.value)}
          aria-invalid={error ? "true" : undefined}
        />
        <button
          type="button"
          className="btn-quiet absolute top-1/2 right-1 min-w-[44px] -translate-y-1/2 rounded-lg px-2.5 text-xs font-bold"
          onClick={() => setShown((s) => !s)}
          aria-label={shown ? `Hide ${label.toLowerCase()}` : `Show ${label.toLowerCase()}`}
        >
          {shown ? "Hide" : "Show"}
        </button>
      </div>
      {hint ? <p className="muted m-0 mt-1 text-xs">{hint}</p> : null}
    </div>
  );
}

export function AuthLegalLinks() {
  return (
    <p className="soft m-0 mt-5 flex flex-wrap justify-center gap-4 text-sm">
      <Link href="/privacy" className="underline">
        Privacy
      </Link>
      <Link href="/terms" className="underline">
        Terms
      </Link>
      <Link href="/refunds" className="underline">
        Refunds
      </Link>
    </p>
  );
}
