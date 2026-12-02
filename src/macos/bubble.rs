use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSBackingStoreType, NSBox, NSColor, NSFloatingWindowLevel, NSFont, NSScreen, NSTextField,
    NSView, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, ns_string};

use super::scene::box_view;
use crate::notify::Notice;

const WIDTH: f64 = 290.0;

pub(super) struct TaskBubble {
    window: Retained<NSWindow>,
    background: Retained<NSBox>,
    title: Retained<NSTextField>,
    message: Retained<NSTextField>,
}

impl TaskBubble {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let frame = rect(0.0, 0.0, WIDTH, 80.0);
        // The retained window belongs to the main-thread scene and never claims focus.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(ns_string!("maomao-cat 通知"));
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setIgnoresMouseEvents(true);
        window.setLevel(NSFloatingWindowLevel + 1);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );

        let root = NSView::initWithFrame(NSView::alloc(mtm), frame);
        let background = box_view(
            mtm,
            frame,
            &NSColor::colorWithSRGBRed_green_blue_alpha(0.12, 0.10, 0.09, 0.97),
            15.0,
        );
        background.setBorderWidth(1.0);
        background.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.85, 0.69, 0.36, 0.9,
        ));
        root.addSubview(&background);

        let title = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
        title.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
        title.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            1.0, 0.90, 0.65, 1.0,
        )));
        root.addSubview(&title);

        let message = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
        message.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        message.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.95, 0.91, 0.85, 1.0,
        )));
        root.addSubview(&message);
        window.setContentView(Some(&root));

        Self {
            window,
            background,
            title,
            message,
        }
    }

    pub fn show(&self, notice: &Notice, pet: &NSWindow, mtm: MainThreadMarker) {
        let length = notice.message.chars().count();
        let body_height = if length == 0 {
            0.0
        } else {
            length.div_ceil(21) as f64 * 16.0 + 4.0
        };
        let title_height = (notice.title.chars().count() + 2).div_ceil(17) as f64 * 18.0 + 4.0;
        let height = 24.0 + title_height + body_height;
        let pet_frame = pet.frame();
        let mut x = pet_frame.origin.x + (pet_frame.size.width - WIDTH) / 2.0;
        let mut y = pet_frame.origin.y + pet_frame.size.height + 7.0;
        if let Some(screen) = pet.screen().or_else(|| NSScreen::mainScreen(mtm)) {
            let area = screen.visibleFrame();
            if y + height > area.origin.y + area.size.height {
                y = pet_frame.origin.y - height - 7.0;
            }
            x = x
                .max(area.origin.x + 4.0)
                .min(area.origin.x + area.size.width - WIDTH - 4.0);
            y = y
                .max(area.origin.y + 4.0)
                .min(area.origin.y + area.size.height - height - 4.0);
        }
        self.window
            .setFrame_display(rect(x, y, WIDTH, height), false);
        self.background.setFrame(rect(0.0, 0.0, WIDTH, height));
        self.title
            .setFrame(rect(16.0, height - 33.0, WIDTH - 32.0, 21.0));
        self.title
            .setStringValue(&NSString::from_str(&format!("✓  {}", notice.title)));
        self.message
            .setFrame(rect(17.0, 11.0, WIDTH - 34.0, body_height));
        self.message
            .setStringValue(&NSString::from_str(&notice.message));
        self.message.setHidden(length == 0);
        self.window.orderFrontRegardless();
    }

    pub fn hide(&self) {
        self.window.orderOut(None);
        self.title.setStringValue(ns_string!(""));
        self.message.setStringValue(ns_string!(""));
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}
