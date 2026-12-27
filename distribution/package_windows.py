"""Package the Windows x64 development candidate as a reproducible zip.

Mirrors package.py: the archive holds the release binary, notices for the
Windows Cargo graph and bundled npm modules, MPL sources, lockfiles and the
recorded build inputs. Run it on Windows from any directory.
"""

from pathlib import Path
import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import zipfile

TARGET = "x86_64-pc-windows-msvc"

parser = argparse.ArgumentParser(description="Package the current Windows candidate locally.")
parser.add_argument("--output", required=True, type=Path)
args = parser.parse_args()
if sys.platform != "win32" or platform.machine().lower() not in ("amd64", "x86_64"):
    parser.error("This candidate targets Windows x64.")
project = Path(__file__).resolve().parents[1]
desktop = project / "apps/desktop"
output = args.output.resolve()
output.parent.mkdir(parents=True, exist_ok=True)
revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=project, text=True).strip()
tree = subprocess.check_output(["git", "status", "--porcelain"], cwd=project, text=True)
if tree:
    print("warning: packaging a dirty working tree; BUILD-INPUTS.txt marks this build", file=sys.stderr)
editor_path = desktop / "web/editor.js"
editor_before = editor_path.read_bytes() if editor_path.is_file() else None
if editor_before is None:
    parser.error(
        "apps/desktop/web/editor.js is missing. Run `npm --prefix apps/desktop run build`. "
        "package_windows.py will not create it."
    )
scratch = tempfile.TemporaryDirectory(dir=output.parent)
base = Path(scratch.name)
build = base / "offish-windows-x64"
build.mkdir()
esbuild = desktop / "node_modules/.bin/esbuild.cmd"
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
# Tauri reads an absolute drive path such as C:\... as a URL with the scheme "c".
dist = Path(os.path.relpath(frontend, desktop)).as_posix()
cargo_env["TAURI_CONFIG"] = json.dumps({"build": {"frontendDist": dist}})
# The static C runtime removes the Visual C++ Redistributable prerequisite.
cargo_env["RUSTFLAGS"] = "-C target-feature=+crt-static"
target_dir = project / "target" / "offish-package-windows"
cargo = shutil.which("cargo") or str(Path.home() / ".cargo/bin/cargo.exe")
subprocess.run(
    [cargo, "build", "--release", "--locked", "--offline", "--target", TARGET,
     "--target-dir", str(target_dir)],
    cwd=project, check=True, env=cargo_env,
)
meta = json.loads(subprocess.check_output([cargo, "metadata", "--format-version", "1", "--locked",
    "--offline", "--filter-platform", TARGET], cwd=project))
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
    "selectors": (mpl_text, "https://mozilla.org/MPL/2.0/"),
    "webview2-com": (notices / "webview2-com.txt",
        "https://github.com/wravery/webview2-rs/blob/edc2caf886175ccaebe86078c9cfe1ae2a187328/LICENSE"),
    "webview2-com-macros": (notices / "webview2-com.txt",
        "https://github.com/wravery/webview2-rs/blob/edc2caf886175ccaebe86078c9cfe1ae2a187328/LICENSE"),
    "webview2-com-sys": (notices / "webview2-com.txt",
        "https://github.com/wravery/webview2-rs/blob/edc2caf886175ccaebe86078c9cfe1ae2a187328/LICENSE"),
}
rows = ["ecosystem\tname\tversion\tdeclared_license\tlicense_origin"]
mpl_count = 0
missing = []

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
    if not (license and candidates):
        missing.append(f"{ecosystem} {name} {version}")
        return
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
        source = source.replace("\\", "/")
        if not amount["bytesInOutput"] or "node_modules/" not in source:
            continue
        parts = source.split("node_modules/")[-1].split("/")
        names.add("/".join(parts[:2] if parts[0].startswith("@") else parts[:1]))
for name in sorted(names):
    directory = project / "apps/desktop/node_modules" / name
    p = json.loads((directory / "package.json").read_text())
    add("npm", name, p["version"], p["license"], directory)
if missing:
    raise SystemExit("license notices are missing for:\n" + "\n".join(missing))

shutil.copy2(target_dir / TARGET / "release/offish.exe", build / "offish.exe")
shutil.copyfile(project / "LICENSE", build / "LICENSE")
shutil.copyfile(project / "Cargo.lock", build / "Cargo.lock")
shutil.copyfile(project / "apps/desktop/package-lock.json", build / "package-lock.json")
(build / "DEPENDENCIES.tsv").write_text("\n".join(rows) + "\n", newline="\n")
shutil.copyfile(Path(__file__).with_name("README-windows.txt"), build / "README.txt")
(build / "sources").mkdir(exist_ok=True)
shutil.copyfile(desktop / "src/agent/codex/relay/launcher_windows.rs",
                build / "sources/launcher_windows.rs")
rustc = shutil.which("rustc") or str(Path.home() / ".cargo/bin/rustc.exe")
inputs = subprocess.check_output([rustc, "--version"], text=True)
inputs += subprocess.check_output([cargo, "--version"], text=True)
inputs += "node " + subprocess.check_output(["node", "--version"], text=True)
inputs += f"windows {platform.version()}\n"
inputs += "c-runtime:\tstatic\n"
inputs += revision + "\n"
inputs += "working-tree:\tdirty\n" if tree else "working-tree:\tclean\n"
if tree:
    inputs += tree if tree.endswith("\n") else tree + "\n"
(build / "BUILD-INPUTS.txt").write_text(inputs, newline="\n")
with zipfile.ZipFile(base / "candidate.zip", "w", zipfile.ZIP_DEFLATED) as archive:
    for path in [build, *sorted(build.rglob("*"))]:
        name = path.relative_to(base).as_posix() + ("/" if path.is_dir() else "")
        info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
        info.external_attr = (0o40755 if path.is_dir() else 0o100644) << 16
        info.compress_type = zipfile.ZIP_DEFLATED
        archive.writestr(info, b"" if path.is_dir() else path.read_bytes())
editor_after = editor_path.read_bytes() if editor_path.is_file() else None
if editor_after != editor_before:
    raise SystemExit("package_windows.py modified apps/desktop/web/editor.js")
tree_after = subprocess.check_output(["git", "status", "--porcelain"], cwd=project, text=True)
if tree_after != tree:
    raise SystemExit("package_windows.py changed the working tree:\n" + tree_after)
(base / "candidate.zip").replace(output)
print(f"{len(seen)-1} Cargo dependencies, {len(names)} bundled npm packages, {mpl_count} MPL source snapshots.")
print("SHA-256", hashlib.sha256(output.read_bytes()).hexdigest(), output)
