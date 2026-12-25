//! Static stand-in for /bin/bash in the *provider* namespace. No command
//! runs there. A second, offline namespace supplies the real shell and tools.
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("-lc" | "-c") => {}
        // Started separately by the host, with its cwd pinned to the private
        // relay directory. EOF also arrives if Offish exits without unwinding.
        Some("--watch-private-copy") if args.next().is_none() => {
            let cwd = std::env::current_dir()?;
            let name = cwd.file_name().and_then(|s| s.to_str()).unwrap_or_default();
            if cwd.parent() != Some(std::path::Path::new("/tmp"))
                || !(name.starts_with("offish-turn-") || name.starts_with("offish-cursor-"))
            {
                std::process::exit(2);
            }
            io::copy(&mut io::stdin().lock(), &mut io::sink())?;
            let target = if name.starts_with("offish-cursor-") { cwd.as_path() } else { std::path::Path::new("view") };
            return match std::fs::remove_dir_all(target) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            };
        }
        _ => std::process::exit(2),
    }
    let command = args.next().ok_or(io::ErrorKind::InvalidInput)?;
    if args.next().is_some() {
        std::process::exit(2);
    }
    let mut socket = UnixStream::connect("/app/commands.sock")?;
    socket.write_all(std::env::current_dir()?.as_os_str().as_encoded_bytes())?;
    socket.write_all(&[0])?;
    socket.write_all(command.as_bytes())?;
    socket.shutdown(std::net::Shutdown::Write)?;
    // The final byte is the exit status. Keep at most one block pending.
    let mut buffer = [0; 8192];
    let mut last = None;
    let mut out = io::stdout().lock();
    loop {
        let n = socket.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        if let Some(byte) = last.take() {
            out.write_all(&[byte])?;
        }
        out.write_all(&buffer[..n - 1])?;
        last = Some(buffer[n - 1]);
    }
    out.flush()?;
    std::process::exit(last.unwrap_or(125) as i32)
}
