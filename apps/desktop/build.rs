fn main() {
    let launcher = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => Some(("src/agent/codex/relay/launcher.rs", "codex-relay-launcher")),
        Ok("windows") => Some((
            "src/agent/codex/relay/launcher_windows.rs",
            "codex-relay-launcher.exe",
        )),
        _ => None,
    };
    let bridge = (std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux"))
        .then_some(("src/agent/codex/pilot_shell.rs", "codex-workspace-shell"));
    let probe = (std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")).then_some((
        "src/platform/windows/workspace_probe.rs",
        "windows-workspace-probe.exe",
    ));
    for (source, output) in launcher.into_iter().chain(bridge).chain(probe) {
        println!("cargo:rerun-if-changed={source}");
        println!("cargo:rerun-if-changed=src/agent/codex/relay/limits.rs");
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        assert!(
            std::process::Command::new(std::env::var_os("RUSTC").unwrap())
                .args([
                    "--edition=2024",
                    "-C",
                    "target-feature=+crt-static",
                    "-C",
                    "opt-level=s",
                    "-C",
                    "strip=symbols",
                    "--target"
                ])
                .arg(std::env::var_os("TARGET").unwrap())
                .arg(source)
                .arg("-o")
                .arg(out.join(output))
                .status()
                .expect("compile the isolated Codex helper")
                .success()
        );
    }
    #[cfg(feature = "desktop")]
    {
        let bundle = std::path::Path::new("web/editor.js");
        println!("cargo:rerun-if-changed=web");
        assert!(
            bundle
                .metadata()
                .is_ok_and(|file| file.is_file() && file.len() > 0),
            "The desktop editor bundle is missing. Run `npm --prefix apps/desktop run build` from the repository root."
        );
        tauri_build::build();
    }
}
