# ADR-0035 — Private workspace pilot and direct attachment delivery

Authorized 24 December 2026 for Phase 3 NH-01 through NH-06, AI-01/02, WS-02, CHG-01/02 and NFR-04. See the [design and alternatives](../phases/03-versioning-and-interoperability/NATIVE_HARNESSES.md).

## Decision

The maintainer approved implementing the native harness plan with review before publication. This narrows the host-only rules of ADRs 0005, 0008, 0019, 0020, 0026, 0027, 0028, 0030 and 0033 only for eligible routes. Keep all other routes mediated, including OpenCode, dedicated Review and PDF correction. No permission for live workspace writes or arbitrary host commands follows from provider login or a workspace notice.

A fresh Cursor Ask or a fresh Edit with a creation destination may receive complete explicitly named, revision-checked documents when the serialized stdin request fits. Retain the current reference and research tools. Never automatically replay the attachment on a research continuation or turn a selection into an implicit whole file. Report sent versus requested ranges without logging contents. Keep multiple command objects ambiguous and reject them. For a new file, bind large source references through preview and acceptance. A source change invalidates the proposal. This extends NH-02 to the original request for a separate comments file.

Allow private, filtered turn snapshots for the native pilot despite the extra copy identified in ADR-0033. Use a host-owned manifest, disposable process isolation and a protected baseline. Keep agent changes private. A review operation must recheck the grant and the saved inputs as well as existing destinations. Preserve ADR-0002 checkpoint, rejection and recovery rules. Qualify per platform and provider with the [acceptance matrix](../phases/03-versioning-and-interoperability/NATIVE_HARNESSES.md#acceptance-matrix). An unqualified route stays off. Do not silently retry provider requests.

## Trade-offs

Full explicit attachments can cost more tokens or exceed a model window. Snapshots can increase startup time, temporary disk usage and stale conflicts. Keep rollback available and distinguish transport failures from partial coverage. Neither a working directory nor an SDK event proves isolation. Reconsider when a provider offers an enforceable equivalent or when snapshot costs outweigh the benefits.
