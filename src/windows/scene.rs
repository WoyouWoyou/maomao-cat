use std::io::{self, Cursor};
use std::ptr::null_mut;

use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow},
};

use crate::{
    notify::Notice,
    pose::Pose,
    skin::{self, Skin},
};

pub(crate) const WIDTH: i32 = 256;
pub(crate) const PET_HEIGHT: i32 = 223;
pub(crate) const TOP: i32 = 125;
pub(crate) const HEIGHT: i32 = PET_HEIGHT + TOP;

#[derive(Clone, Copy)]
pub(crate) struct Key {
    pub(crate) label: &'static str,
    pub(crate) rect: Option<[i32; 4]>,
}

pub(crate) fn keys() -> [Option<Key>; 128] {
    let mut keys = [None; 128];
    for line in include_str!("../../assets/keyboard.tsv").lines() {
        if line.starts_with('#') {
            continue;
        }
        let fields: Vec<_> = line.split('\t').collect();
        let Ok(code) = fields[0].parse::<usize>() else {
            continue;
        };
        let rect = if fields.len() == 5 {
            let row: i32 = fields[2].parse().unwrap();
            let slot: f64 = fields[3].parse().unwrap();
            let width: f64 = fields[4].parse().unwrap();
            Some([
                (15.0 + slot * 12.0).round() as i32,
                173 + row * 7,
                (width * 12.0 - 1.25).round() as i32,
                6,
            ])
        } else {
            None
        };
        let label = match code {
            54 | 55 => "Win",
            56 | 60 => "Shift",
            58 | 61 => "Alt",
            59 | 62 => "Ctrl",
            _ => fields[1],
        };
        keys[code] = Some(Key { label, rect });
    }
    keys
}

pub(crate) fn vk_to_key(vk: u32) -> Option<usize> {
    Some(match vk {
        0x41..=0x5a => [
            0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7,
            16, 6,
        ][(vk - 0x41) as usize],
        0x30..=0x39 => [29, 18, 19, 20, 21, 23, 22, 26, 28, 25][(vk - 0x30) as usize],
        0x70..=0x7b => {
            [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111][(vk - 0x70) as usize]
        }
        0x60..=0x69 => [82, 83, 84, 85, 86, 87, 88, 89, 91, 92][(vk - 0x60) as usize],
        0x08 => 51,
        0x09 => 48,
        0x0d => 36,
        0x14 => 57,
        0x1b => 53,
        0x20 => 49,
        0x21 => 116,
        0x22 => 121,
        0x23 => 119,
        0x24 => 115,
        0x25 => 123,
        0x26 => 126,
        0x27 => 124,
        0x28 => 125,
        0x2e => 117,
        0x5b => 55,
        0x5c => 54,
        0xa0 | 0x10 => 56,
        0xa1 => 60,
        0xa2 | 0x11 => 59,
        0xa3 => 62,
        0xa4 | 0x12 => 58,
        0xa5 => 61,
        0xba => 41,
        0xbb => 24,
        0xbc => 43,
        0xbd => 27,
        0xbe => 47,
        0xbf => 44,
        0xc0 => 50,
        0xdb => 33,
        0xdc => 42,
        0xdd => 30,
        0xde => 39,
        0xe2 => 10,
        0x6a => 67,
        0x6b => 69,
        0x6d => 78,
        0x6e => 65,
        0x6f => 75,
        _ => return None,
    })
}

struct Image {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Image {
    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(io::Error::other)?;
        let width = reader.info().width as usize;
        let height = reader.info().height as usize;
        if !(1..=768).contains(&width) || !(1..=768).contains(&height) {
            return Err(io::Error::other("image dimensions are out of range"));
        }
        let mut input = vec![
            0;
            reader
                .output_buffer_size()
                .ok_or_else(|| io::Error::other("image too large"))?
        ];
        let frame = reader.next_frame(&mut input).map_err(io::Error::other)?;
        input.truncate(frame.buffer_size());
        let rgba = match frame.color_type {
            png::ColorType::Rgba => input,
            png::ColorType::Rgb => input
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            png::ColorType::Grayscale => input.into_iter().flat_map(|c| [c, c, c, 255]).collect(),
            png::ColorType::GrayscaleAlpha => input
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            png::ColorType::Indexed => return Err(io::Error::other("unexpanded image palette")),
        };
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    fn draw(&self, canvas: &mut [u8], [x, y, w, h]: [i32; 4]) {
        for dy in 0..h {
            let yy = y + dy;
            if !(0..HEIGHT).contains(&yy) {
                continue;
            }
            let gy = ((dy as f64 + 0.5) * self.height as f64 / h as f64 - 0.5)
                .clamp(0.0, (self.height - 1) as f64);
            let sy = gy as usize;
            let fy = gy - sy as f64;
            for dx in 0..w {
                let xx = x + dx;
                if !(0..WIDTH).contains(&xx) {
                    continue;
                }
                let gx = ((dx as f64 + 0.5) * self.width as f64 / w as f64 - 0.5)
                    .clamp(0.0, (self.width - 1) as f64);
                let sx = gx as usize;
                let fx = gx - sx as f64;
                let next_x = (sx + 1).min(self.width - 1);
                let next_y = (sy + 1).min(self.height - 1);
                let sample = |c: usize| -> u8 {
                    let a = self.rgba[(sy * self.width + sx) * 4 + c] as f64;
                    let b = self.rgba[(sy * self.width + next_x) * 4 + c] as f64;
                    let d = self.rgba[(next_y * self.width + sx) * 4 + c] as f64;
                    let e = self.rgba[(next_y * self.width + next_x) * 4 + c] as f64;
                    let top = a + (b - a) * fx;
                    let bot = d + (e - d) * fx;
                    (top + (bot - top) * fy).round() as u8
                };
                let index = (yy * WIDTH + xx) as usize * 4;
                pixel(
                    &mut canvas[index..index + 4],
                    [sample(0), sample(1), sample(2), sample(3)],
                );
            }
        }
    }
}

fn pixel(dst: &mut [u8], src: [u8; 4]) {
    let alpha = u16::from(src[3]);
    let remaining = 255 - alpha;
    for (out, color) in dst[..3].iter_mut().zip(src[..3].iter().rev()) {
        *out = ((u16::from(*color) * alpha + u16::from(*out) * remaining + 127) / 255) as u8;
    }
    dst[3] = (alpha + (u16::from(dst[3]) * remaining + 127) / 255) as u8;
}

fn fill(canvas: &mut [u8], [x, y, w, h]: [i32; 4], color: [u8; 4]) {
    for row in y.max(0)..(y + h).min(HEIGHT) {
        for col in x.max(0)..(x + w).min(WIDTH) {
            let i = (row * WIDTH + col) as usize * 4;
            pixel(&mut canvas[i..i + 4], color);
        }
    }
}

pub(crate) struct Scene {
    desk: Image,
    mouse: Image,
    skin: Skin,
    frames: [Option<Image>; skin::FRAME_NAMES.len()],
    canvas: Vec<u8>,
}

impl Scene {
    pub(crate) fn new(skin: Skin) -> io::Result<Self> {
        let mut scene = Self {
            desk: Image::decode(include_bytes!("../../assets/desk.png"))?,
            mouse: Image::decode(include_bytes!("../../assets/mouse-light.png"))?,
            skin: skin.clone(),
            frames: std::array::from_fn(|_| None),
            canvas: vec![0; (WIDTH * HEIGHT * 4) as usize],
        };
        scene.set_skin(skin)?;
        Ok(scene)
    }

    pub(crate) fn skin_id(&self) -> &str {
        &self.skin.id
    }

    pub(crate) fn set_skin(&mut self, skin: Skin) -> io::Result<()> {
        let idle = skin
            .frame(0)
            .ok_or_else(|| io::Error::other("skin is missing idle.png"))?;
        let frame = Image::decode(&idle)?;
        self.frames = std::array::from_fn(|_| None);
        self.frames[0] = Some(frame);
        self.skin = skin;
        Ok(())
    }

    pub(crate) fn render(&mut self, pose: Pose, key: Option<Key>, notice: Option<&Notice>) {
        self.canvas.fill(0);
        self.desk
            .draw(&mut self.canvas, [0, TOP, WIDTH, PET_HEIGHT]);
        if let Some(key) = key.and_then(|k| k.rect) {
            let [x, y, w, h] = key;
            fill(&mut self.canvas, [x, TOP + y, w, h], [255, 194, 80, 125]);
        }
        if pose == Pose::Mouse {
            self.mouse.draw(&mut self.canvas, [209, TOP + 178, 15, 18]);
        }
        let index = pose as usize;
        if self.frames[index].is_none() {
            self.frames[index] = self
                .skin
                .frame(index)
                .and_then(|data| Image::decode(&data).ok());
        }
        if let Some(image) = self.frames[index].as_ref().or(self.frames[0].as_ref()) {
            image.draw(&mut self.canvas, [53, TOP - 3, 165, 179]);
        }
        if key.is_some() {
            fill(
                &mut self.canvas,
                [192, TOP + 53, 60, 28],
                [216, 171, 81, 255],
            );
            fill(&mut self.canvas, [193, TOP + 54, 58, 26], [40, 31, 25, 255]);
        }
        if notice.is_some() {
            fill(&mut self.canvas, [4, 2, 248, 118], [209, 169, 96, 255]);
            fill(&mut self.canvas, [5, 3, 246, 116], [37, 28, 24, 255]);
        }
    }

    pub(crate) fn present(
        &self,
        hwnd: HWND,
        x: i32,
        y: i32,
        key: Option<Key>,
        notice: Option<&Notice>,
    ) -> io::Result<()> {
        unsafe {
            let surface = Surface::new(&self.canvas)?;
            if let Some(key) = key {
                surface.text(
                    key.label,
                    RECT {
                        left: 194,
                        top: TOP + 55,
                        right: 250,
                        bottom: TOP + 79,
                    },
                    16,
                    true,
                    false,
                );
            }
            if let Some(notice) = notice {
                surface.text(
                    &notice.title,
                    RECT {
                        left: 14,
                        top: 10,
                        right: 241,
                        bottom: 35,
                    },
                    16,
                    false,
                    false,
                );
                surface.text(
                    &notice.message,
                    RECT {
                        left: 14,
                        top: 38,
                        right: 241,
                        bottom: 114,
                    },
                    13,
                    false,
                    true,
                );
            }
            let ok = UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &POINT { x, y },
                &SIZE {
                    cx: WIDTH,
                    cy: HEIGHT,
                },
                surface.dc,
                &POINT { x: 0, y: 0 },
                0,
                &BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
                ULW_ALPHA,
            );
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u8,
}

impl Surface {
    unsafe fn new(src: &[u8]) -> io::Result<Self> {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Err(io::Error::last_os_error());
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: WIDTH,
                    biHeight: -HEIGHT,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if bitmap.is_null() || pixels.is_null() {
                let error = io::Error::last_os_error();
                DeleteDC(dc);
                return Err(error);
            }
            let previous = SelectObject(dc, bitmap);
            let pixels: *mut u8 = pixels.cast();
            std::ptr::copy_nonoverlapping(src.as_ptr(), pixels, src.len());
            Ok(Self {
                dc,
                bitmap,
                previous,
                pixels,
            })
        }
    }

    unsafe fn text(&self, value: &str, mut rect: RECT, height: i32, center: bool, wrap: bool) {
        unsafe {
            let font = CreateFontW(
                -height,
                0,
                0,
                0,
                if wrap { 400 } else { 600 },
                0,
                0,
                0,
                DEFAULT_CHARSET.into(),
                0,
                0,
                ANTIALIASED_QUALITY.into(),
                DEFAULT_PITCH.into(),
                windows_sys::w!("Microsoft YaHei UI"),
            );
            if font.is_null() {
                return;
            }
            let old = SelectObject(self.dc, font);
            SetBkMode(self.dc, TRANSPARENT as i32);
            SetTextColor(self.dc, 0x00_b9_e0_ff);
            let text: Vec<u16> = value.encode_utf16().collect();
            let format = if wrap {
                DT_WORDBREAK
            } else {
                DT_SINGLELINE | DT_END_ELLIPSIS | DT_VCENTER
            };
            let align = if center { DT_CENTER } else { DT_LEFT };
            let bounds = rect;
            DrawTextW(
                self.dc,
                text.as_ptr(),
                text.len() as i32,
                &mut rect,
                format | align | DT_NOPREFIX,
            );
            GdiFlush();
            // GDI writes RGB only. Text boxes already have opaque backplates.
            for y in bounds.top..bounds.bottom {
                for x in bounds.left..bounds.right {
                    *self.pixels.add((y * WIDTH + x) as usize * 4 + 3) = 255;
                }
            }
            SelectObject(self.dc, old);
            DeleteObject(font);
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
