# ADR-0013 — Ship the Omarchy MVP as a reproducible tarball

Status: Accepted\
Date: 2026-11-29\
Owner and reviewers: Project maintainer\
Requirements and phase: NFR-01, NFR-06 · Phase 2 (P2-T06)\
Related decisions: [ADR-0004](ADR-0004-project-license.md), [ADR-0012](ADR-0012-omarchy-mvp-first.md). Supersedes the packaging and installer timing in [ADR-0003](ADR-0003-desktop-and-first-editor.md).

## Context

The maintainer is the only Omarchy user for this release and wants a build
that can be installed, replaced, and run offline. P2-T06 requires a
reproducible artifact, audited dependency notices, a verified install and
update, and a documented support scope. Signing and an updater are already
deferred to broad release. GTK 3 and WebKitGTK 4.1 come from the system.
Codex CLI 0.172.0 or newer is installed separately. Offish checks the
running CLI version and relies on a compatible App Server protocol.

## Options

| Option | For this release | Cost |
| --- | --- | --- |
| Reproducible tarball | One directory the maintainer extracts and runs. Notices, MPL sources, and build inputs travel with the binary. Settings stay in XDG directories, so the next archive can be extracted beside the old one. | No package-manager metadata and no signature. |
| Arch package (`PKGBUILD`) | `pacman` tracks files and matches other Omarchy apps. | A second install path, a `.desktop` entry, and package maintenance before a second machine needs it. Not verified. |
| Flatpak or AppImage | One portable bundle. | Duplicates or replaces the system GTK and WebKit that the Omarchy checks used. |
| Signed updater | Fits broad release under NFR-06. | Needs keys, a publish step, and a server. Out of proportion for one local user. |

## Decision

The Omarchy MVP artifact is a reproducible `.tar.gz` built by
[`distribution/package.py`](../../distribution/package.py). The archive
contains the release binary, the MIT license, `DEPENDENCIES.tsv`, collected
license notices, MPL source snapshots, the lockfiles, and `BUILD-INPUTS.txt`.
The script builds the editor bundle outside the source tree and does not
modify `apps/desktop/web/editor.js`. A dirty git tree still builds, and
`BUILD-INPUTS.txt` marks it dirty.

Install by extracting the archive into a user-owned directory and running
`./offish`. Update by closing Offish and extracting the next build into a
new directory beside the old one. Keep the earlier directory until the new
binary has been checked. Application settings and workspaces stay outside
the install directory. Codex, bubblewrap, curl, Secret Service, and
`xdg-open` stay separate installs, as `distribution/README.txt` describes.

An Arch package, signing, and automatic updates wait for Phase 7, when
someone besides the maintainer needs an install or an update.

The packager lives in `distribution/` at the repository root because it is
the release tool, not a phase note. The acceptance runners stay under the
Phase 2 plan.

## Consequences

- The verified install is "extract, run, extract the next build beside it".
  Settings survived that replacement on 29 November 2026.
- Two consecutive builds from the same tree match byte for byte. The Phase 2
  plan records the hash and the repeat command.
- The binary links the system GTK 3 and WebKitGTK 4.1. An Omarchy update of
  those libraries can change runtime behaviour without a new archive.
- A dirty-tree marker prevents a local experiment from being described as
  the git revision alone.
- macOS and Windows still need their own distribution checks under ADR-0012.
  This record does not choose their installers.

## Validation and reconsideration

P2-T06 is satisfied for the maintainer's machine when a clean or explicitly
marked build reproduces, the notices match the packaged graph, and the
side-by-side replacement keeps the saved workspace. Revisit this decision
when a second machine should receive updates, when the artifact should be
signed, or when Omarchy packaging should be a `pacman` package. Replace
this record with a linked ADR rather than quietly changing the archive layout.
