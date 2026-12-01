// Fixture-only sequential bridge. The production launcher accepts one connection.
// OFFISH_FIXTURE_ACCEPTS bounds how many loopback requests this process forwards.

use std::io::{self, copy};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::{net::UnixStream, process::CommandExt};
use std::process::Command;
use std::thread;

fn main() -> io::Result<()> {
    let accepts = std::env::var("OFFISH_FIXTURE_ACCEPTS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| (1..=4).contains(value))
        .ok_or_else(|| io::Error::other("OFFISH_FIXTURE_ACCEPTS must be 1 to 4."))?;
    let listener = TcpListener::bind("127.0.0.1:17931")?;
    unsafe extern "C" {
        fn fork() -> i32;
    }
    match unsafe { fork() } {
        -1 => Err(io::Error::last_os_error()),
        0 => {
            for _ in 0..accepts {
                let (client, _) = listener.accept()?;
                forward(client)?;
            }
            Ok(())
        }
        _ => Err(Command::new("/app/codex")
            .args(std::env::args_os().skip(1))
            .exec()),
    }
}

fn forward(mut client: TcpStream) -> io::Result<()> {
    let mut host = UnixStream::connect("/app/responses.sock")?;
    let mut request = client.try_clone()?;
    let mut upload = host.try_clone()?;
    thread::spawn(move || {
        let _ = copy(&mut request, &mut upload);
        let _ = upload.shutdown(Shutdown::Write);
    });
    copy(&mut host, &mut client)?;
    let _ = client.shutdown(Shutdown::Both);
    Ok(())
}
