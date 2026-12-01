# ADR-0011 — Restrict Linux Codex turns to the Responses endpoint

Status: Implemented and verified on Omarchy, pending release review  
Date: 2026-11-29  
Requirements: AI-01, AI-02, NFR-04, NFR-06 · P2-07 / P2-T04

[ADR-0020](ADR-0020-bounded-codex-research-relay.md) supersedes the
one-connection limit for approved research turns once verified.

This supersedes the host-network portion of [ADR-0008](ADR-0008-linux-codex-pilot.md).
The pilot previously gave the app-server access to the host network namespace.
A model-provider URL or process proxy environment variable configures a client
but leaves other sockets available to the process. A firewall allowlist based on
destination IPs would depend on provider address changes and shared hosting.

Give each turn its own bubblewrap network namespace. A small statically linked
Offish launcher listens on that namespace's loopback interface and forwards one
connection to a private Unix socket. The host accepts one bounded POST to
`/v1/responses`. It supplies the HTTPS URL, authentication and request headers
to the system curl, which verifies TLS and streams the response. The child
retains the documented app-server token environment. The host discards caller
headers, disables curl configuration and leaves redirects disabled. Provider
retries require a new turn. Cancellation closes the sandbox and reaps the
host upload process. Normal teardown removes the per-turn socket and launcher.
An abrupt host exit can leave these two files in a private temporary directory.
The request body stays in memory.

The Rust build embeds the launcher so the sandbox needs no host library
mounts. Linux builds require static target libraries and the pilot uses curl
8.3 or later for header expansion. The only new direct crate, httparse
1.10.1 (MIT or Apache-2.0), was already locked. It parses the HTTP header
syntax. Offish limits headers to 16 KiB and the request body to 1 MiB.
Include the static target runtime and its redistribution obligations in P2-T06.

The native test used the turn launcher with a disposable workspace canary and
a listening host loopback socket. A separate signed-in Ask test received a
structured response to an arithmetic question. The relay unit tests cover
unsupported destinations, framing, size limits and cancellation of an active
upload. [Phase 2 evidence](../phases/02-ai-document-editor/PLAN.md#p2-07-codex-adapter-and-sign-in)
records the versions and repeat commands.

Revisit this transport if the pinned runtime needs additional requests,
compressed uploads, WebSockets or another endpoint. macOS and Windows require
their own credential stores, isolation implementations and native evidence.
