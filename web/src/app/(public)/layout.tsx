import Link from "next/link";

import { Counts } from "@/components/ui";

export default function PublicLayout({ children }: LayoutProps<"/">) {
  return (
    <>
      <Counts />
      <main className="mx-auto flex min-h-dvh w-full min-w-0 max-w-[760px] flex-col justify-between gap-6 overflow-x-hidden px-[18px] py-8 sm:py-10">
        <div className="flex min-w-0 w-full flex-col gap-6">
          <header className="flex flex-wrap items-center justify-between gap-3">
            <Link href="/sign-in" className="brand text-[26px] no-underline">
              ncrm
            </Link>
            <nav aria-label="Account" className="flex flex-wrap items-center gap-2">
              <Link href="/sign-in" className="btn btn-quiet min-h-[44px] text-sm">
                Sign in
              </Link>
              <Link href="/sign-up" className="btn btn-primary min-h-[44px] text-sm">
                Start studio
              </Link>
            </nav>
          </header>
          {children}
        </div>
        <footer className="flex flex-wrap items-center justify-between gap-3 border-t border-(--line) pt-4 text-sm">
          <span className="muted">ncrm studio management</span>
          <nav aria-label="Legal" className="flex flex-wrap items-center gap-3">
            <Link href="/privacy" className="underline">
              Privacy
            </Link>
            <Link href="/terms" className="underline">
              Terms
            </Link>
            <Link href="/refunds" className="underline">
              Refunds
            </Link>
          </nav>
        </footer>
      </main>
    </>
  );
}
