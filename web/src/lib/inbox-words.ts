import { formatPhone } from "./format";
import type { Conversation, InboxChannel } from "./types";

export function channelLabel(channel: InboxChannel): string {
  return channel === "instagram" ? "Instagram" : "WhatsApp";
}

/** What to call the other person: studio contact name, IG profile/@handle, or formatted phone. */
export function whoIs(
  c: Pick<Conversation, "channel" | "contact_name" | "profile_name" | "external_handle" | "external_user_id" | "phone">,
): string {
  if (c.contact_name) return c.contact_name;
  if (c.channel === "instagram") {
    const handle = c.external_handle ? `@${c.external_handle}` : null;
    if (c.profile_name && handle && c.profile_name !== c.external_handle && c.profile_name !== handle) {
      return `${c.profile_name} (${handle})`;
    }
    return c.profile_name ?? handle ?? c.external_user_id ?? "Instagram user";
  }
  return c.phone ? formatPhone(c.phone) : c.profile_name ?? "Customer";
}

/** "23 Nov", from YYYY-MM-DD. */
export function dayLabel(day: string): string {
  const [, m, d] = day.split("-").map(Number);
  return `${d} ${["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][m - 1]}`;
}

/**
 * For a list: the time if it was today, otherwise the date. Both come
 * from the API already in the studio's own time, so nothing here depends
 * on where the server or the browser happens to be.
 */
export function whenShort(c: Pick<Conversation, "last_on" | "last_at">, today: string): string {
  return c.last_on === today ? c.last_at : dayLabel(c.last_on);
}
