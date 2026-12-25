# ADR-0037 — Native Cursor workspace turns on Linux

25 December 2026 · Phase 3 NH-03 through NH-06 · AI-01/02, WS-02, CHG-01/02, NFR-04.

The maintainer directed that ordinary Cursor Ask and Edit use native workspace tools by default. This extends ADR-0035 and changes the Linux ordinary-chat route in ADR-0026. Dedicated Review, finding discussions and transfers use their existing contracts. Windows keeps its mediated route. The Windows Job used for Cursor confines process lifetime, and the published Node launcher still needs filesystem qualification before it can receive a workspace projection.

Use the installed Cursor CLI with Offish's existing Cursor account and model catalog. T3 Code's typed read and search events informed the progress display. The CLI fits the existing sign-in flow and adds no SDK dependency. Open a fresh CLI home on every turn, discard it at settlement, and send eligible recent Offish chat history for the same verified account, roots and workspace route. Unknown accounts get turn-only context. The old mediated session handle cannot resume on this route.

Reuse the native Codex projection, revision-bound citations and reviewed publication. Ask gets a read-only mount. Edit gets a writable private copy. Import the complete settled diff and apply only accepted changes. If setup, dispatch, citations or changes cannot be verified, report the failure or citation gaps without automatically retrying through another route.

Linux starts Cursor's installed Node entry point directly under bubblewrap. Native file tools use the filtered view. The namespace exposes the CLI distribution, required runtime files and a disposable home. The access token is passed to the CLI's in-memory credential store. The refresh token and host credential files stay outside. Shell, MCP and web tools are excluded by the route's tool policy. The provider process needs network access to Cursor. Its stdout tool events report activity and can stop a turn, while filesystem mounts enforce the workspace boundary independently. Windows needs its own filesystem boundary before enabling local file tools.

Offline verification uses synthetic documents and the installed CLI runtime. Signed-in provider behavior and live cost require separate verification.
