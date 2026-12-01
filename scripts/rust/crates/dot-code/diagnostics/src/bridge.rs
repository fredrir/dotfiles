use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use dot_code_workspace::snippet::Diagnostic;
use rustix::process::getuid;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::Report;

const OWNER_TIMEOUT: Duration = Duration::from_secs(1);
const DIAGNOSTICS_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Deserialize)]
struct Owner {
    root: Option<PathBuf>,
    open: bool,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Reply {
    Failed {
        error: String,
    },
    Found {
        root: Option<PathBuf>,
        text: String,
        diagnostics: Vec<Diagnostic>,
    },
}

pub fn directory(runtime: &Path) -> PathBuf {
    runtime.join("dot-code")
}

pub fn report(path: &Path, runtime: &Path) -> Result<Option<Report>, String> {
    let directory = directory(runtime);
    if !private(&directory) {
        return Ok(None);
    }
    let sockets: Vec<PathBuf> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|socket| {
            socket
                .extension()
                .is_some_and(|extension| extension == "sock")
        })
        .collect();
    let owners: Vec<(PathBuf, Owner)> = thread::scope(|scope| {
        let asks: Vec<_> = sockets
            .iter()
            .map(|socket| {
                scope.spawn(move || (socket, ask::<Owner>(socket, "owner", path, OWNER_TIMEOUT)))
            })
            .collect();
        asks.into_iter()
            .filter_map(|ask| ask.join().ok())
            .filter_map(|(socket, owner)| match owner {
                Ok(owner) => Some((socket.clone(), owner)),
                Err(error) => {
                    if matches!(
                        error.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                    ) {
                        let _ = fs::remove_file(socket);
                    }
                    None
                }
            })
            .collect()
    });
    let Some((socket, _)) = owners
        .into_iter()
        .filter(|(_, owner)| owner.open || owner.root.is_some())
        .max_by_key(|(_, owner)| {
            (
                owner.open,
                owner
                    .root
                    .as_ref()
                    .map_or(0, |root| root.components().count()),
            )
        })
    else {
        return Ok(None);
    };
    match ask::<Reply>(&socket, "diagnostics", path, DIAGNOSTICS_TIMEOUT) {
        Ok(Reply::Found {
            root,
            text,
            diagnostics,
        }) => Ok(Some(Report {
            root,
            text,
            diagnostics,
            warnings: Vec::new(),
        })),
        Ok(Reply::Failed { error }) => Err(format!("vscode: {error}")),
        Err(error) => Err(format!("vscode: {error}")),
    }
}

fn private(directory: &Path) -> bool {
    fs::metadata(directory).is_ok_and(|metadata| {
        metadata.is_dir() && metadata.uid() == getuid().as_raw() && metadata.mode() & 0o077 == 0
    })
}

fn ask<T: DeserializeOwned>(
    socket: &Path,
    method: &str,
    path: &Path,
    timeout: Duration,
) -> io::Result<T> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    writeln!(stream, "{}", json!({ "method": method, "path": path }))?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    serde_json::from_str(&line).map_err(io::Error::other)
}
