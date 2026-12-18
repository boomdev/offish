# ADR-0031 · Portable chat context

Accepted for DC-30 and DC-31. Extends ADR-0030 and leaves the provider session ledger authoritative.

Offish builds a versioned JSON record locally from an authenticated source chat. The question and earliest eligible user objective take priority, followed by proposal decisions, open review notes and cited Markdown locations. Review quotes, document bodies, attachments, assistant transcripts, hidden reasoning, tool traces, account identifiers, native session handles and raw operation IDs are outside the format. A decision can include a short description of the original request or finding. A location contains a workspace path and a half-open UTF-8 byte interval. Revision checks are host-only. A reference grants no read permission.

The exact pretty-printed UTF-8 record is limited to 12 KiB, including omission counts. Reject an unsafe or oversized current question. Drop other sensitive fields or whole lower-priority entries, never partial JSON or a clipped question. Screening detects common credential and log patterns and cannot identify every possible secret in prose. Show the complete outgoing record before consent. Changing a model within the same provider does not transfer context.

The destination receives a fresh session. A transfer starts with a text question and no automatic document, search grant, transcript replay or implicit working note. Recheck source ownership, destination identity, chat state and saved references before dispatch. Decline leaves the source session intact. A question-only start carries no prior record. Existing disclosure and approval rules apply to later turns.
