use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;

pub(crate) const FRAME_NAMES: [&str; 13] = [
    "idle",
    "left",
    "right",
    "mouse",
    "up",
    "up-right",
    "look-right",
    "down-right",
    "down",
    "down-left",
    "look-left",
    "up-left",
    "resting",
];

macro_rules! built_in {
    ($name:literal) => {
        &[
            include_bytes!(concat!("../assets/skins/", $name, "/idle.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/left.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/right.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/mouse.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/up.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/up-right.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/look-right.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/down-right.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/down.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/down-left.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/look-left.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/up-left.png")),
            include_bytes!(concat!("../assets/skins/", $name, "/resting.png")),
        ]
    };
}

#[derive(Clone)]
enum Source {
    BuiltIn(&'static [&'static [u8]; FRAME_NAMES.len()]),
    Directory(PathBuf),
}

#[derive(Clone)]
pub(crate) struct Skin {
    pub id: String,
    pub name: String,
    source: Source,
}

#[derive(Deserialize)]
struct Manifest {
    name: String,
}

impl Skin {
    pub fn frame(&self, index: usize) -> Option<Cow<'static, [u8]>> {
        match &self.source {
            Source::BuiltIn(frames) => Some(Cow::Borrowed(frames[index])),
            Source::Directory(directory) => {
                let file = directory.join(format!("{}.png", FRAME_NAMES[index]));
                read_png(&file).map(Cow::Owned)
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn data_directory() -> io::Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is unavailable"))?;
    Ok(PathBuf::from(home).join("Library/Application Support/maomao-cat"))
}

#[cfg(target_os = "windows")]
pub(crate) fn data_directory() -> io::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| io::Error::other("LOCALAPPDATA is unavailable"))?;
    Ok(PathBuf::from(base).join("maomao-cat"))
}

pub(crate) fn skin_directory() -> io::Result<PathBuf> {
    let path = data_directory()?.join("skins");
    fs::create_dir_all(&path)?;
    Ok(path)
}

fn built_in_skins() -> [Skin; 3] {
    [
        Skin {
            // Keep the selection ID used by the original custom skin.
            id: "ember".into(),
            name: "肥肥".into(),
            source: Source::BuiltIn(built_in!("feifei")),
        },
        Skin {
            id: "coal".into(),
            name: "煤球 · Coal".into(),
            source: Source::BuiltIn(built_in!("coal")),
        },
        Skin {
            id: "cream".into(),
            name: "奶油 · Cream".into(),
            source: Source::BuiltIn(built_in!("cream")),
        },
    ]
}

pub(crate) fn available() -> Vec<Skin> {
    let mut skins = Vec::from(built_in_skins());
    if let Ok(entries) = skin_directory().and_then(fs::read_dir) {
        let mut custom = entries
            .flatten()
            .filter_map(|entry| {
                if !entry.file_type().ok()?.is_dir() {
                    return None;
                }
                let id = entry.file_name().into_string().ok()?;
                if !valid_id(&id) || skins.iter().any(|skin| skin.id == id) {
                    return None;
                }
                let path = entry.path();
                let json = read_limited(&path.join("skin.json"), 4096).ok()?;
                let model: Manifest = serde_json::from_slice(&json).ok()?;
                let name = model.name.trim();
                if name.is_empty()
                    || name.chars().count() > 48
                    || name.chars().any(char::is_control)
                {
                    return None;
                }
                read_png(&path.join("idle.png"))?;
                Some(Skin {
                    id,
                    name: name.into(),
                    source: Source::Directory(path),
                })
            })
            .collect::<Vec<_>>();
        custom.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        skins.extend(custom);
    }
    skins
}

pub(crate) fn selected_id() -> Option<String> {
    fs::read_to_string(data_directory().ok()?.join("skin-id"))
        .ok()
        .map(|id| id.trim().to_owned())
        .filter(|id| valid_id(id))
}

pub(crate) fn save_selection(id: &str) -> io::Result<()> {
    let directory = data_directory()?;
    fs::create_dir_all(&directory)?;
    let temp = directory.join(format!(".skin-id.{}.tmp", std::process::id()));
    fs::write(&temp, id)?;
    fs::rename(temp, directory.join("skin-id"))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn read_limited(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take((max + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(io::Error::other("skin file is too large"));
    }
    Ok(bytes)
}

fn read_png(path: &Path) -> Option<Vec<u8>> {
    let bytes = read_limited(path, 2 * 1024 * 1024).ok()?;
    if bytes.get(..16)? != b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    ((1..=768).contains(&width) && (1..=768).contains(&height)).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_feifei_skin_embeds_each_pose() {
        let [skin, _, _] = built_in_skins();
        assert_eq!(skin.id, "ember");
        assert_eq!(skin.name, "肥肥");
        for (index, name) in FRAME_NAMES.iter().enumerate() {
            let frame = skin
                .frame(index)
                .unwrap_or_else(|| panic!("missing {name}.png"));
            assert!(matches!(frame, Cow::Borrowed(_)));
            assert!(frame.starts_with(b"\x89PNG\r\n\x1a\n"), "{name}.png");
            assert_eq!(&frame[16..24], &[0, 0, 0, 192, 0, 0, 0, 208], "{name}.png");
        }
    }
}
