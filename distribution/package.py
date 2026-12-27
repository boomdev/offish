from pathlib import Path
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile

import argparse
import gzip
import tempfile

parser = argparse.ArgumentParser(description="Package the current Omarchy release candidate locally.")
parser.add_argument("--output", required=True, type=Path)
args = parser.parse_args()
project = Path(__file__).resolve().parents[1]
desktop = project / "apps/desktop"
output = args.output.resolve()
output.parent.mkdir(parents=True, exist_ok=True)
if platform.machine() != "x86_64":
    parser.error("This candidate targets Omarchy x86_64.")
revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=project, text=True).strip()
tree = subprocess.check_output(["git", "status", "--porcelain"], cwd=project, text=True)
if tree:
    print("warning: packaging a dirty working tree; BUILD-INPUTS.txt marks this build", file=sys.stderr)
editor_path = desktop / "web/editor.js"
editor_before = editor_path.read_bytes() if editor_path.is_file() else None
if editor_before is None:
    parser.error(
        "apps/desktop/web/editor.js is missing. Run `npm --prefix apps/desktop run build`. "
        "package.py will not create it."
    )
scratch = tempfile.TemporaryDirectory(dir=output.parent)
base = Path(scratch.name)
build = base / "offish-omarchy-x86_64"
build.mkdir()
esbuild = desktop / "node_modules/.bin/esbuild"
subprocess.run([
    str(esbuild), "editor.mjs", "--bundle", "--format=esm",
    f"--metafile={base / 'editor-metafile.json'}", f"--outfile={base / 'editor.js'}",
], cwd=desktop, check=True)
frontend = project / "target" / "offish-package-frontend"
if frontend.exists():
    shutil.rmtree(frontend)
shutil.copytree(desktop / "web", frontend, ignore=shutil.ignore_patterns("editor.js"))
shutil.copyfile(base / "editor.js", frontend / "editor.js")
if editor_path.read_bytes() != (base / "editor.js").read_bytes():
    print(
        "warning: apps/desktop/web/editor.js differs from the fresh bundle and was left unchanged",
        file=sys.stderr,
    )
cargo_env = os.environ.copy()
cargo_env["TAURI_CONFIG"] = json.dumps({"build": {"frontendDist": str(frontend)}})
subprocess.run(
    ["cargo", "build", "--release", "--locked", "--offline"],
    cwd=project, check=True, env=cargo_env,
)
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked",
    "--offline", "--filter-platform", "x86_64-unknown-linux-gnu"], cwd=project))
notices = Path(__file__).with_name("notices")
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
root = next(i for i in meta["workspace_members"] if packages[i]["name"] == "offish")
seen = set()

def visit(id):
    if id in seen:
        return
    seen.add(id)
    for dep in nodes[id]["deps"]:
        if any(d["kind"] is None for d in dep["dep_kinds"]):
            visit(dep["pkg"])

visit(root)
mpl_text = next(Path(p["manifest_path"]).parent / "LICENSE"
                for p in packages.values() if p["name"] == "cssparser")
fallback = {
    "bitcode_derive": (notices / "bitcode.txt",
        "https://github.com/SoftbearStudios/bitcode/blob/f41da053c08178189aaee8c62f4c6e738add6eda/LICENSE-MIT"),
    "alloc-stdlib": (notices / "alloc-stdlib.txt",
        "https://github.com/dropbox/rust-alloc-no-stdlib/blob/0a81fd6928ea3b33c8cd484aa4575d50ffb98012/LICENSE"),
    "dlopen2": (notices / "dlopen.txt",
        "https://github.com/OpenByteDev/dlopen2/blob/cc80e4a0a90d499b677fdf7743699b4b3a43a989/LICENSE"),
    "dlopen2_derive": (notices / "dlopen.txt",
        "https://github.com/OpenByteDev/dlopen2/blob/cc80e4a0a90d499b677fdf7743699b4b3a43a989/LICENSE"),
    "libappindicator-sys": (notices / "libappindicator.txt",
        "https://github.com/tauri-apps/libappindicator-rs/blob/eafd1e3682a1247f595410266091e9684021cb6f/LICENSE-MIT"),
    "selectors": (mpl_text, "https://mozilla.org/MPL/2.0/"),
}
rows = ["ecosystem\tname\tversion\tdeclared_license\tlicense_origin"]
mpl_count = 0

def add(ecosystem, name, version, license, directory, specified=None):
    candidates = {f for f in directory.iterdir() if f.is_file() and f.name.upper().startswith(
        ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT", "THIRD-PARTY-NOTICES")
    )}
    if specified:
        candidates.add(directory / specified)
    origin = "published package"
    if not candidates and ecosystem == "cargo" and name in fallback:
        candidate, origin = fallback[name]
        candidates.add(candidate)
    assert license and candidates, (ecosystem, name, version)
    destination = build / "LICENSES" / ecosystem / f"{name.replace('/', '-')}-{version}"
    destination.mkdir(parents=True)
    for source in sorted(candidates):
        shutil.copyfile(source, destination / source.name)
    rows.append(f"{ecosystem}\t{name}\t{version}\t{license}\t{origin}")

for p in sorted((packages[id] for id in seen if id not in meta["workspace_members"]), key=lambda p: (p["name"], p["version"])):
    directory = Path(p["manifest_path"]).parent
    add("cargo", p["name"], p["version"], p["license"], directory, p.get("license_file"))
    if p["license"] == "MPL-2.0":
        shutil.copytree(directory, build / "sources" / f'{p["name"]}-{p["version"]}',
                        ignore=shutil.ignore_patterns(".cargo-ok"))
        mpl_count += 1

bundle = json.loads((base / "editor-metafile.json").read_text())
names = set()
for bundle_output in bundle["outputs"].values():
    for source, amount in bundle_output["inputs"].items():
        if not amount["bytesInOutput"] or "node_modules/" not in source:
            continue
        parts = source.split("node_modules/")[-1].split("/")
        names.add("/".join(parts[:2] if parts[0].startswith("@") else parts[:1]))
for name in sorted(names):
    directory = project / "apps/desktop/node_modules" / name
    p = json.loads((directory / "package.json").read_text())
    add("npm", name, p["version"], p["license"], directory)

shutil.copy2(Path(meta["target_directory"]) / "release/offish", build / "offish")
shutil.copyfile(project / "LICENSE", build / "LICENSE")
shutil.copyfile(project / "Cargo.lock", build / "Cargo.lock")
shutil.copyfile(project / "apps/desktop/package-lock.json", build / "package-lock.json")
(build / "DEPENDENCIES.tsv").write_text("\n".join(rows) + "\n")
shutil.copyfile(Path(__file__).with_name("README.txt"), build / "README.txt")
for package in ("rust", "libgcc"):
    shutil.copytree(Path("/usr/share/licenses") / package, build / "LICENSES/system" / package)
shutil.copyfile("/usr/share/licenses/spdx/LGPL-2.1-or-later.txt", build / "LICENSES/system/glibc-LGPL-2.1.txt")
shutil.copyfile(desktop / "src/agent/codex/relay/launcher.rs", build / "sources/launcher.rs")
inputs = subprocess.check_output(
    ["pacman", "-Q", "rust", "glibc", "libgcc", "gtk3", "webkit2gtk-4.1"], text=True,
)
inputs += subprocess.check_output(["node", "--version"], text=True)
inputs += revision + "\n"
inputs += "working-tree:\tdirty\n" if tree else "working-tree:\tclean\n"
if tree:
    inputs += tree if tree.endswith("\n") else tree + "\n"
(build / "BUILD-INPUTS.txt").write_text(inputs)
with (base / "candidate.gz").open("wb") as raw, gzip.GzipFile(filename="", fileobj=raw, mode="wb", mtime=0) as gz:
    with tarfile.open(fileobj=gz, mode="w|") as archive:
        for path in [build, *sorted(build.rglob("*"))]:
            info = archive.gettarinfo(str(path), arcname=str(path.relative_to(base)))
            info.uid = info.gid = info.mtime = 0
            info.uname = info.gname = ""
            info.mode = 0o755 if path.is_dir() or path == build / "offish" else 0o644
            if path.is_file():
                with path.open("rb") as stream:
                    archive.addfile(info, stream)
            else:
                archive.addfile(info)
editor_after = editor_path.read_bytes() if editor_path.is_file() else None
if editor_after != editor_before:
    raise SystemExit("package.py modified apps/desktop/web/editor.js")
tree_after = subprocess.check_output(["git", "status", "--porcelain"], cwd=project, text=True)
if tree_after != tree:
    raise SystemExit("package.py changed the working tree:\n" + tree_after)
(base / "candidate.gz").replace(output)
print(f"{len(seen)-1} Cargo dependencies, {len(names)} bundled npm packages, {mpl_count} MPL source snapshots.")
print("SHA-256", hashlib.sha256(output.read_bytes()).hexdigest(), output)
