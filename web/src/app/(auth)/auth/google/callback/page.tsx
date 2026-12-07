import type { Metadata } from "next";
import { GoogleCallbackView } from "./google-callback";

export const dynamic = "force-dynamic";
export const metadata: Metadata = {
  title: "Signing in with Google — ncrm",
};

export default async function GoogleCallbackPage({
  searchParams,
}: {
  searchParams: Promise<{ code?: string; state?: string; error?: string }>;
}) {
  const params = await searchParams;
  const code = typeof params.code === "string" ? params.code.slice(0, 2048) : "";
  const state = typeof params.state === "string" ? params.state.slice(0, 256) : "";
  const oauthError = typeof params.error === "string" ? params.error.slice(0, 128) : "";
  return <GoogleCallbackView code={code} state={state} oauthError={oauthError} />;
}
