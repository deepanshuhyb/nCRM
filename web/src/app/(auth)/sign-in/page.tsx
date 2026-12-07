import type { Metadata } from "next";

import { getGoogleAuthEnabled, getSignupEnabled } from "@/lib/api-server";
import { safeNextPath } from "@/lib/safe-redirect";

import { SignInForm } from "./sign-in-form";

export const dynamic = "force-dynamic";
export const metadata: Metadata = { title: "Sign in" };

export default async function SignInPage({ searchParams }: PageProps<"/sign-in">) {
  const [params, signupEnabled, googleEnabled] = await Promise.all([
    searchParams,
    getSignupEnabled(),
    getGoogleAuthEnabled(),
  ]);
  const next = safeNextPath(typeof params.next === "string" ? params.next : null);
  const phone = typeof params.phone === "string" ? params.phone.slice(0, 20) : "";
  return (
    <SignInForm
      next={next}
      initialPhone={phone}
      signupEnabled={signupEnabled}
      googleEnabled={googleEnabled}
    />
  );
}
