// Runs inside the turn's private network namespace. Codex speaks HTTP to
// loopback. The only path out is the per-turn socket mounted by Offish.
// OFFISH_RELAY_ACCEPTS is the host policy: one request, or six for research.

use std::io::{self, copy};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::{net::UnixStream, process::CommandExt};
use std::process::Command;
use std::thread;

fn main() -> io::Result<()> {
    let accepts = match std::env::var("OFFISH_RELAY_ACCEPTS").as_deref() {
        Ok("1") => 1,
        Ok("6") => 6,
        _ => return Err(io::Error::other("invalid relay policy")),
    };
    let listener = TcpListener::bind("127.0.0.1:17931")?;
    // A separate process keeps forwarding after exec. Bubblewrap reaps
    // the namespace when the app-server exits or the host cancels it.
    unsafe extern "C" {
        fn fork() -> i32;
    }
    match unsafe { fork() } {
        -1 => Err(io::Error::last_os_error()),
        0 => {
            for _ in 0..accepts {
                let (client, _) = listener.accept()?;
                if forward(client).is_err() {
                    break;
                }
            }
            Ok(())
        }
        _ => Err(Command::new("/app/codex")
            .args(std::env::args_os().skip(1))
            .exec()),
    }
}

fn forward(mut client: TcpStream) -> io::Result<()> {
    let result = (|| {
        let mut host = UnixStream::connect("/app/responses.sock")?;
        let mut request = client.try_clone()?;
        let mut upload = host.try_clone()?;
        let copied = thread::spawn(move || {
            let result = copy(&mut request, &mut upload);
            let _ = upload.shutdown(Shutdown::Write);
            result
        });
        let downloaded = copy(&mut host, &mut client);
        // The client may keep its write side open until it sees EOF. Shut both
        // directions down before joining, or the upload copy stays blocked in read.
        let _ = client.shutdown(Shutdown::Both);
        let _ = host.shutdown(Shutdown::Both);
        let _ = copied.join();
        downloaded?;
        Ok(())
    })();
    let _ = client.shutdown(Shutdown::Both);
    result
}
