use std::io::{self, Write};
use std::net::{SocketAddrV4, TcpListener, TcpStream};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::proto::{self, Header, Mode};

pub const BANNER: &str = "hwire serve";

const TICK: Duration = Duration::from_millis(5);

pub fn serve(
    bind: SocketAddrV4,
    token: Option<[u8; 16]>,
    idle: Option<Duration>,
) -> io::Result<()> {
    let listener = TcpListener::bind(bind)?;
    let address = listener.local_addr()?;
    println!("{BANNER} {} {}", address.ip(), address.port());
    io::stdout().flush()?;
    answer(listener, token, idle)
}

fn answer(
    listener: TcpListener,
    token: Option<[u8; 16]>,
    idle: Option<Duration>,
) -> io::Result<()> {
    listener.set_nonblocking(idle.is_some())?;

    let mut phases: Vec<JoinHandle<()>> = Vec::new();
    let mut deadline = idle.map(|idle| Instant::now() + idle);
    while let Some(mut stream) = accept(&listener, deadline)? {
        deadline = idle.map(|idle| Instant::now() + idle);

        stream.set_read_timeout(Some(proto::STALL))?;
        let header = match proto::read_exactly::<{ proto::HEADER }>(&mut stream)
            .map_err(|error| error.to_string())
            .and_then(|bytes| Header::decode(&bytes))
        {
            Ok(header) if token.is_none_or(|token| header.token == token) => header,
            Ok(_) => {
                eprintln!("hwire: a connection arrived without this run's token");
                continue;
            }
            Err(reason) => {
                eprintln!("hwire: {reason}");
                continue;
            }
        };
        if header.mode == Mode::Bye {
            break;
        }
        phases.push(std::thread::spawn(move || {
            if let Err(error) = phase(&mut stream, header) {
                eprintln!("hwire: {error}");
            }
        }));
    }

    for phase in phases {
        let _ = phase.join();
    }
    Ok(())
}

fn accept(listener: &TcpListener, deadline: Option<Instant>) -> io::Result<Option<TcpStream>> {
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false)?;
                return Ok(Some(stream));
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                let left = deadline.map_or(TICK, |deadline| {
                    deadline.saturating_duration_since(Instant::now())
                });
                if left.is_zero() {
                    return Ok(None);
                }
                std::thread::sleep(TICK.min(left));
            }
            Err(error) => return Err(error),
        }
    }
}

fn phase(stream: &mut TcpStream, header: Header) -> io::Result<()> {
    stream.set_write_timeout(Some(proto::STALL))?;
    match header.mode {
        Mode::Ping => {
            stream.set_nodelay(true)?;
            echo(stream)
        }
        Mode::Send => {
            let counted = proto::drain(stream)?;
            stream.write_all(&counted.encode())
        }
        Mode::Recv => proto::blast(stream, header.window),
        Mode::Bye => Ok(()),
    }
}

fn echo(stream: &mut TcpStream) -> io::Result<()> {
    loop {
        match proto::read_exactly::<{ proto::PING }>(stream) {
            Ok(payload) => stream.write_all(&payload)?,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/serve_tests.rs"]
mod tests;
