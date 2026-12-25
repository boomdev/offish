# ADR-0030 · Provider identity and capabilities

Accepted 18 December 2026 for DC-23 through DC-25. Extends ADR-0022 and ADR-0026.

[ADR-0038](ADR-0038-shared-provider-workspace-runtime.md) applies this contract to native workspace routes and defines the boundary between provider connectors and the Offish runtime.

The existing Provider discriminator identifies a driver. A configured instance combines that driver with the account subject verified by its credential store. A missing subject is distinct from a signed-in identity. Model identifiers are local to an instance. An omitted model requests the driver's default. Effort and fast mode are per-request settings. Changing model does not itself transfer history, grant tools or select a different account.

Keep the session ledger, credential stores and native handles in their existing formats. Match driver and account digest along with workspace roots, chat and generation. Route selection stays separate from the subject. Preserve the deployed context hash where unambiguous. Use a tagged structured hash for literal subjects that collide with reserved prefixes and for Cursor turn-only fallback. This can start a fresh generation on upgrade. Preserve the existing legacy Cursor migration only when an eligible matching binding proves ownership. Account changes invalidate continuity. A signed-out request cannot use credentials from a saved model preference.

The host describes driver features alongside the current model catalog. Tool names mean mediated Offish requests only. Availability still depends on the active grant, account, model, session and platform. Neither adapter provides a reliable remaining context count. Do not infer it from model names. Treat unrecognized capabilities as unavailable. When discovery fails, retain ordinary default-model messaging and explain the limitation.

Use the same driver declarations for composer options and host request checks. Recheck account-specific choices in the adapter before sending user content. The UI cannot authorize a feature by declaring it locally. Keep private review sessions on their existing default-model policy under ADR-0029.

DC-25 supersedes ADR-0026’s stored bracket override exception. The Cursor CLI catalog currently reports no effort or fast mode support. Do not silently restore these settings from chat preferences. Notify the user during restoration, reject invalid requests and validate explicit model membership before sending prompt content. This adds a model-list invocation to explicit Cursor turns.
