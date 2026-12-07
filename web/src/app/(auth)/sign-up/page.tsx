import type { Metadata } from "next";
import Link from "next/link";

import { getGoogleAuthEnabled, getSignupEnabled } from "@/lib/api-server";

import { SignUpForm } from "./sign-up-form";

export const dynamic = "force-dynamic";
export const metadata: Metadata = { title: "Create studio" };

export default async function SignUpPage({
  searchParams,
}: {
  searchParams: Promise<{ google?: string }>;
}) {
  const [params, enabled, googleEnabled] = await Promise.all([
    searchParams,
    getSignupEnabled(),
    getGoogleAuthEnabled(),
  ]);
  const googleToken = typeof params.google === "string" ? params.google.slice(0, 256) : "";
  if (!enabled) {
    return (
      <section className="float p-6 sm:p-8" aria-labelledby="pilot-closed-title">
        <span className="tag tag-quiet">Invite-only pilot</span>
        <h1 id="pilot-closed-title" className="h-page mt-3">
          Studio sign-up is invite-only right now.
        </h1>
        <p className="soft mt-3 mb-6 text-base">
          Ask your ncrm administrator to create your studio workspace, then sign in with your
          mobile number.
        </p>
        <Link href="/sign-in" className="btn btn-primary w-full">
          Go to sign in
        </Link>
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
      </section>
    );
  }
  return <SignUpForm googleEnabled={googleEnabled} initialGoogleToken={googleToken} />;
}
