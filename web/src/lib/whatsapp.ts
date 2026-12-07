/**
 * Build a WhatsApp click-to-chat URL (`https://wa.me/<digits>?text=...`) without any API keys.
 * Returns `null` when the phone number cannot represent a valid international E.164 digit sequence.
 */
export function whatsAppShareUrl(phone: string, message: string): string | null {
  const digits = phone.replace(/\D/g, "").replace(/^0+/, "");
  if (digits.length < 8 || digits.length > 15) return null;
  return `https://wa.me/${digits}?text=${encodeURIComponent(message)}`;
}
