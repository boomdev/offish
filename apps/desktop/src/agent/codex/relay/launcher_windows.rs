// Runs inside the turn's AppContainer. Codex speaks HTTP to a loopback port
// that only this container can reach. The only path out is the per-turn
// named pipe that Offish created for this container.
// OFFISH_RELAY_ACCEPTS is the host policy: one request, or six for research.

use std::env;
use std::ffi::{OsString, c_void};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write, copy};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::windows::io::AsRawHandle;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn PeekNamedPipe(
        pipe: *mut c_void,
        buffer: *mut c_void,
        size: u32,
        read: *mut u32,
        available: *mut u32,
        left: *mut u32,
    ) -> i32;
}

const BROKEN_PIPE: i32 = 109;
const PIPE_BUSY: i32 = 231;
// Codex is configured for this fixed address. Loopback is shared across
// Windows, so the launcher listens on a free port and rewrites the address.
const CONFIGURED: &str = "127.0.0.1:17931";

fn main() {
    std::process::exit(run().unwrap_or(1));
}

fn run() -> io::Result<i32> {
    let accepts = match env::var("OFFISH_RELAY_ACCEPTS").as_deref() {
        Ok("1") => 1,
        Ok("6") => 6,
        _ => return Err(io::Error::other("invalid relay policy")),
    };
    let pipe = env::var("OFFISH_RELAY_PIPE")
        .ok()
        .filter(|name| name.starts_with(r"\\.\pipe\offish-turn-"))
        .ok_or_else(|| io::Error::other("invalid relay pipe"))?;
    let program = env::var_os("OFFISH_RELAY_PROGRAM")
        .ok_or_else(|| io::Error::other("missing relay program"))?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = format!("127.0.0.1:{}", listener.local_addr()?.port());
    let args: Vec<OsString> = env::args_os()
        .skip(1)
        .map(|argument| match argument.to_str() {
            Some(text) => text.replace(CONFIGURED, &address).into(),
            None => argument,
        })
        .collect();
    let mut child = Command::new(program)
        .args(args)
        .env_remove("OFFISH_RELAY_ACCEPTS")
        .env_remove("OFFISH_RELAY_PIPE")
        .env_remove("OFFISH_RELAY_PROGRAM")
        .spawn()?;
    // The job object that holds this process reaps the forwarder and Codex.
    thread::spawn(move || {
        for _ in 0..accepts {
            let Ok((client, _)) = listener.accept() else {
                break;
            };
            if forward(client, &pipe).is_err() {
                break;
            }
        }
    });
    Ok(child.wait()?.code().unwrap_or(1))
}

fn open(name: &str) -> io::Result<File> {
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        match OpenOptions::new().read(true).write(true).open(name) {
            Err(error) if error.raw_os_error() == Some(PIPE_BUSY) && Instant::now() < until => {
                thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}

fn forward(mut client: TcpStream, name: &str) -> io::Result<()> {
    let result = (|| {
        let host = open(name)?;
        let mut upload = host.try_clone()?;
        let mut request = client.try_clone()?;
        let copied = thread::spawn(move || copy(&mut request, &mut upload));
        let downloaded = download(&host, &mut client);
        // Shut both directions down before joining, or the upload copy stays
        // blocked in its socket read.
        let _ = client.shutdown(Shutdown::Both);
        let _ = copied.join();
        downloaded
    })();
    let _ = client.shutdown(Shutdown::Both);
    result
}

/// Synchronous pipe reads and writes on one handle wait for each other, so
/// the response is read only once bytes are available.
fn download(pipe: &File, client: &mut TcpStream) -> io::Result<()> {
    let mut buffer = vec![0; 16 * 1024];
    loop {
        let mut available = 0u32;
        if unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        } == 0
        {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(BROKEN_PIPE) {
                Ok(())
            } else {
                Err(error)
            };
        }
        if available == 0 {
            thread::sleep(Duration::from_millis(5));
            continue;
        }
        let size = buffer.len().min(available as usize);
        let count = match (&*pipe).read(&mut buffer[..size]) {
            Err(error) if error.raw_os_error() == Some(BROKEN_PIPE) => return Ok(()),
            result => result?,
        };
        if count == 0 {
            return Ok(());
        }
        client.write_all(&buffer[..count])?;
    }
}
