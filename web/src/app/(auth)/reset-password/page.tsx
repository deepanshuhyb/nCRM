import type { Metadata } from "next";
import { ResetPasswordForm } from "./reset-password-form";

export const metadata: Metadata = {
  title: "Choose a new password — ncrm",
};

export default async function ResetPasswordPage({
  searchParams,
}: {
  searchParams: Promise<{ token?: string; email?: string }>;
}) {
  const params = await searchParams;
  const token = typeof params.token === "string" ? params.token.slice(0, 256) : "";
  const email = typeof params.email === "string" ? params.email.slice(0, 254) : "";
  return <ResetPasswordForm initialToken={token} initialEmail={email} />;
}
