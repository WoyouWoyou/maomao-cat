use std::io::{self, BufRead, BufReader, Read};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::{Server, send, socket_path};
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub(crate) use windows::{Server, send, socket_path};

use serde::{Deserialize, Serialize};

const MAX_FRAME: usize = 4096;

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

fn request_frame(notice: &Notice) -> io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec(notice)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn check_reply(reply: &[u8]) -> io::Result<()> {
    if reply == b"ok\n" {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(reply).trim().to_owned(),
        ))
    }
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
