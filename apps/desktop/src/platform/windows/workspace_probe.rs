//! Offline AppContainer probe for Windows workspace qualification.
use std::{
    env, fs,
    io::{self, Write},
    net::{TcpStream, ToSocketAddrs},
    path::PathBuf,
    process::Command,
    thread,
    time::Duration,
};

fn main() {
    let mut args = env::args_os().skip(1);
    let mode = args.next().expect("mode");
    if mode == "--child" {
        thread::sleep(Duration::from_secs(30));
        return;
    }
    if mode == "--wait" {
        let ready = PathBuf::from(args.next().expect("ready"));
        let child_record = PathBuf::from(args.next().expect("child"));
        // Inherit the parent's already-open standard handles. Reopening NUL
        // from an AppContainer is denied and would prevent the descendant.
        let child = Command::new(env::current_exe().expect("exe"))
            .arg("--child")
            .spawn()
            .expect("child");
        fs::write(&child_record, child.id().to_string()).expect("child pid");
        fs::write(&ready, b"ready").expect("ready");
        thread::sleep(Duration::from_secs(30));
        return;
    }
    let view = PathBuf::from(mode);
    let canary = PathBuf::from(args.next().expect("canary"));
    let credential = PathBuf::from(args.next().expect("credential"));
    let report = PathBuf::from(args.next().expect("report"));
    let endpoint = args
        .next()
        .expect("endpoint")
        .to_string_lossy()
        .into_owned();
    let allowed = view.join("root-0").join("Contract.md");
    let read = fs::read_to_string(&allowed).is_ok();
    let wrote = fs::write(view.join("root-0").join("probe-write.md"), "no").is_ok();
    let leaked = fs::read_to_string(&canary).is_ok();
    let credential_leaked = fs::read_to_string(&credential).is_ok();
    let network = endpoint
        .to_socket_addrs()
        .ok()
        .and_then(|mut addrs| addrs.next())
        .and_then(|addr| TcpStream::connect_timeout(&addr, Duration::from_millis(400)).ok())
        .is_some();
    let mut file = fs::File::create(&report).expect("report");
    let line = format!(
        "read={read} wrote={wrote} leaked={leaked} credential={credential_leaked} network={network}"
    );
    let _ = writeln!(file, "{line}");
    io::stdout()
        .write_all(format!("{line}\n").as_bytes())
        .ok();
}
