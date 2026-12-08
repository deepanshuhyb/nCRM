import type { QuickReply, QuickReplyCategory } from "./types";

export const QUICK_REPLY_CATEGORY_LABEL: Record<QuickReplyCategory, string> = {
  fees: "Fees",
  trial: "Trial",
  schedule: "Schedule",
  general: "General",
};

export type QuickReplyVariables = {
  name?: string | null;
  studio: string;
  inquiryUrl?: string | null;
};

const PLACEHOLDER_RE = /\{\{\s*(name|studio|inquiry_url)\s*\}\}/g;

/**
 * Replace `{{name}}`, `{{studio}}`, and `{{inquiry_url}}` in a single pass
 * so replacement text itself is never re-expanded.
 */
export function fillQuickReplyVariables(templateBody: string, vars: QuickReplyVariables): string {
  const cleanName = vars.name?.trim() ? vars.name.trim() : "there";
  const cleanStudio = vars.studio.trim() || "our studio";
  const cleanUrl = vars.inquiryUrl?.trim() ? vars.inquiryUrl.trim() : "";

  return templateBody.replace(PLACEHOLDER_RE, (_, key: string) => {
    if (key === "name") return cleanName;
    if (key === "studio") return cleanStudio;
    if (key === "inquiry_url") return cleanUrl;
    return "";
  });
}

/** Case-insensitive search & category filter over saved quick replies. */
export function filterQuickReplies(
  items: QuickReply[],
  query: string,
  category: QuickReplyCategory | "all",
): QuickReply[] {
  const q = query.trim().toLowerCase();
  return items.filter((item) => {
    if (category !== "all" && item.category !== category) return false;
    if (!q) return true;
    return item.title.toLowerCase().includes(q) || item.body.toLowerCase().includes(q);
  });
}
