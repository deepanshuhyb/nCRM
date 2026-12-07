"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useState, type FormEvent } from "react";
import {
  AuthDivider,
  AuthLegalLinks,
  GoogleAuthButton,
  PasswordField,
} from "@/components/auth-fields";
import { ApiError, apiSend } from "@/lib/api-client";
import {
  isValidEmailInput,
  normalizeEmailInput,
  normalizeTimezoneInput,
  validatePasswordInput,
} from "@/lib/auth-validation";
import type { SignupResponse } from "@/lib/types";

function slugify(input: string) {
  return input
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40);
}

export function SignUpForm({
  googleEnabled = false,
  initialGoogleToken = "",
}: {
  googleEnabled?: boolean;
  initialGoogleToken?: string;
}) {
  const router = useRouter();
  const [googleToken, setGoogleToken] = useState(initialGoogleToken);
  const [studioName, setStudioName] = useState("");
  const [slug, setSlug] = useState("");
  const [slugTouched, setSlugTouched] = useState(false);
  const [ownerName, setOwnerName] = useState("");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [ownerPhone, setOwnerPhone] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!initialGoogleToken) return;
    if (typeof window !== "undefined") {
      window.history.replaceState(null, "", "/sign-up");
    }
    let cancelled = false;
    void (async () => {
      try {
        const ticket = await apiSend<{ email: string; name: string }>(
          "GET",
          `/auth/google/ticket?token=${encodeURIComponent(initialGoogleToken)}`,
        );
        if (cancelled) return;
        setEmail(ticket.email);
        if (ticket.name) setOwnerName((prev) => prev || ticket.name);
      } catch (err) {
        if (cancelled) return;
        setGoogleToken("");
        setError(
          err instanceof ApiError
            ? "Your Google sign-up session expired. Continue with Google again or enter your email."
            : "Couldn't load your Google details. Enter your details or try Google again.",
        );
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [initialGoogleToken]);

  async function submit(e: FormEvent) {
    e.preventDefault();
    const cleanedStudio = studioName.trim();
    const cleanedSlug = slugify(slug || cleanedStudio);
    const cleanedOwner = ownerName.trim();
    const cleanedEmail = normalizeEmailInput(email);
    const cleanedPhone = ownerPhone.trim();

    if (!cleanedStudio || cleanedSlug.length < 3 || !cleanedOwner || !cleanedPhone) {
      setError("Fill in your studio name, address, name, and phone number.");
      return;
    }
    if (!googleToken) {
      if (!isValidEmailInput(cleanedEmail)) {
        setError("Enter a valid email address.");
        return;
      }
      const passwordProblem = validatePasswordInput(password);
      if (passwordProblem) {
        setError(passwordProblem);
        return;
      }
    } else if (password) {
      const passwordProblem = validatePasswordInput(password);
      if (passwordProblem) {
        setError(passwordProblem);
        return;
      }
    }

    setError(null);
    setBusy(true);
    try {
      const rawTz =
        typeof Intl !== "undefined"
          ? Intl.DateTimeFormat().resolvedOptions().timeZone
          : "Asia/Kolkata";
      const tz = normalizeTimezoneInput(rawTz || "Asia/Kolkata");

      const res = await apiSend<SignupResponse>("POST", "/onboarding/signup", {
        studio_name: cleanedStudio,
        slug: cleanedSlug,
        owner_name: cleanedOwner,
        owner_phone: cleanedPhone,
        ...(googleToken
          ? {
              google_signup_token: googleToken,
              ...(password ? { password } : {}),
            }
          : {
              email: cleanedEmail,
              password,
            }),
        timezone: tz,
      });

      if (res.signed_in) {
        if (res.next_step === "verify_email") {
          router.replace(`/verify-email?email=${encodeURIComponent(cleanedEmail)}&sent=1&next=/`);
        } else {
          router.replace("/");
        }
        router.refresh();
        return;
      }

      router.replace(`/sign-in?phone=${encodeURIComponent(cleanedPhone)}`);
    } catch (err) {
      setError(
        err instanceof ApiError
          ? err.message
          : "Couldn't create the studio. Try again.",
      );
      setBusy(false);
    }
  }

  return (
    <section className="float p-6 sm:p-8" aria-labelledby="sign-up-title">
      <h1 id="sign-up-title" className="h-page">
        Start a studio
      </h1>
      <p className="soft mt-3 mb-6 text-base">
        {googleToken
          ? "14-day free trial. Add your studio name and phone number to finish setting up with Google."
          : "14-day free trial. Set up your account with your work email and password."}
      </p>

      {!googleToken && googleEnabled ? (
        <>
          <GoogleAuthButton
            label="Continue with Google"
            next="/"
            disabled={busy}
            onError={setError}
          />
          <AuthDivider label="or create with email" />
        </>
      ) : null}

      <form onSubmit={submit} noValidate className="flex flex-col gap-4">
        <div>
          <label htmlFor="studio_name" className="field-label">
            Studio name
          </label>
          <input
            id="studio_name"
            type="text"
            required
            autoFocus
            className="field"
            maxLength={80}
            placeholder="Bandra Dance Collective"
            value={studioName}
            onChange={(e) => {
              const v = e.target.value;
              setStudioName(v);
              if (!slugTouched) setSlug(slugify(v));
            }}
          />
        </div>

        <div>
          <label htmlFor="slug" className="field-label">
            Studio URL address
          </label>
          <input
            id="slug"
            type="text"
            required
            className="field"
            maxLength={40}
            placeholder="bandra-dance"
            value={slug}
            onChange={(e) => {
              setSlugTouched(true);
              setSlug(e.target.value);
            }}
          />
          <p className="muted m-0 mt-1 text-xs">
            Inquiry link: /inquire/{slugify(slug || studioName) || "your-studio"}
          </p>
        </div>

        <div>
          <label htmlFor="owner_name" className="field-label">
            Your name
          </label>
          <input
            id="owner_name"
            type="text"
            autoComplete="name"
            required
            className="field"
            maxLength={80}
            placeholder="Asha Kulkarni"
            value={ownerName}
            onChange={(e) => setOwnerName(e.target.value)}
          />
        </div>

        <div>
          <div className="mb-1.5 flex items-center justify-between gap-2">
            <label htmlFor="email" className="field-label mb-0">
              Email address
            </label>
            {googleToken ? <span className="tag tag-good">Verified by Google</span> : null}
          </div>
          <input
            id="email"
            type="email"
            autoComplete="email"
            required
            readOnly={Boolean(googleToken)}
            className="field"
            maxLength={254}
            placeholder="asha@bandradance.com"
            value={email}
            onChange={(e) => setEmail(e.target.value)}
          />
        </div>

        <PasswordField
          id="password"
          label={googleToken ? "Password (optional)" : "Password"}
          value={password}
          onChange={setPassword}
          autoComplete="new-password"
          required={!googleToken}
          minLength={googleToken && !password ? undefined : 8}
          placeholder={googleToken ? "Optional with Google" : "At least 8 characters"}
          hint={
            googleToken
              ? "Optional — you can sign in with Google right away or add a password later in More."
              : "Use 8 or more characters. You can change it anytime in More."
          }
        />

        <div>
          <label htmlFor="owner_phone" className="field-label">
            Phone number
          </label>
          <input
            id="owner_phone"
            type="tel"
            autoComplete="tel"
            required
            className="field"
            maxLength={20}
            placeholder="98765 43210"
            value={ownerPhone}
            onChange={(e) => setOwnerPhone(e.target.value)}
          />
        </div>

        <p role="alert" className="field-error m-0 min-h-[1.2em]">
          {error}
        </p>

        <button type="submit" className="btn btn-primary w-full" disabled={busy}>
          {busy ? "Creating studio…" : "Create studio"}
        </button>

        {googleToken ? (
          <button
            type="button"
            className="btn btn-quiet w-full"
            disabled={busy}
            onClick={() => {
              setGoogleToken("");
              setEmail("");
              setError(null);
            }}
          >
            Use a different email instead
          </button>
        ) : null}

        <p className="soft m-0 mt-1 text-center text-sm">
          Already on ncrm?{" "}
          <Link href="/sign-in" className="font-semibold underline">
            Sign in
          </Link>
        </p>

        <AuthLegalLinks />
      </form>
    </section>
  );
}
