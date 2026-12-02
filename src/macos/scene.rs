use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBox, NSBoxType, NSColor, NSFont, NSImage, NSImageScaling, NSImageView, NSTextAlignment,
    NSTextField, NSTitlePosition, NSView,
};
use objc2_foundation::{NSData, NSPoint, NSRect, NSSize, NSString, ns_string};

use super::skin::{FRAME_NAMES, Skin};

pub(super) const WIDTH: f64 = 256.0;
pub(super) const HEIGHT: f64 = 223.0;
const SPRITE_SIZE: NSSize = NSSize::new(165.0, 179.0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Pose {
    Idle,
    Left,
    Right,
    Mouse,
    Up,
    UpRight,
    LookRight,
    DownRight,
    Down,
    DownLeft,
    LookLeft,
    UpLeft,
    Resting,
}

impl Pose {
    pub(super) fn gaze(dx: f64, dy: f64) -> Self {
        if dx.hypot(dy) < 40.0 {
            return Self::Idle;
        }
        const DIRECTIONS: [Pose; 8] = [
            Pose::LookRight,
            Pose::UpRight,
            Pose::Up,
            Pose::UpLeft,
            Pose::LookLeft,
            Pose::DownLeft,
            Pose::Down,
            Pose::DownRight,
        ];
        let octant = (dy.atan2(dx) / std::f64::consts::FRAC_PI_4).round() as i32;
        DIRECTIONS[octant.rem_euclid(8) as usize]
    }
}

#[derive(Clone, Copy)]
pub(super) struct Key {
    pub label: &'static str,
    pub rect: Option<NSRect>,
}

pub(super) fn keyboard() -> [Option<Key>; 128] {
    let mut keys = [None; 128];
    for line in include_str!("../../assets/keyboard.tsv").lines() {
        if line.starts_with('#') {
            continue;
        }
        let mut fields = line.split('\t');
        let code = fields.next().and_then(|s| s.parse::<usize>().ok());
        if let (Some(code), Some(label)) = (code, fields.next()) {
            let rect = match (fields.next(), fields.next(), fields.next()) {
                (Some(row), Some(slot), Some(units)) => {
                    let row = row.parse::<f64>().expect("keyboard row");
                    let slot = slot.parse::<f64>().expect("keyboard slot");
                    let units = units.parse::<f64>().expect("keyboard width");
                    Some(rect_from_top(
                        15.0 + slot * 12.0,
                        173.0 + row * 7.0,
                        units * 12.0 - 1.25,
                        5.75,
                    ))
                }
                _ => None,
            };
            keys[code] = Some(Key { label, rect });
        }
    }
    keys
}

pub(super) struct Scene {
    pub root: Retained<NSView>,
    cat: Retained<NSImageView>,
    frames: RefCell<[Option<Retained<NSImage>>; FRAME_NAMES.len()]>,
    skin: RefCell<Skin>,
    shown: Cell<Option<Pose>>,
    mouse: Retained<NSImageView>,
    highlight: Retained<NSBox>,
    badge: Retained<NSBox>,
    label: Retained<NSTextField>,
}

impl Scene {
    pub fn new(mtm: MainThreadMarker, selected: Skin) -> Result<Self, &'static str> {
        let bounds = rect_from_top(0.0, 0.0, WIDTH, HEIGHT);
        let root = NSView::initWithFrame(NSView::alloc(mtm), bounds);
        let desk = image_view(mtm, bounds);
        let desk_image = load_image(include_bytes!("../../assets/desk.png"), bounds.size)?;
        desk.setImage(Some(&desk_image));
        root.addSubview(&desk);

        let highlight = box_view(
            mtm,
            NSRect::ZERO,
            &NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.76, 0.32, 0.50),
            1.4,
        );
        highlight.setHidden(true);
        root.addSubview(&highlight);

        let mouse = image_view(mtm, rect_from_top(209.0, 178.0, 15.0, 18.0));
        let mouse_image = load_image(
            include_bytes!("../../assets/mouse-light.png"),
            mouse.frame().size,
        )?;
        mouse.setImage(Some(&mouse_image));
        mouse.setHidden(true);
        root.addSubview(&mouse);

        let cat = image_view(
            mtm,
            rect_from_top(53.0, -3.0, SPRITE_SIZE.width, SPRITE_SIZE.height),
        );
        root.addSubview(&cat);

        let badge = box_view(
            mtm,
            rect_from_top(194.0, 55.0, 57.0, 26.0),
            &NSColor::colorWithSRGBRed_green_blue_alpha(0.16, 0.12, 0.10, 0.96),
            7.0,
        );
        badge.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.89, 0.73, 0.37, 1.0,
        ));
        badge.setBorderWidth(1.0);
        badge.setHidden(true);
        root.addSubview(&badge);

        let label = NSTextField::labelWithString(ns_string!(""), mtm);
        label.setFrame(rect_from_top(196.0, 59.0, 53.0, 18.0));
        label.setAlignment(NSTextAlignment::Center);
        label.setFont(Some(&NSFont::boldSystemFontOfSize(12.0)));
        label.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            1.0, 0.89, 0.61, 1.0,
        )));
        label.setHidden(true);
        root.addSubview(&label);

        let mut frames = std::array::from_fn(|_| None);
        frames[0] = Some(load_frame(&selected, Pose::Idle).ok_or("invalid skin idle frame")?);
        let scene = Self {
            root,
            cat,
            frames: RefCell::new(frames),
            skin: RefCell::new(selected),
            shown: Cell::new(None),
            mouse,
            highlight,
            badge,
            label,
        };
        scene.show_pose(Pose::Idle);
        Ok(scene)
    }

    pub fn skin_id(&self) -> String {
        self.skin.borrow().id.clone()
    }

    pub fn set_skin(&self, skin: Skin) -> Result<(), &'static str> {
        let idle = load_frame(&skin, Pose::Idle).ok_or("无法读取这套皮肤的 idle.png")?;
        let previous_pose = self.shown.replace(None).unwrap_or(Pose::Idle);
        let mut frames = std::array::from_fn(|_| None);
        frames[Pose::Idle as usize] = Some(idle);
        *self.frames.borrow_mut() = frames;
        *self.skin.borrow_mut() = skin;
        self.show_pose(previous_pose);
        Ok(())
    }

    pub fn show_pose(&self, pose: Pose) {
        if self.shown.get() == Some(pose) {
            return;
        }
        let mut frames = self.frames.borrow_mut();
        let index = pose as usize;
        if frames[index].is_none() {
            frames[index] = load_frame(&self.skin.borrow(), pose);
        }
        self.cat
            .setImage(frames[index].as_deref().or(frames[0].as_deref()));
        self.mouse.setHidden(pose != Pose::Mouse);
        self.shown.set(Some(pose));
    }

    pub fn show_key(&self, key: Option<Key>) {
        self.highlight
            .setHidden(key.and_then(|key| key.rect).is_none());
        if let Some(rect) = key.and_then(|key| key.rect) {
            self.highlight.setFrame(rect);
        }
        self.badge.setHidden(key.is_none());
        self.label.setHidden(key.is_none());
        if let Some(key) = key {
            self.label.setStringValue(&NSString::from_str(key.label));
        } else {
            self.label.setStringValue(ns_string!(""));
        }
    }
}

fn rect_from_top(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(x, HEIGHT - y - height),
        NSSize::new(width, height),
    )
}

fn image_view(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSImageView> {
    let view = NSImageView::initWithFrame(NSImageView::alloc(mtm), frame);
    view.setImageScaling(NSImageScaling::ScaleAxesIndependently);
    view
}

pub(super) fn box_view(
    mtm: MainThreadMarker,
    frame: NSRect,
    fill: &NSColor,
    radius: f64,
) -> Retained<NSBox> {
    let view = NSBox::initWithFrame(NSBox::alloc(mtm), frame);
    view.setBoxType(NSBoxType::Custom);
    view.setTitlePosition(NSTitlePosition::NoTitle);
    view.setBorderWidth(0.0);
    view.setCornerRadius(radius);
    view.setFillColor(fill);
    view
}

fn load_image(bytes: &[u8], size: NSSize) -> Result<Retained<NSImage>, &'static str> {
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))
        .ok_or("could not decode an embedded Ember frame")?;
    image.setSize(size);
    Ok(image)
}

fn load_frame(skin: &Skin, pose: Pose) -> Option<Retained<NSImage>> {
    let bytes = skin.frame(pose as usize)?;
    load_image(&bytes, SPRITE_SIZE).ok()
}
