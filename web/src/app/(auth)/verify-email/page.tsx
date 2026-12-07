import type { Metadata } from "next";
import { safeNextPath } from "@/lib/safe-redirect";
import { VerifyEmailForm } from "./verify-email-form";

export const metadata: Metadata = {
  title: "Verify email — ncrm",
};

export default async function VerifyEmailPage({
  searchParams,
}: {
  searchParams: Promise<{ token?: string; email?: string; sent?: string; next?: string }>;
}) {
  const params = await searchParams;
  const token = typeof params.token === "string" ? params.token.slice(0, 256) : "";
  const email = typeof params.email === "string" ? params.email.slice(0, 254) : "";
  const sent = params.sent === "1";
  const next = safeNextPath(typeof params.next === "string" ? params.next : "/");
  return <VerifyEmailForm initialToken={token} initialEmail={email} sent={sent} next={next} />;
}
