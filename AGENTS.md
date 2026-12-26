# Working on Offish

**Highest priority** · Resume [DC-33U universal providers](plans/phases/03-versioning-and-interoperability/UNIVERSAL_PROVIDERS.md) before any other work. Codex owns implementation, validation and acceptance. All other work is paused until acceptance.

- Follow the applicable phase plan and accepted decisions. Surface conflicts before changing behavior or architecture.
- Prefer open standards and maintained open-source components. Assess licensing, portability and maintenance before adding dependencies.
- Preserve user edits and keep changes scoped. Write project documentation in English.
- Test implemented behavior, run the specified checks and record results.

## Development roles

For the [Phase 3 document collaboration plan](plans/phases/03-versioning-and-interoperability/DOCUMENT_COLLABORATION.md), Codex owns all work including implementation, validation, corrections and acceptance. Use the plan’s model assignments. No Cursor handoffs apply. The following defaults govern other work.

Codex owns planning, architecture, handoff documents, independent review and acceptance. At the start of repository development or workflow work, Codex must read `.codex/workflow.md`. Cursor owns implementation and validation of the assigned specification and follows the Cursor executor rule.

The user relays work between agents. Codex writes an initial handoff document, returns its path relative to the project root, and waits for the user to relay it. Codex never launches or contacts Cursor. When the user asks either agent to check the other agent’s completed work, that agent runs the relevant checks. If fixes are needed, the reviewing agent writes a separate correction handoff and returns its project-root-relative path for the user to relay.
