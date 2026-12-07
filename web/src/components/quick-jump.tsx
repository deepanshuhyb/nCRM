"use client";

import { useRouter } from "next/navigation";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

import { Icon } from "@/components/icons";
import { apiSend } from "@/lib/api-client";
import { formatPhone } from "@/lib/format";
import type { NavItem } from "@/lib/nav";
import { filterNavTargets } from "@/lib/quick-jump";
import type { Page, StudentListItem } from "@/lib/types";

/**
 * Global Quick Jump (Cmd/Ctrl+K) for jumping to any permitted page
 * or (when permitted) searching students by name or phone digits.
 */
export function QuickJump({
  items,
  canSearchStudents,
  compact = false,
}: {
  items: NavItem[];
  canSearchStudents: boolean;
  compact?: boolean;
}) {
  const router = useRouter();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [settled, setSettled] = useState<{ q: string; items: StudentListItem[] } | null>(null);

  const trimmed = query.trim();
  const searching = open && canSearchStudents && trimmed.length >= 2 && settled?.q !== trimmed;

  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        // Only the currently displayed trigger (desktop sidebar or mobile topbar) opens.
        if (triggerRef.current && triggerRef.current.offsetParent !== null) {
          e.preventDefault();
          setOpen((prev) => !prev);
        }
      } else if (e.key === "Escape" && open) {
        setOpen(false);
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const raf = requestAnimationFrame(() => inputRef.current?.focus());
    return () => cancelAnimationFrame(raf);
  }, [open]);

  useEffect(() => {
    if (!open || !canSearchStudents || trimmed.length < 2) return;
    let stale = false;
    const timer = setTimeout(async () => {
      try {
        const qs = new URLSearchParams({ q: trimmed.slice(0, 80), limit: "6" });
        const page = await apiSend<Page<StudentListItem>>("GET", `/students?${qs.toString()}`);
        if (!stale) setSettled({ q: trimmed, items: page.items });
      } catch {
        if (!stale) setSettled({ q: trimmed, items: [] });
      }
    }, 200);
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [open, canSearchStudents, trimmed]);

  function navigateTo(href: string) {
    setOpen(false);
    setQuery("");
    setSettled(null);
    router.push(href);
  }

  const pageMatches = filterNavTargets(items, trimmed);
  const studentMatches = canSearchStudents && trimmed.length >= 2 && settled?.q === trimmed ? settled.items : [];

  return (
    <>
      {compact ? (
        <button
          ref={triggerRef}
          type="button"
          className="btn btn-ghost btn-icon"
          onClick={() => setOpen(true)}
          aria-label="Quick jump"
          title="Quick jump (⌘K)"
        >
          <Icon name="search" size={18} />
        </button>
      ) : (
        <button
          ref={triggerRef}
          type="button"
          className="btn btn-ghost mb-3 min-h-[40px] w-full justify-between px-3 text-sm"
          onClick={() => setOpen(true)}
          aria-label="Quick jump"
        >
          <span className="inline-flex items-center gap-2">
            <Icon name="search" size={16} />
            <span>Quick jump</span>
          </span>
          <span className="caption">⌘K</span>
        </button>
      )}

      {open && typeof document !== "undefined"
        ? createPortal(
            <div
              className="fixed inset-0 z-50 flex items-start justify-center p-4 pt-12 sm:pt-20"
              style={{ background: "rgba(0, 0, 0, 0.45)" }}
              onClick={() => setOpen(false)}
            >
              <div
                role="dialog"
                aria-modal="true"
                aria-label="Quick jump"
                className="panel flex max-h-[80vh] w-full max-w-[540px] flex-col gap-3 overflow-y-auto p-4 sm:p-5"
                onClick={(e) => e.stopPropagation()}
              >
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    const firstHref = studentMatches[0]
                      ? `/students/${studentMatches[0].id}`
                      : pageMatches[0]?.href;
                    if (firstHref) navigateTo(firstHref);
                  }}
                  className="flex items-center gap-2"
                >
                  <label htmlFor="quick-jump-input" className="sr-only">
                    {canSearchStudents ? "Jump to page or find student" : "Jump to page"}
                  </label>
                  <input
                    ref={inputRef}
                    id="quick-jump-input"
                    type="search"
                    className="field min-h-[44px] flex-1"
                    placeholder={canSearchStudents ? "Type a page or student name / phone…" : "Jump to a page…"}
                    value={query}
                    maxLength={80}
                    autoComplete="off"
                    onChange={(e) => setQuery(e.target.value)}
                  />
                  <button type="button" className="btn btn-quiet min-h-[44px]" onClick={() => setOpen(false)}>
                    Close
                  </button>
                </form>

                {canSearchStudents && trimmed.length >= 2 ? (
                  <div className="flex flex-col gap-1.5">
                    <p className="caption m-0 px-1 font-semibold">Students</p>
                    {searching ? (
                      <p className="soft m-0 px-1 text-sm">Searching students…</p>
                    ) : studentMatches.length === 0 ? (
                      <p className="soft m-0 px-1 text-sm">No students match &ldquo;{trimmed}&rdquo;.</p>
                    ) : (
                      <ul className="m-0 flex list-none flex-col gap-1 p-0">
                        {studentMatches.map((s) => (
                          <li key={s.id}>
                            <button
                              type="button"
                              className="row flex min-h-[48px] w-full items-center justify-between gap-3 px-3 py-2 text-left"
                              onClick={() => navigateTo(`/students/${s.id}`)}
                            >
                              <span className="min-w-0">
                                <span className="block truncate font-bold">{s.name}</span>
                                <span className="caption block truncate">
                                  {s.primary_contact_name ?? "No contact"}
                                  {s.primary_contact_phone ? ` · ${formatPhone(s.primary_contact_phone)}` : ""}
                                </span>
                              </span>
                              <span className="tag tag-quiet shrink-0">{s.branch_name ?? "Open"}</span>
                            </button>
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                ) : null}

                <div className="flex flex-col gap-1.5">
                  <p className="caption m-0 px-1 font-semibold">Pages</p>
                  {pageMatches.length === 0 ? (
                    <p className="soft m-0 px-1 text-sm">No matching pages.</p>
                  ) : (
                    <ul className="m-0 flex list-none flex-col gap-1 p-0">
                      {pageMatches.slice(0, 8).map((item) => (
                        <li key={item.href}>
                          <button
                            type="button"
                            className="row flex min-h-[48px] w-full items-center gap-3 px-3 py-2 text-left"
                            onClick={() => navigateTo(item.href)}
                          >
                            <Icon name={item.icon} size={18} />
                            <span className="min-w-0">
                              <span className="block font-semibold">{item.label}</span>
                              <span className="caption block truncate">{item.description}</span>
                            </span>
                          </button>
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              </div>
            </div>,
            document.body,
          )
        : null}
    </>
  );
}
