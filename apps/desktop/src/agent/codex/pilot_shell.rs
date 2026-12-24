//! Static stand-in for /bin/bash in the *provider* namespace. No command
//! runs there. A second, offline namespace supplies the real shell and tools.
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    if !matches!(args.next().as_deref(), Some("-lc" | "-c")) {
        std::process::exit(2);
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
