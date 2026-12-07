"use client";

import { useEffect, useRef, useState } from "react";

import { formatPhone } from "@/lib/format";
import type { TeacherSchedulesWeek } from "@/lib/teacher-schedules";

type Props = {
  thisWeek: TeacherSchedulesWeek;
  nextWeek: TeacherSchedulesWeek;
};

type WeekKey = "this" | "next";

export function TeacherSchedulesCard({ thisWeek, nextWeek }: Props) {
  const [selectedWeek, setSelectedWeek] = useState<WeekKey>("this");
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [copyFailedId, setCopyFailedId] = useState<string | null>(null);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    return () => {
      if (timerRef.current) clearTimeout(timerRef.current);
    };
  }, []);

  const activeWeek = selectedWeek === "this" ? thisWeek : nextWeek;
  const teacherCount = activeWeek.teachers.length;

  async function copyText(id: string, text: string) {
    if (timerRef.current) clearTimeout(timerRef.current);
    setCopyFailedId(null);
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(id);
    } catch {
      setCopiedId(null);
      setCopyFailedId(id);
    }
    timerRef.current = setTimeout(() => {
      setCopiedId(null);
      setCopyFailedId(null);
    }, 2000);
  }

  function handleCopyAll() {
    const combined = activeWeek.teachers
      .map((t) => `${t.name} (${formatPhone(t.phone)})\n${t.message}`)
      .join("\n\n---\n\n");
    void copyText("__all__", combined);
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center gap-3 px-6 font-semibold">
        <span>Send teacher schedules on WhatsApp</span>
        <span className="ml-auto tag tag-quiet">
          {teacherCount === 0
            ? "None assigned"
            : `${teacherCount} ${teacherCount === 1 ? "teacher" : "teachers"}`}
        </span>
      </summary>

      <div className="flex flex-col gap-4 border-t border-(--line) px-6 py-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="min-w-0">
            <p className="m-0 text-sm font-semibold">{activeWeek.label}</p>
            <p className="soft m-0 mt-1 text-sm">
              Opens WhatsApp with each teacher’s weekly classes pre-filled — no WhatsApp API setup needed. Based on weekly timetable classes; check Today for one-off changes.
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => setSelectedWeek("this")}
              aria-pressed={selectedWeek === "this"}
              className={`btn min-h-[40px] text-sm ${selectedWeek === "this" ? "btn-primary" : "btn-ghost"}`}
            >
              This week
            </button>
            <button
              type="button"
              onClick={() => setSelectedWeek("next")}
              aria-pressed={selectedWeek === "next"}
              className={`btn min-h-[40px] text-sm ${selectedWeek === "next" ? "btn-primary" : "btn-ghost"}`}
            >
              Next week
            </button>
            {teacherCount > 0 ? (
              <button
                type="button"
                onClick={handleCopyAll}
                className="btn btn-ghost min-h-[40px] text-sm"
              >
                {copiedId === "__all__"
                  ? "Copied all"
                  : copyFailedId === "__all__"
                    ? "Copy unavailable"
                    : "Copy all"}
              </button>
            ) : null}
          </div>
        </div>

        {activeWeek.unassignedClasses.length > 0 ? (
          <p className="soft m-0 text-sm">
            Classes without a teacher assigned ({activeWeek.unassignedClasses.length}):{" "}
            <span className="font-medium">{activeWeek.unassignedClasses.join(", ")}</span>
          </p>
        ) : null}

        {activeWeek.freeInstructors.length > 0 ? (
          <p className="soft m-0 text-sm">
            Teachers with no classes in this week: {activeWeek.freeInstructors.join(", ")}
          </p>
        ) : null}

        {teacherCount === 0 ? (
          <p className="soft m-0 text-sm">
            No teachers have classes scheduled for {activeWeek.label}.
          </p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-3 p-0">
            {activeWeek.teachers.map((teacher) => {
              const slotCount = teacher.slots.length;
              const isCopied = copiedId === teacher.staffId;
              const isFailed = copyFailedId === teacher.staffId;
              return (
                <li
                  key={teacher.staffId}
                  className="flex flex-col gap-3 rounded-xl border border-(--line) p-4"
                >
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-base font-semibold">{teacher.name}</span>
                        <span className="tag tag-quiet">
                          {slotCount} {slotCount === 1 ? "class" : "classes"}
                        </span>
                      </div>
                      <p className="soft m-0 mt-0.5 text-sm">{formatPhone(teacher.phone)}</p>
                    </div>

                    <div className="flex flex-wrap items-center gap-2">
                      <button
                        type="button"
                        onClick={() => void copyText(teacher.staffId, teacher.message)}
                        className="btn btn-ghost min-h-[40px] text-sm"
                      >
                        {isCopied
                          ? "Copied"
                          : isFailed
                            ? "Copy unavailable"
                            : "Copy message"}
                      </button>
                      {teacher.whatsappUrl ? (
                        <a
                          href={teacher.whatsappUrl}
                          target="_blank"
                          rel="noopener noreferrer"
                          className="btn btn-primary min-h-[40px] text-sm"
                        >
                          Open in WhatsApp
                        </a>
                      ) : (
                        <span className="tag tag-quiet">Phone needed for WhatsApp</span>
                      )}
                    </div>
                  </div>

                  <pre className="m-0 whitespace-pre-wrap break-words rounded-lg border border-(--line) p-3 font-sans text-sm leading-relaxed">
                    {teacher.message}
                  </pre>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </details>
  );
}
