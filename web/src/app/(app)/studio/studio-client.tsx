"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { formatRupees } from "@/lib/format";
import type {
  ApiKey,
  BillingSummary,
  FailedWebhookDelivery,
  IssuedApiKey,
  StudioWebhook,
  TelephonyProvider,
  TelephonySettings,
} from "@/lib/types";

function msg(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Try again.";
}

export function BillingPanel({ billing }: { billing: BillingSummary }) {
  const router = useRouter();
  const [gstin, setGstin] = useState(billing.gstin ?? "");
  const [gstPct, setGstPct] = useState(String(billing.gst_rate_bps / 100));
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function subscribe(planCode: string) {
    setBusy(true);
    setError(null);
    setSaved(null);
    try {
      if (billing.live_mode) {
        const res = await apiSend<{ checkout_url: string }>("POST", "/billing/checkout", {
          plan_code: planCode,
        });
        window.location.assign(res.checkout_url);
        return;
      }
      await apiSend("POST", "/billing/subscribe", { plan_code: planCode });
      setSaved("Subscription updated.");
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  async function cancelSub() {
    setBusy(true);
    setError(null);
    setSaved(null);
    try {
      await apiSend("POST", "/billing/cancel", {});
      setSaved("Renewal cancellation scheduled.");
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  async function saveTax(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    setSaved(null);
    try {
      const bps = Math.round((Number(gstPct) || 0) * 100);
      await apiSend("PUT", "/billing/tax", {
        gstin: gstin.trim() || null,
        gst_rate_bps: bps,
      });
      setSaved("Tax settings saved.");
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section aria-labelledby="billing-title" className="panel flex flex-col gap-4 p-5 sm:p-6">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 id="billing-title" className="h-section">
            {billing.live_mode ? "Studio subscription" : "Studio subscription (Test mode)"}
          </h2>
          <p className="muted m-0 mt-0.5 text-sm">
            Current plan: <strong>{billing.subscription.plan_code}</strong> ({billing.subscription.status}) · renews{" "}
            {billing.subscription.current_period_end.slice(0, 10)}
            {billing.subscription.cancel_at_period_end ? " · Cancels at period end" : ""}
          </p>
          {billing.subscription.status === "past_due" ? (
            <p role="alert" className="attn-text m-0 mt-1 text-sm font-semibold">
              Subscription payment is past due — renew a plan below to avoid service interruption.
            </p>
          ) : null}
        </div>
        {billing.subscription.status === "active" && !billing.subscription.cancel_at_period_end ? (
          <button type="button" className="btn btn-quiet text-sm" disabled={busy} onClick={cancelSub}>
            Cancel renewal
          </button>
        ) : null}
      </div>

      {billing.live_mode &&
      billing.subscription.gateway_checkout_url &&
      billing.subscription.status !== "active" ? (
        <div className="row flex flex-wrap items-center justify-between gap-2 p-3 text-sm">
          <span>A pending subscription checkout link is ready.</span>
          <a
            href={billing.subscription.gateway_checkout_url}
            className="btn btn-primary min-h-[40px] text-sm"
          >
            Complete checkout
          </a>
        </div>
      ) : null}

      <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
        {billing.plans
          .filter((p) => p.code !== "trial")
          .map((plan) => {
            const current = billing.subscription.plan_code === plan.code && billing.subscription.status === "active";
            return (
              <div key={plan.code} className="row flex flex-col justify-between gap-3 p-4">
                <div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-bold">{plan.name}</span>
                    <span className="font-bold tabular-nums">{formatRupees(plan.price_paise)}/mo</span>
                  </div>
                  <p className="soft m-0 mt-1 text-sm">{plan.description}</p>
                </div>
                <button
                  type="button"
                  className={current ? "btn btn-quiet w-full" : "btn btn-primary w-full"}
                  disabled={busy || current}
                  onClick={() => subscribe(plan.code)}
                >
                  {current
                    ? "Current plan"
                    : billing.live_mode
                      ? "Subscribe"
                      : "Activate (test checkout)"}
                </button>
              </div>
            );
          })}
      </div>

      <form onSubmit={saveTax} className="grid grid-cols-1 gap-3 border-t border-(--line) pt-3 sm:grid-cols-3">
        <div>
          <label htmlFor="tax-gstin" className="field-label">
            GSTIN <span className="muted font-normal">(optional, 15 chars)</span>
          </label>
          <input id="tax-gstin" className="field" maxLength={15} placeholder="29ABCDE1234F1Z5" value={gstin} onChange={(e) => setGstin(e.target.value)} />
        </div>
        <div>
          <label htmlFor="tax-rate" className="field-label">
            GST rate (%)
          </label>
          <input id="tax-rate" className="field" inputMode="decimal" value={gstPct} onChange={(e) => setGstPct(e.target.value)} />
        </div>
        <div className="flex items-end">
          <button type="submit" className="btn btn-ghost w-full" disabled={busy}>
            Save tax settings
          </button>
        </div>
      </form>

      <p role="alert" className="field-error m-0 empty:hidden">
        {error}
      </p>
      <p role="status" className="accent-text m-0 text-sm font-semibold empty:hidden">
        {saved}
      </p>

      {billing.invoices.length > 0 ? (
        <ul className="m-0 flex list-none flex-col gap-1.5 p-0" aria-label="Billing invoices">
          {billing.invoices.slice(0, 8).map((inv) => (
            <li key={inv.id}>
              <Link
                href={`/studio/invoices/${inv.id}`}
                className="row flex min-h-[44px] flex-wrap items-center justify-between gap-2 px-3 py-2 text-sm no-underline"
              >
                <span>
                  <strong>{inv.invoice_no}</strong> · {inv.plan_code}
                  {inv.test_mode ? " (test)" : ""}
                </span>
                <span className="font-semibold tabular-nums">
                  {formatRupees(inv.total_paise)} · {inv.status} →
                </span>
              </Link>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}

export function EmbeddedWhatsAppCard({
  oauthCode = null,
  oauthState = null,
  tokenExpired = false,
  hasStudioToken = false,
  igConnected = false,
  igAccountId: savedIgAccountId = null,
  igUsername = null,
  metaPageId: savedMetaPageId = null,
}: {
  oauthCode?: string | null;
  oauthState?: string | null;
  tokenExpired?: boolean;
  hasStudioToken?: boolean;
  igConnected?: boolean;
  igAccountId?: string | null;
  igUsername?: string | null;
  metaPageId?: string | null;
}) {
  const router = useRouter();
  const [phoneNumberId, setPhoneNumberId] = useState("");
  const [displayPhone, setDisplayPhone] = useState("");
  const [wabaId, setWabaId] = useState("");
  const [wabaToken, setWabaToken] = useState("");
  const [metaPageId, setMetaPageId] = useState("");
  const [igAccountId, setIgAccountId] = useState("");
  const [busy, setBusy] = useState(false);
  const [oauthBusy, setOauthBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const hasCallbackCode = Boolean(oauthCode);

  async function launchMetaOAuth() {
    setError(null);
    setOauthBusy(true);
    try {
      const redirectUri = `${window.location.origin}/studio`;
      const res = await apiSend<{ configured: boolean; auth_url: string | null; state?: string }>(
        "GET",
        `/onboarding/whatsapp/auth-url?redirect_uri=${encodeURIComponent(redirectUri)}`,
      );
      if (!res.configured || !res.auth_url || !res.state) {
        return setError("Meta Embedded Signup is not enabled on this server yet. Enter your Meta IDs below.");
      }
      window.sessionStorage.setItem("ncrm_meta_oauth_state", res.state);
      window.location.assign(res.auth_url);
    } catch (err) {
      setError(msg(err));
    } finally {
      setOauthBusy(false);
    }
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSaved(false);
    if (!phoneNumberId.trim() || !displayPhone.trim()) {
      return setError("Enter your Meta phone number ID and display phone.");
    }
    let validatedOAuthCode: string | null = null;
    if (oauthCode && !wabaToken.trim()) {
      const expectedState = window.sessionStorage.getItem("ncrm_meta_oauth_state");
      if (!expectedState || expectedState !== oauthState) {
        return setError("Meta authorization state expired. Click Connect with Meta again or paste a WABA token.");
      }
      validatedOAuthCode = oauthCode;
    }
    setBusy(true);
    try {
      await apiSend("POST", "/onboarding/whatsapp", {
        phone_number_id: phoneNumberId.trim(),
        display_phone: displayPhone.trim(),
        waba_id: wabaId.trim() || null,
        waba_token: wabaToken.trim() || null,
        oauth_code: validatedOAuthCode,
        redirect_uri: validatedOAuthCode ? `${window.location.origin}/studio` : null,
        meta_page_id: metaPageId.trim() || null,
        ig_account_id: igAccountId.trim() || null,
      });
      if (validatedOAuthCode) {
        window.sessionStorage.removeItem("ncrm_meta_oauth_state");
        window.history.replaceState(null, "", "/studio");
      }
      setWabaToken("");
      setSaved(true);
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section aria-labelledby="wa-connect-title" className="panel flex flex-col gap-3 p-5 sm:p-6">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 id="wa-connect-title" className="h-section">
            Meta WhatsApp &amp; Lead channels (Embedded Signup)
          </h2>
          <p className="muted m-0 mt-0.5 text-sm">
            Connect your verified Meta WhatsApp Business number, Facebook Page (Lead Ads), and Instagram handle.
          </p>
        </div>
        <button type="button" className="btn btn-ghost min-h-[44px] text-sm" disabled={oauthBusy || busy} onClick={launchMetaOAuth}>
          {oauthBusy ? "Opening Meta…" : "Connect with Meta OAuth"}
        </button>
      </div>
      {tokenExpired ? (
        <p role="alert" className="panel panel-attn m-0 p-3 text-sm font-semibold">
          WhatsApp rejected the current token (error 190). Re-authorize with Meta OAuth or save a new WABA token.
        </p>
      ) : hasStudioToken ? (
        <p className="m-0 text-sm font-semibold">Studio-specific Meta WABA token stored (encrypted).</p>
      ) : null}
      {igConnected ? (
        <p className="row m-0 p-3 text-sm">
          <strong>Instagram DMs linked</strong>
          {igUsername ? ` · @${igUsername}` : ""}
          {savedIgAccountId ? ` · IG ID ${savedIgAccountId}` : ""}
          {savedMetaPageId ? ` · Page ${savedMetaPageId}` : ""}
        </p>
      ) : null}
      {hasCallbackCode ? (
        <p role="status" className="row m-0 p-3 text-sm font-semibold">
          Meta authorization received — enter your Phone Number ID and Display Number below, then save to exchange your token.
        </p>
      ) : null}
      <form onSubmit={submit} className="flex flex-col gap-3">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div>
            <label htmlFor="wa-num-id" className="field-label">
              Meta phone number ID
            </label>
            <input id="wa-num-id" className="field" placeholder="100200300400" value={phoneNumberId} onChange={(e) => setPhoneNumberId(e.target.value)} />
          </div>
          <div>
            <label htmlFor="wa-disp" className="field-label">
              Display WhatsApp number
            </label>
            <input id="wa-disp" className="field" placeholder="+91 98110 00000" value={displayPhone} onChange={(e) => setDisplayPhone(e.target.value)} />
          </div>
        </div>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <div>
            <label htmlFor="wa-waba" className="field-label">
              WABA ID <span className="muted font-normal">(optional)</span>
            </label>
            <input id="wa-waba" className="field" value={wabaId} onChange={(e) => setWabaId(e.target.value)} />
          </div>
          <div>
            <label htmlFor="wa-page" className="field-label">
              Meta Page ID <span className="muted font-normal">(Lead Ads)</span>
            </label>
            <input id="wa-page" className="field" value={metaPageId} onChange={(e) => setMetaPageId(e.target.value)} />
          </div>
          <div>
            <label htmlFor="wa-ig" className="field-label">
              Instagram ID <span className="muted font-normal">(IG leads)</span>
            </label>
            <input id="wa-ig" className="field" value={igAccountId} onChange={(e) => setIgAccountId(e.target.value)} />
          </div>
        </div>
        <div>
          <label htmlFor="wa-tok" className="field-label">
            System user WABA token <span className="muted font-normal">(optional if using Meta OAuth or platform token)</span>
          </label>
          <input
            id="wa-tok"
            type="password"
            autoComplete="new-password"
            className="field"
            placeholder={hasStudioToken ? "•••••••• saved (leave blank to keep)" : "EAAG..."}
            value={wabaToken}
            onChange={(e) => setWabaToken(e.target.value)}
          />
        </div>
        <p role="alert" className="field-error m-0 empty:hidden">
          {error}
        </p>
        {saved ? <p role="status" className="m-0 text-sm font-semibold">Channels saved.</p> : null}
        <div>
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {busy ? "Connecting…" : "Connect channels"}
          </button>
        </div>
      </form>
    </section>
  );
}

export function ApiAndWebhooksCard({
  apiKeys,
  webhooks,
  failedDeliveries,
}: {
  apiKeys: ApiKey[];
  webhooks: StudioWebhook[];
  failedDeliveries: FailedWebhookDelivery[];
}) {
  const router = useRouter();
  const [keyName, setKeyName] = useState("");
  const [issuedToken, setIssuedToken] = useState<string | null>(null);
  const [hookUrl, setHookUrl] = useState("");
  const [hookSecret, setHookSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function retryDelivery(deliveryId: string) {
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/integrations/webhooks/deliveries/${deliveryId}/retry`, {});
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  async function createKey(e: FormEvent) {
    e.preventDefault();
    setError(null);
    if (!keyName.trim()) return setError("Name the API key.");
    setBusy(true);
    try {
      const issued = await apiSend<IssuedApiKey>("POST", "/integrations/api-keys", {
        name: keyName.trim(),
        scopes: ["students:read", "leads:write", "classes:read", "reports:read"],
      });
      setIssuedToken(issued.plaintext_token);
      setKeyName("");
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  async function revokeKey(id: string) {
    setBusy(true);
    setError(null);
    try {
      await apiSend("DELETE", `/integrations/api-keys/${id}`);
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  async function addWebhook(e: FormEvent) {
    e.preventDefault();
    setError(null);
    if (!hookUrl.trim() || !hookSecret.trim()) return setError("Enter an https URL and signing secret.");
    setBusy(true);
    try {
      await apiSend("POST", "/integrations/webhooks", {
        url: hookUrl.trim(),
        events: ["lead.created", "lead.converted"],
        secret: hookSecret.trim(),
      });
      setHookUrl("");
      setHookSecret("");
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  async function testWebhook(id: string) {
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/integrations/webhooks/${id}/test`, {});
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  async function removeWebhook(id: string) {
    setBusy(true);
    setError(null);
    try {
      await apiSend("DELETE", `/integrations/webhooks/${id}`);
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  const activeKeys = apiKeys.filter((k) => !k.revoked_at).length;

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center gap-3 px-6 font-semibold">
        <span>Developer API keys &amp; webhooks</span>
        <span className="ml-auto flex items-center gap-1.5">
          {failedDeliveries.length > 0 ? (
            <span className="tag tag-attn">{failedDeliveries.length} failed</span>
          ) : null}
          <span className="tag tag-quiet">
            {activeKeys} {activeKeys === 1 ? "key" : "keys"} · {webhooks.length} {webhooks.length === 1 ? "webhook" : "webhooks"}
          </span>
        </span>
      </summary>
      <div className="grid grid-cols-1 gap-[18px] border-t border-(--line) px-6 py-5 lg:grid-cols-2">
      <section aria-labelledby="apikeys-title" className="flex flex-col gap-3">
        <h2 id="apikeys-title" className="h-section">
          Public API keys (<code>/v1/*</code>)
        </h2>
        <form onSubmit={createKey} className="flex flex-wrap gap-2">
          <input
            aria-label="New API key label"
            className="field min-w-0 flex-1"
            maxLength={80}
            placeholder="Google Sheets / Website Zapier"
            value={keyName}
            onChange={(e) => setKeyName(e.target.value)}
          />
          <button type="submit" className="btn btn-primary" disabled={busy}>
            Create key
          </button>
        </form>
        {issuedToken ? (
          <div className="row p-3 text-sm">
            <strong>Copy this key now (shown once):</strong>{" "}
            <code className="break-all font-mono">{issuedToken}</code>
          </div>
        ) : null}
        {apiKeys.length === 0 ? (
          <p className="soft m-0 text-sm">No API keys created.</p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
            {apiKeys.map((k) => (
              <li key={k.id} className="row flex flex-wrap items-center justify-between gap-2 p-3 text-sm">
                <span>
                  <strong>{k.name}</strong> · <code>{k.key_prefix}…</code>
                  {k.revoked_at ? " · Revoked" : ""}
                </span>
                {!k.revoked_at ? (
                  <button type="button" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy} onClick={() => revokeKey(k.id)}>
                    Revoke
                  </button>
                ) : null}
              </li>
            ))}
          </ul>
        )}
      </section>

      <section aria-labelledby="webhooks-title" className="flex flex-col gap-3">
        <h2 id="webhooks-title" className="h-section">
          Outbound webhooks
        </h2>
        <form onSubmit={addWebhook} className="flex flex-col gap-2">
          <input
            aria-label="Webhook URL"
            className="field"
            placeholder="https://hooks.example.com/ncrm"
            value={hookUrl}
            onChange={(e) => setHookUrl(e.target.value)}
          />
          <div className="flex flex-wrap gap-2">
            <input
              aria-label="Signing secret"
              className="field min-w-0 flex-1"
              placeholder="Signing secret (12+ chars)"
              value={hookSecret}
              onChange={(e) => setHookSecret(e.target.value)}
            />
            <button type="submit" className="btn btn-primary" disabled={busy}>
              Add webhook
            </button>
          </div>
        </form>
        {webhooks.length === 0 ? (
          <p className="soft m-0 text-sm">No webhook endpoints.</p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
            {webhooks.map((w) => (
              <li key={w.id} className="row flex flex-wrap items-center justify-between gap-2 p-3 text-sm">
                <span className="min-w-0 flex-1 truncate font-semibold">
                  {w.url}
                  {w.failed_deliveries > 0 ? (
                    <span className="tag tag-attn ml-2">{w.failed_deliveries} failed</span>
                  ) : null}
                </span>
                <span className="inline-flex gap-1.5">
                  <button type="button" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy} onClick={() => testWebhook(w.id)}>
                    Test
                  </button>
                  <button type="button" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy} onClick={() => removeWebhook(w.id)}>
                    Delete
                  </button>
                </span>
              </li>
            ))}
          </ul>
        )}
        {failedDeliveries.length > 0 ? (
          <div className="mt-2 flex flex-col gap-2">
            <h3 className="m-0 text-sm font-bold text-[var(--attn)]">
              Failed webhook deliveries ({failedDeliveries.length})
            </h3>
            <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
              {failedDeliveries.map((d) => (
                <li key={d.id} className="row flex flex-wrap items-center justify-between gap-2 p-3 text-sm">
                  <div className="min-w-0 flex-1">
                    <div className="truncate font-semibold">{d.event_type} · {d.webhook_url}</div>
                    <div className="caption">
                      {d.last_status_code ? `HTTP ${d.last_status_code}` : "No HTTP response"} after {d.attempts}{" "}
                      {d.attempts === 1 ? "attempt" : "attempts"}
                    </div>
                  </div>
                  <button
                    type="button"
                    className="btn btn-ghost min-h-[40px] text-sm"
                    disabled={busy}
                    onClick={() => retryDelivery(d.id)}
                  >
                    Retry
                  </button>
                </li>
              ))}
            </ul>
          </div>
        ) : null}
      </section>
      {error ? (
        <p role="alert" className="field-error m-0 lg:col-span-2">
          {error}
        </p>
      ) : null}
      </div>
    </details>
  );
}

export function TelephonySettingsCard({ settings }: { settings: TelephonySettings }) {
  const router = useRouter();
  const [provider, setProvider] = useState<TelephonyProvider>(settings.provider);
  const [accountSid, setAccountSid] = useState(settings.account_sid ?? "");
  const [apiBase, setApiBase] = useState(settings.api_base ?? "");
  const [callerId, setCallerId] = useState(settings.caller_id ?? "");
  const [authToken, setAuthToken] = useState("");
  const [webhookSecret, setWebhookSecret] = useState("");
  const [hoursStart, setHoursStart] = useState(String(settings.calling_hours_start));
  const [hoursEnd, setHoursEnd] = useState(String(settings.calling_hours_end));
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function save(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setSaved(null);
    setError(null);
    try {
      await apiSend<TelephonySettings>("PUT", "/studio/telephony", {
        provider,
        account_sid: accountSid.trim() || null,
        api_base: apiBase.trim() || null,
        caller_id: callerId.trim() || null,
        auth_token: authToken.trim() || null,
        webhook_secret: webhookSecret.trim() || null,
        calling_hours_start: Number(hoursStart) || 9,
        calling_hours_end: Number(hoursEnd) || 21,
      });
      setAuthToken("");
      setWebhookSecret("");
      setSaved("Telephony provider settings saved.");
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center gap-3 px-6 font-semibold">
        <span>Cloud telephony &amp; calling API</span>
        <span className="ml-auto flex items-center gap-1.5">
          <span className="tag tag-quiet">{settings.provider}</span>
          {settings.caller_id ? (
            <span className="tag tag-good">{settings.caller_id}</span>
          ) : null}
        </span>
      </summary>
      <form
        onSubmit={(e) => void save(e)}
        className="grid grid-cols-1 gap-3 border-t border-(--line) px-6 py-5 sm:grid-cols-2"
      >
        <label className="flex flex-col gap-1">
          <span className="text-sm font-semibold">Provider</span>
          <select
            aria-label="Telephony provider"
            className="select"
            value={provider}
            onChange={(e) => setProvider(e.target.value as TelephonyProvider)}
          >
            <option value="test_mode">Test mode / simulator</option>
            <option value="twilio">Twilio</option>
            <option value="exotel">Exotel</option>
            <option value="ozonetel">Ozonetel</option>
          </select>
        </label>
        <label className="flex flex-col gap-1">
          <span className="text-sm font-semibold">Studio caller ID / DID</span>
          <input
            aria-label="Studio caller ID"
            className="field"
            placeholder="+918012345678"
            value={callerId}
            onChange={(e) => setCallerId(e.target.value)}
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="text-sm font-semibold">Account SID</span>
          <input
            aria-label="Telephony account SID"
            className="field"
            placeholder="AC..."
            value={accountSid}
            onChange={(e) => setAccountSid(e.target.value)}
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="text-sm font-semibold">API base URL (optional)</span>
          <input
            aria-label="Telephony API base URL"
            className="field"
            placeholder="https://api.twilio.com/2010-04-01"
            value={apiBase}
            onChange={(e) => setApiBase(e.target.value)}
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="text-sm font-semibold">
            Auth token {settings.has_auth_token ? "(configured)" : ""}
          </span>
          <input
            aria-label="Telephony auth token"
            type="password"
            className="field"
            placeholder={settings.has_auth_token ? "Leave blank to keep existing" : "Enter token"}
            value={authToken}
            onChange={(e) => setAuthToken(e.target.value)}
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="text-sm font-semibold">
            Webhook HMAC secret {settings.has_webhook_secret ? "(configured)" : ""}
          </span>
          <input
            aria-label="Telephony webhook secret"
            type="password"
            className="field"
            placeholder={settings.has_webhook_secret ? "Leave blank to keep existing" : "12+ character secret"}
            value={webhookSecret}
            onChange={(e) => setWebhookSecret(e.target.value)}
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="text-sm font-semibold">Calling hours start (0-23)</span>
          <input
            aria-label="Calling hours start"
            type="number"
            min={0}
            max={23}
            className="field"
            value={hoursStart}
            onChange={(e) => setHoursStart(e.target.value)}
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="text-sm font-semibold">Calling hours end (1-24)</span>
          <input
            aria-label="Calling hours end"
            type="number"
            min={1}
            max={24}
            className="field"
            value={hoursEnd}
            onChange={(e) => setHoursEnd(e.target.value)}
          />
        </label>
        <p className="caption m-0 sm:col-span-2">
          Inbound call webhook URL: <code>/webhooks/telephony/{provider}</code> (sign body with{" "}
          <code>X-Webhook-Signature: sha256=&lt;hmac&gt;</code>).
        </p>
        <div className="flex flex-wrap items-center gap-3 sm:col-span-2">
          <button type="submit" className="btn btn-primary min-h-[44px]" disabled={busy}>
            {busy ? "Saving…" : "Save telephony settings"}
          </button>
          {saved ? <span role="status" className="good-text text-sm font-semibold">{saved}</span> : null}
          {error ? <span role="alert" className="field-error text-sm">{error}</span> : null}
        </div>
      </form>
    </details>
  );
}
