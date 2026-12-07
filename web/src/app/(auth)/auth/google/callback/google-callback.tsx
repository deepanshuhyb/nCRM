"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useRef, useState } from "react";
import { AuthLegalLinks } from "@/components/auth-fields";
import { ApiError, apiSend } from "@/lib/api-client";
import { safeNextPath } from "@/lib/safe-redirect";

type ExchangeResult =
  | { status: "signed_in"; next_path: string }
  | { status: "needs_signup"; signup_token: string; email: string; name: string };

export function GoogleCallbackView({
  code,
  state,
  oauthError,
}: {
  code: string;
  state: string;
  oauthError: string;
}) {
  const router = useRouter();
  const attemptedRef = useRef(false);
  const [error, setError] = useState<string | null>(() => {
    if (oauthError) return "Google sign-in was cancelled or denied.";
    if (!code || !state) return "Missing Google sign-in details. Start again from sign in.";
    return null;
  });

  useEffect(() => {
    if (typeof window !== "undefined") {
      window.history.replaceState(null, "", "/auth/google/callback");
    }
    if (oauthError || !code || !state) return;
    if (attemptedRef.current) return;
    attemptedRef.current = true;

    void (async () => {
      try {
        const res = await apiSend<ExchangeResult>("POST", "/auth/google/exchange", {
          code,
          state,
          redirect_uri: `${window.location.origin}/auth/google/callback`,
        });
        if (res.status === "signed_in") {
          router.replace(safeNextPath(res.next_path));
          router.refresh();
          return;
        }
        router.replace(`/sign-up?google=${encodeURIComponent(res.signup_token)}`);
      } catch (err) {
        setError(
          err instanceof ApiError
            ? err.message
            : "Could not complete Google sign-in. Try again.",
        );
      }
    })();
  }, [code, state, oauthError, router]);

  return (
    <section className="float p-6 sm:p-8" aria-labelledby="google-cb-title">
      <h1 id="google-cb-title" className="h-page">
        {error ? "Google sign-in didn't finish" : "Signing you in…"}
      </h1>
      <p className="soft mt-3 mb-6 text-base">
        {error
          ? "We couldn't sign you in with Google cleanly."
          : "Confirming your Google account and opening your studio."}
      </p>

      {error ? (
        <div className="flex flex-col gap-3">
          <p role="alert" className="field-error m-0">
            {error}
          </p>
          <Link href="/sign-in" className="btn btn-primary w-full">
            Back to sign in
          </Link>
          <Link href="/sign-up" className="btn btn-ghost w-full">
            Start a studio
          </Link>
        </div>
      ) : null}

      <AuthLegalLinks />
    </section>
  );
}
