/** Routes viewable without a session cookie. Keep aligned with `src/proxy.ts`. */
export const PUBLIC_PATHS = [
  "/sign-in",
  "/sign-up",
  "/forgot-password",
  "/reset-password",
  "/verify-email",
  "/auth/google/callback",
  "/privacy",
  "/terms",
  "/refunds",
] as const;

export function isPublicPath(pathname: string): boolean {
  if (PUBLIC_PATHS.some((p) => pathname === p || pathname.startsWith(`${p}/`))) {
    return true;
  }
  if (pathname.startsWith("/inquire/")) {
    const slug = pathname.slice("/inquire/".length);
    return slug.length > 0 && !slug.includes("/");
  }
  return false;
}
