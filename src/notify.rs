use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Serialize};

const MAX_FRAME: usize = 4096;
const TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Notice {
    pub title: String,
    #[serde(default)]
    pub message: String,
}

impl Notice {
    fn validate(self) -> io::Result<Self> {
        let title = self.title.trim();
        let message = self.message.trim();
        if title.is_empty()
            || title.chars().count() > 40
            || message.chars().count() > 160
            || title.chars().chain(message.chars()).any(char::is_control)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a title of 1–40 characters and a message of up to 160 characters, on one line",
            ));
        }
        Ok(Self {
            title: title.to_owned(),
            message: message.to_owned(),
        })
    }
}

pub(crate) fn socket_path() -> io::Result<PathBuf> {
    let uid = unsafe { libc::geteuid() };
    let mut bytes = [0u8; 1024];
    // Darwin's per-user directory is the same for GUI apps and agents with a minimal environment.
    let length = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            bytes.as_mut_ptr().cast(),
            bytes.len(),
        )
    };
    if length == 0 || length > bytes.len() {
        return Err(io::Error::other(
            "could not find the macOS user runtime directory",
        ));
    }
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(std::ffi::OsStr::from_bytes(&bytes[..length - 1]))
        .join(format!("maomao-cat-{uid}"));
    match fs::DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let info = fs::symlink_metadata(&path)?;
    if !info.is_dir() || info.uid() != uid || info.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the notification directory is not private to this user",
        ));
    }
    Ok(path.join("notify.sock"))
}

pub(crate) fn send(notice: Notice) -> io::Result<()> {
    let notice = notice.validate()?;
    let mut client = UnixStream::connect(socket_path()?).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("start maomao-cat on this Mac first ({error})"),
        )
    })?;
    set_timeouts(&client)?;
    let mut request = serde_json::to_vec(&notice)?;
    request.push(b'\n');
    client.write_all(&request)?;
    let reply = read_line(client)?;
    if reply == b"ok\n" {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&reply).trim().to_owned(),
        ))
    }
}

pub(crate) struct Server {
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    _lock: File,
}

impl Server {
    pub fn start(receive: impl Fn(Notice) + Send + 'static) -> io::Result<Self> {
        let socket = socket_path()?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(socket.with_extension("lock"))?;
        // Holding the descriptor serializes startup and stale-socket removal per user.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::other(
                "another maomao-cat notification server is already running",
            ));
        }
        match fs::symlink_metadata(&socket) {
            Ok(info) if info.file_type().is_socket() => fs::remove_file(&socket)?,
            Ok(_) => return Err(io::Error::other("notification path is already occupied")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let listener = UnixListener::bind(&socket)?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
        let stop = Arc::new(AtomicBool::new(false));
        let shutdown = stop.clone();
        let worker = thread::Builder::new().name("local-notices".into()).stack_size(256 * 1024).spawn(move || {
            for stream in listener.incoming() {
                if shutdown.load(Ordering::Relaxed) { break; }
                let Ok(mut stream) = stream else { break; };
                let result = set_timeouts(&stream)
                    .and_then(|()| read_line(&stream))
                    .and_then(|line| serde_json::from_slice::<Notice>(&line).map_err(io::Error::from))
                    .and_then(Notice::validate);
                let reply: &[u8] = match result {
                    Ok(notice) => { receive(notice); b"ok\n" }
                    Err(_) => b"invalid notice; expected a JSON line with title and optional message\n",
                };
                let _ = stream.write_all(reply);
            }
        })?;
        Ok(Self {
            socket,
            stop,
            worker: Some(worker),
            _lock: lock,
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = UnixStream::connect(&self.socket);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let _ = fs::remove_file(&self.socket);
    }
}

fn set_timeouts(stream: &UnixStream) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))
}

fn read_line(reader: impl Read) -> io::Result<Vec<u8>> {
    let mut line = Vec::new();
    BufReader::new(reader)
        .take((MAX_FRAME + 1) as u64)
        .read_until(b'\n', &mut line)?;
    if line.len() > MAX_FRAME || line.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "incomplete or oversized notification",
        ));
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_limits_and_validation() {
        assert!(read_line(&b"{}\n"[..]).is_ok());
        assert!(read_line(&b"{}"[..]).is_err());
        assert!(read_line(&vec![b'x'; MAX_FRAME + 1][..]).is_err());
        assert!(
            Notice {
                title: "  完成 ".into(),
                message: "".into()
            }
            .validate()
            .is_ok()
        );
        assert!(
            Notice {
                title: "done\nagain".into(),
                message: "".into()
            }
            .validate()
            .is_err()
        );
    }
}
