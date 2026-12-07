"use client";

import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";
import { PasswordField } from "@/components/auth-fields";
import { ApiError, apiSend } from "@/lib/api-client";
import {
  isValidEmailInput,
  normalizeEmailInput,
  validatePasswordInput,
} from "@/lib/auth-validation";
import { formatPhone } from "@/lib/format";
import type { AccountSnapshot } from "@/lib/types";

export function AccountSettingsPanel({
  phone,
  initialEmail,
  initialEmailVerified,
  initialHasPassword,
  initialGoogleLinked = false,
}: {
  phone: string;
  initialEmail: string | null;
  initialEmailVerified: boolean;
  initialHasPassword: boolean;
  initialGoogleLinked?: boolean;
}) {
  const router = useRouter();
  const [savedEmail, setSavedEmail] = useState(initialEmail ?? "");
  const [emailInput, setEmailInput] = useState(initialEmail ?? "");
  const [emailVerified, setEmailVerified] = useState(initialEmailVerified);
  const [hasPassword, setHasPassword] = useState(initialHasPassword);

  const [codeStep, setCodeStep] = useState(Boolean(initialEmail && !initialEmailVerified));
  const [verifyCode, setVerifyCode] = useState("");
  const [emailBusy, setEmailBusy] = useState(false);
  const [emailMsg, setEmailMsg] = useState<string | null>(null);
  const [emailErr, setEmailErr] = useState<string | null>(null);

  const [currentPassword, setCurrentPassword] = useState("");
  const [newPassword, setNewPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [pwBusy, setPwBusy] = useState(false);
  const [pwMsg, setPwMsg] = useState<string | null>(null);
  const [pwErr, setPwErr] = useState<string | null>(null);

  async function sendVerification(e: FormEvent) {
    e.preventDefault();
    const cleaned = normalizeEmailInput(emailInput);
    if (!isValidEmailInput(cleaned)) {
      setEmailErr("Enter a valid email address.");
      return;
    }
    setEmailErr(null);
    setEmailMsg(null);
    setEmailBusy(true);
    try {
      const res = await apiSend<{ sent: boolean; email: string }>(
        "POST",
        "/auth/email/send-verification",
        { email: cleaned },
      );
      if (res.email !== savedEmail) setEmailVerified(false);
      setSavedEmail(res.email);
      setEmailInput(res.email);
      setCodeStep(true);
      setEmailMsg(`Verification email and 6-digit code sent to ${res.email}.`);
      router.refresh();
    } catch (err) {
      setEmailErr(
        err instanceof ApiError
          ? err.message
          : "Couldn't update or send verification email right now.",
      );
    } finally {
      setEmailBusy(false);
    }
  }

  async function submitEmailCode(e: FormEvent) {
    e.preventDefault();
    const targetEmail = normalizeEmailInput(emailInput || savedEmail);
    const digits = verifyCode.replace(/\D/g, "");
    if (!isValidEmailInput(targetEmail)) {
      setEmailErr("Enter your email address first.");
      return;
    }
    if (digits.length !== 6) {
      setEmailErr("Enter the 6-digit verification code.");
      return;
    }
    setEmailErr(null);
    setEmailMsg(null);
    setEmailBusy(true);
    try {
      const snap = await apiSend<AccountSnapshot>("POST", "/auth/email/verify", {
        email: targetEmail,
        code: digits,
      });
      setSavedEmail(snap.email ?? targetEmail);
      setEmailInput(snap.email ?? targetEmail);
      setEmailVerified(snap.email_verified);
      setVerifyCode("");
      setCodeStep(false);
      setEmailMsg("Email verified.");
      router.refresh();
    } catch (err) {
      setEmailErr(
        err instanceof ApiError ? err.message : "That code didn't work. Try again.",
      );
    } finally {
      setEmailBusy(false);
    }
  }

  async function savePassword(e: FormEvent) {
    e.preventDefault();
    if (hasPassword && !currentPassword) {
      setPwErr("Enter your current password.");
      return;
    }
    const problem = validatePasswordInput(newPassword);
    if (problem) {
      setPwErr(problem);
      return;
    }
    if (newPassword !== confirmPassword) {
      setPwErr("New passwords do not match.");
      return;
    }
    setPwErr(null);
    setPwMsg(null);
    setPwBusy(true);
    try {
      await apiSend("POST", "/auth/password/change", {
        ...(hasPassword ? { current_password: currentPassword } : {}),
        new_password: newPassword,
      });
      setCurrentPassword("");
      setNewPassword("");
      setConfirmPassword("");
      setHasPassword(true);
      setPwMsg("Password saved.");
      router.refresh();
    } catch (err) {
      setPwErr(
        err instanceof ApiError ? err.message : "Couldn't save the password. Try again.",
      );
    } finally {
      setPwBusy(false);
    }
  }

  const unchangedVerified =
    emailVerified && normalizeEmailInput(emailInput) === savedEmail && savedEmail !== "";

  return (
    <section
      id="account"
      aria-labelledby="account-heading"
      className="panel mt-5 flex flex-col gap-5 p-5 sm:p-6"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 id="account-heading" className="h-section">
            Account &amp; sign-in
          </h2>
          <p className="caption m-0 mt-0.5">
            Phone: <strong className="text-[var(--ink)]">{formatPhone(phone)}</strong>
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          {initialGoogleLinked ? (
            <span className="tag tag-good">Google linked</span>
          ) : null}
          {emailVerified ? (
            <span className="tag tag-good">Email verified</span>
          ) : savedEmail ? (
            <span className="tag tag-attn">Email unverified</span>
          ) : (
            <span className="tag tag-quiet">No email yet</span>
          )}
        </div>
      </div>

      <form onSubmit={sendVerification} noValidate className="flex flex-col gap-3">
        <div>
          <label htmlFor="account-email" className="field-label">
            Sign-in &amp; recovery email
          </label>
          <input
            id="account-email"
            type="email"
            autoComplete="email"
            className="field"
            maxLength={254}
            placeholder="you@studio.com"
            value={emailInput}
            onChange={(e) => setEmailInput(e.target.value)}
          />
        </div>

        <button
          type="submit"
          className="btn btn-dark self-start"
          disabled={emailBusy || unchangedVerified}
        >
          {emailBusy
            ? "Sending…"
            : emailVerified && normalizeEmailInput(emailInput) !== savedEmail
              ? "Update email & verify"
              : "Send verification email"}
        </button>
      </form>

      {codeStep && !emailVerified ? (
        <form onSubmit={submitEmailCode} noValidate className="flex flex-wrap items-end gap-3">
          <div className="min-w-[180px] flex-1">
            <label htmlFor="account-email-code" className="field-label">
              6-digit verification code
            </label>
            <input
              id="account-email-code"
              type="text"
              inputMode="numeric"
              autoComplete="one-time-code"
              maxLength={6}
              className="field field-code"
              placeholder="••••••"
              value={verifyCode}
              onChange={(e) => setVerifyCode(e.target.value.replace(/\D/g, "").slice(0, 6))}
            />
          </div>
          <button type="submit" className="btn btn-primary" disabled={emailBusy}>
            {emailBusy ? "Checking…" : "Verify code"}
          </button>
        </form>
      ) : null}

      {emailMsg ? (
        <p className="tag tag-good m-0 self-start">{emailMsg}</p>
      ) : null}
      {emailErr ? (
        <p role="alert" className="field-error m-0">
          {emailErr}
        </p>
      ) : null}

      <hr className="border-0 border-t border-[var(--line)]" />

      <form onSubmit={savePassword} noValidate className="flex flex-col gap-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="h-card m-0">{hasPassword ? "Change password" : "Set a password"}</h3>
          {!hasPassword ? (
            <span className="tag tag-quiet">No password set yet</span>
          ) : null}
        </div>

        {hasPassword ? (
          <PasswordField
            id="current-password"
            label="Current password"
            value={currentPassword}
            onChange={setCurrentPassword}
            autoComplete="current-password"
            placeholder="Your current password"
          />
        ) : null}

        <PasswordField
          id="new-account-password"
          label={hasPassword ? "New password" : "Password"}
          value={newPassword}
          onChange={setNewPassword}
          autoComplete="new-password"
          minLength={8}
          hint="Use 8 or more characters. Other sessions stay safe and are signed out."
        />

        <PasswordField
          id="confirm-account-password"
          label="Confirm password"
          value={confirmPassword}
          onChange={setConfirmPassword}
          autoComplete="new-password"
          placeholder="Re-enter password"
          minLength={8}
        />

        {pwMsg ? <p className="tag tag-good m-0 self-start">{pwMsg}</p> : null}
        <p role="alert" className="field-error m-0 min-h-[1.2em]">
          {pwErr}
        </p>

        <button type="submit" className="btn btn-primary self-start" disabled={pwBusy}>
          {pwBusy ? "Saving…" : hasPassword ? "Update password" : "Set password"}
        </button>
      </form>
    </section>
  );
}
