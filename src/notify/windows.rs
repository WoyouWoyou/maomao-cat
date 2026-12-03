use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::{
    Foundation::{ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, LocalFree},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        },
        GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
    System::{
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_TYPE_BYTE, PeekNamedPipe, WaitNamedPipeW,
        },
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

use super::{MAX_FRAME, Notice, check_reply, read_line, request_frame};

const DEADLINE: Duration = Duration::from_millis(750);

fn account_sid() -> io::Result<String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut bytes = 0;
        GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut bytes);
        let mut data = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        if data.is_empty()
            || GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                data.as_mut_ptr().cast(),
                bytes,
                &mut bytes,
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let user = &*data.as_ptr().cast::<TOKEN_USER>();
        let mut sid = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid) == 0 {
            return Err(io::Error::last_os_error());
        }
        let len = (0..).find(|i| *sid.add(*i) == 0).unwrap();
        let value = String::from_utf16_lossy(std::slice::from_raw_parts(sid, len));
        LocalFree(sid.cast());
        Ok(value)
    }
}

fn pipe_path(sid: &str) -> PathBuf {
    PathBuf::from(format!(r"\\.\pipe\maomao-cat-{sid}"))
}

pub(crate) fn socket_path() -> io::Result<PathBuf> {
    Ok(pipe_path(&account_sid()?))
}

fn create_pipe(sid: &str) -> io::Result<(PathBuf, File)> {
    let path = pipe_path(sid);
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})")
        .encode_utf16()
        .chain([0])
        .collect();
    unsafe {
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let access = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let pipe = CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            4096,
            4096,
            200,
            &access,
        );
        let error = io::Error::last_os_error();
        LocalFree(descriptor);
        if pipe == INVALID_HANDLE_VALUE {
            return Err(error);
        }
        Ok((path, File::from_raw_handle(pipe)))
    }
}

fn connect(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true).write(true);
    match opts.open(path) {
        Ok(file) => Ok(file),
        Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
            let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            unsafe { WaitNamedPipeW(name.as_ptr(), 250) };
            opts.open(path)
        }
        Err(error) => Err(error),
    }
}

fn available(pipe: HANDLE) -> io::Result<usize> {
    let mut bytes = 0;
    if unsafe { PeekNamedPipe(pipe, null_mut(), 0, null_mut(), &mut bytes, null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(bytes as usize)
}

fn receive_line(file: &mut File) -> io::Result<Vec<u8>> {
    let deadline = Instant::now() + DEADLINE;
    let mut bytes = Vec::new();
    let mut buffer = [0; 512];
    while Instant::now() < deadline {
        let count = available(file.as_raw_handle())?.min(buffer.len());
        if count == 0 {
            thread::sleep(Duration::from_millis(8));
            continue;
        }
        let read = file.read(&mut buffer[..count])?;
        bytes.extend_from_slice(&buffer[..read]);
        if bytes.contains(&b'\n') || bytes.len() > MAX_FRAME {
            return read_line(bytes.as_slice());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "notification timed out",
    ))
}

pub(crate) fn send(notice: Notice) -> io::Result<()> {
    let notice = notice.validate()?;
    let mut client = connect(&socket_path()?).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("start maomao-cat on this PC first ({error})"),
        )
    })?;
    client.write_all(&request_frame(&notice)?)?;
    check_reply(&receive_line(&mut client)?)
}

pub(crate) struct Server {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(receive: impl Fn(Notice) + Send + 'static) -> io::Result<Self> {
        let (path, mut pipe) = create_pipe(&account_sid()?)?;
        let stop = Arc::new(AtomicBool::new(false));
        let shutdown = stop.clone();
        let worker = thread::Builder::new()
            .name("local-notices".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                while !shutdown.load(Ordering::Relaxed) {
                    let handle = pipe.as_raw_handle();
                    let connected = unsafe { ConnectNamedPipe(handle, null_mut()) };
                    if connected == 0
                        && io::Error::last_os_error().raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32)
                    {
                        break;
                    }
                    if shutdown.load(Ordering::Relaxed) {
                        break;
                    }
                    let request = receive_line(&mut pipe)
                        .and_then(|line| serde_json::from_slice::<Notice>(&line).map_err(io::Error::from))
                        .and_then(Notice::validate);
                    let reply: &[u8] = match request {
                        Ok(notice) => {
                            receive(notice);
                            b"ok\n"
                        }
                        Err(_) => b"invalid notice; expected a JSON line with title and optional message\n",
                    };
                    if pipe.write_all(reply).is_ok() {
                        // A normal client closes after reading. Bound the wait so a stalled
                        // local client cannot keep the listener occupied indefinitely.
                        let deadline = Instant::now() + DEADLINE;
                        while !shutdown.load(Ordering::Relaxed)
                            && Instant::now() < deadline
                            && available(handle).is_ok()
                        {
                            thread::sleep(Duration::from_millis(8));
                        }
                    }
                    unsafe { DisconnectNamedPipe(handle) };
                }
            })?;
        Ok(Self {
            path,
            stop,
            worker: Some(worker),
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = connect(&self.path);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
