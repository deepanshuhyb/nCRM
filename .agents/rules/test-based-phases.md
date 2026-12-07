---
trigger: always_on
---

For every feature, migration, API route, dashboard screen, bugfix, deployment change, or milestone phase in `ncrm`, follow the `.agents/skills/test-based-phases/SKILL.md` workflow:

1. **Re-question before coding (Gate 0):** Challenge necessity, check existing `ncrm-core` primitives, list abuse/failure modes (tenancy, capabilities, concurrency, timezone, privacy/logging), define refusal cases, and separate real services from mock stand-ins.
2. **Test-first (Gate 1):** Write failing tests (`#[sqlx::test]` against real Postgres, `TestApp` API refusal tests, Vitest, Playwright) and verify they fail for the right reason before writing implementation code.
3. **Re-question your own diff (Gate 2):** Adversarially review your finished `git diff` against `.agents/skills/test-based-phases/references/interrogation-checklist.md`.
4. **Full suite after each phase (Gate 3):** Run `./.agents/skills/test-based-phases/scripts/verify-phase.sh` (plus `--audit` on dependency changes and `scripts/ui-audit/` on UI changes) after the final edit before ticking `docs/PLAN.md` or marking a phase complete. Never claim tests pass if any step was skipped, filtered, or blocked.
