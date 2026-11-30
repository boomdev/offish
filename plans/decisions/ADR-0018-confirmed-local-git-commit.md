# ADR-0018 — Publish a reviewed single-file Git commit

Status: Accepted for the P3-02 backend.\
Requirements: GIT-01, CHG-01, NFR-04 and [P3-T02](../phases/03-versioning-and-interoperability/PLAN.md).

## Decision

The first local commit operation targets one already tracked, modified Markdown
file in an ordinary repository with an attached branch. Require the reviewed
branch, commit ID and saved revision. Commit the captured saved bytes. Reject
a selected path whose index entry differs from HEAD, and retain staging on
unrelated paths. Keep the operation local, unsigned and free of Git hooks.
Proposal acceptance has no Git side effects.

Use a private Git index seeded from reviewed HEAD to construct the commit.
While holding the standard Git index lock, prepare a separate copy of the
live index with only the selected entry updated. Recheck the attached branch
and saved revision, then publish the reviewed branch with its expected old
object ID. Once publication succeeds, atomically install the prepared index.
Report an index-install failure after publication as a successful commit with
a warning. Preserve uncertainty if publication cannot be verified after an
interruption.

## Evidence and alternatives

A disposable fixture on Git 2.56.0 preserved an unrelated staged entry,
published only the selected file and rejected a stale replay. The Git index
lock blocked an ordinary branch switch. Git's files ref backend rejected
combining an explicit symbolic HEAD verification with an update of HEAD's
referent in one transaction. Verify the attached branch while holding the
index lock and publish to that branch by name. [Git ref update semantics](https://git-scm.com/docs/git-update-ref)

Direct worktree commit would re-read a file after review and can apply local
clean filters. Constructing the tree from the reviewed bytes keeps the commit
content within the reviewed boundary. Writing the ref and index is not an
atomic cross-file operation. A forced process exit between them can leave a
published commit and an old index. Review the repo state before retrying.

## Reconsideration

Revisit the design when supporting staged hunks, more than one selected path,
linked worktrees, sparse or split indexes, or transformed content. The desktop
handoff must make the confirmed branch and selected file visible and handle
stale, published-with-warning and uncertain outcomes.
