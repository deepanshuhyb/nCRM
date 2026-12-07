"use client";

import Link from "next/link";
import { useCallback, useSyncExternalStore } from "react";

import { Icon } from "@/components/icons";
import { SectionHeader } from "@/components/ui";

export interface SetupStep {
  title: string;
  detail: string;
  done: boolean;
  href: string | null;
  action: string;
  secondaryHref?: string | null;
  secondaryAction?: string;
}

const STORAGE_EVENT = "ncrm:setup-dismissed";

export function SetupChecklist({
  orgId,
  orgName,
  steps,
}: {
  orgId: string;
  orgName: string;
  steps: SetupStep[];
}) {
  const remaining = steps.filter((s) => !s.done).length;
  const storageKey = `ncrm_setup_dismissed:${orgId}`;

  const subscribe = useCallback((onChange: () => void) => {
    window.addEventListener("storage", onChange);
    window.addEventListener(STORAGE_EVENT, onChange);
    return () => {
      window.removeEventListener("storage", onChange);
      window.removeEventListener(STORAGE_EVENT, onChange);
    };
  }, []);

  const dismissed = useSyncExternalStore(
    subscribe,
    () => {
      try {
        return window.localStorage.getItem(storageKey) === "1";
      } catch {
        return false;
      }
    },
    () => false,
  );

  if (remaining === 0) return null;

  function toggleDismiss(next: boolean) {
    try {
      if (next) {
        window.localStorage.setItem(storageKey, "1");
      } else {
        window.localStorage.removeItem(storageKey);
      }
      window.dispatchEvent(new Event(STORAGE_EVENT));
    } catch {
      // Ignore storage errors in restricted browsers.
    }
  }

  if (dismissed) {
    return (
      <div className="panel flex flex-wrap items-center justify-between gap-3 px-4 py-3">
        <p className="caption m-0">
          {remaining} onboarding {remaining === 1 ? "step" : "steps"} left for {orgName}.
        </p>
        <button
          type="button"
          className="btn btn-ghost min-h-[40px]"
          onClick={() => toggleDismiss(false)}
        >
          Show setup checklist
        </button>
      </div>
    );
  }

  return (
    <section aria-labelledby="setup-title" className="panel flex flex-col gap-3 p-5 sm:p-6">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0 flex-1">
          <SectionHeader
            id="setup-title"
            title={`${remaining} ${remaining === 1 ? "step" : "steps"} to get ${orgName} running`}
            aside={`${steps.length - remaining} of ${steps.length} done`}
          />
        </div>
        <button
          type="button"
          className="btn btn-ghost min-h-[40px]"
          onClick={() => toggleDismiss(true)}
        >
          Dismiss
        </button>
      </div>
      <ol className="m-0 flex list-none flex-col gap-1.5 p-0">
        {steps.map((s) => (
          <li
            key={s.title}
            className="row flex min-h-[60px] flex-col items-stretch justify-between gap-3 px-3.5 py-3 sm:flex-row sm:items-center"
          >
            <div className="flex min-w-0 flex-1 items-start gap-3 sm:items-center">
              <span
                className={`flex size-7 shrink-0 items-center justify-center rounded-full ${
                  s.done ? "tag-good" : "tag-quiet"
                }`}
              >
                {s.done ? <Icon name="check" size={16} /> : null}
              </span>
              <div className="min-w-0">
                <span className={`block font-semibold ${s.done ? "muted" : ""}`}>
                  {s.title}
                  <span className="sr-only">{s.done ? " (done)" : " (to do)"}</span>
                </span>
                <span className="caption block">{s.detail}</span>
              </div>
            </div>
            {!s.done ? (
              <div className="flex flex-wrap items-center gap-2">
                {s.secondaryHref && s.secondaryAction ? (
                  <Link href={s.secondaryHref} className="btn btn-ghost min-h-[40px]">
                    {s.secondaryAction}
                  </Link>
                ) : null}
                {s.href ? (
                  <Link href={s.href} className="btn btn-dark min-h-[40px]">
                    {s.action}
                  </Link>
                ) : null}
              </div>
            ) : null}
          </li>
        ))}
      </ol>
    </section>
  );
}
