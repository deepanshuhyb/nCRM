/** Client-side account validation helpers matching server rules in `ncrm-core`. */

export function normalizeEmailInput(raw: string): string {
  return raw.trim().toLowerCase();
}

export function looksLikeEmail(identifier: string): boolean {
  return identifier.trim().includes("@");
}

export function isValidEmailInput(raw: string): boolean {
  const email = normalizeEmailInput(raw);
  if (email.length < 3 || email.length > 254) return false;
  if (/\s/.test(email)) return false;

  const at = email.indexOf("@");
  if (at <= 0 || at !== email.lastIndexOf("@")) return false;

  const local = email.slice(0, at);
  const domain = email.slice(at + 1);
  if (local.length === 0 || local.length > 64) return false;
  if (
    domain.length < 3 ||
    domain.length > 253 ||
    !domain.includes(".") ||
    domain.startsWith(".") ||
    domain.endsWith(".") ||
    domain.includes("..")
  ) {
    return false;
  }
  return true;
}

export function validatePasswordInput(password: string): string | null {
  if (password.length < 8) return "Password must be at least 8 characters.";
  if (password.length > 128) return "Password must be 128 characters or fewer.";
  return null;
}

const TIMEZONE_ALIASES: Record<string, string> = {
  "Asia/Calcutta": "Asia/Kolkata",
  "Asia/Bombay": "Asia/Kolkata",
  "Asia/Madras": "Asia/Kolkata",
  "Asia/Rangoon": "Asia/Yangon",
  "Asia/Saigon": "Asia/Ho_Chi_Minh",
  "Asia/Katmandu": "Asia/Kathmandu",
  "Asia/Dacca": "Asia/Dhaka",
  "Europe/Kiev": "Europe/Kyiv",
  "America/Buenos_Aires": "America/Argentina/Buenos_Aires",
  "Pacific/Enderbury": "Pacific/Kanton",
  "Etc/GMT": "UTC",
};

export function normalizeTimezoneInput(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "Asia/Kolkata";
  return TIMEZONE_ALIASES[trimmed] ?? trimmed;
}
