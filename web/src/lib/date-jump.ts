const ISO_DATE_RE = /^\d{4}-\d{2}-\d{2}$/;

/** Return true when `value` is a `YYYY-MM-DD` string inside `[min, max]`. */
export function isValidJumpDate(value: string, min: string, max: string): boolean {
  if (!ISO_DATE_RE.test(value)) return false;
  return value >= min && value <= max;
}

/** Build a route URL preserving extra query params and omitting default date values. */
export function buildDateJumpHref({
  basePath,
  paramName = "date",
  nextDate,
  defaultDate,
  extraParams,
}: {
  basePath: string;
  paramName?: string;
  nextDate: string;
  defaultDate?: string;
  extraParams?: Record<string, string | undefined>;
}): string {
  const sp = new URLSearchParams();
  if (extraParams) {
    for (const [key, val] of Object.entries(extraParams)) {
      if (val) sp.set(key, val);
    }
  }
  if (!defaultDate || nextDate !== defaultDate) {
    sp.set(paramName, nextDate);
  }
  const qs = sp.toString();
  return `${basePath}${qs ? `?${qs}` : ""}`;
}
