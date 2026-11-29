// Runs inside the turn's private network namespace. Codex speaks HTTP to
// loopback. The only path out is the per-turn socket mounted by Offish.
use std::io;
use std::net::{Shutdown, TcpListener};
use std::os::unix::{net::UnixStream, process::CommandExt};
use std::process::Command;

fn main() -> io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:17931")?;
    // A separate process keeps forwarding after exec. Bubblewrap reaps
    // the namespace when the app-server exits or the host cancels it.
    unsafe extern "C" {
        fn fork() -> i32;
    }
    match unsafe { fork() } {
        -1 => Err(io::Error::last_os_error()),
        0 => {
            let (mut client, _) = listener.accept()?;
            let mut host = UnixStream::connect("/app/responses.sock")?;
            let mut request = client.try_clone()?;
            let mut upload = host.try_clone()?;
            std::thread::spawn(move || {
                let _ = io::copy(&mut request, &mut upload);
                let _ = upload.shutdown(Shutdown::Write);
            });
            io::copy(&mut host, &mut client)?;
            Ok(())
        }
        _ => Err(Command::new("/app/codex")
            .args(std::env::args_os().skip(1))
            .exec()),
    }
}
