Offish local release candidate for Omarchy 4.5, x86_64

Extract the archive into a user-owned directory and run ./offish [workspace].
The editor works offline. The native runtime uses the system GTK 3 and
WebKitGTK 4.1 libraries. For a live provider, install the pinned static
Codex CLI 0.172.0, bubblewrap, curl 8.3+, Secret Service and its
secret-tool client, and xdg-open. Codex is supplied separately.

To update locally, close Offish, extract the next build into a fresh
directory and launch its executable. Keep the earlier directory until
verification finishes. Application settings and workspaces live outside
the installation directory.

DEPENDENCIES.tsv inventories the Linux Cargo normal dependency graph and
npm modules that contribute bytes to the editor. LICENSES and sources hold
collected notices and MPL sources. BUILD-INPUTS.txt records local versions
and the source revision. Signing, a system package, and automatic updates
are later work.
