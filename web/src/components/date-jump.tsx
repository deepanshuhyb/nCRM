"use client";

import { useRouter } from "next/navigation";

import { buildDateJumpHref, isValidJumpDate } from "@/lib/date-jump";

/** Direct date picker paired with Day before / Day after navigation. */
export function DateJump({
  basePath,
  paramName = "date",
  value,
  min,
  max,
  defaultDate,
  extraParams,
  label = "Jump to date",
}: {
  basePath: string;
  paramName?: string;
  value: string;
  min: string;
  max: string;
  defaultDate?: string;
  extraParams?: Record<string, string | undefined>;
  label?: string;
}) {
  const router = useRouter();

  function onChange(next: string) {
    if (!isValidJumpDate(next, min, max)) return;
    router.push(
      buildDateJumpHref({
        basePath,
        paramName,
        nextDate: next,
        defaultDate,
        extraParams,
      }),
    );
  }

  return (
    <label className="inline-flex items-center">
      <span className="sr-only">{label}</span>
      <input
        type="date"
        aria-label={label}
        className="field min-h-[44px] w-auto py-2 text-sm"
        value={value}
        min={min}
        max={max}
        onChange={(e) => onChange(e.target.value)}
      />
    </label>
  );
}
