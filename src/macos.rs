mod bubble;
mod scene;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use block2::RcBlock;
use core_foundation::runloop::{CFRunLoop, CFRunLoopSource, kCFRunLoopCommonModes};
use core_graphics::event::{
    CGEventField, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventType, EventField,
};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{DeclaredClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSColor, NSEvent,
    NSFloatingWindowLevel, NSMenu, NSMenuItem, NSScreen, NSStatusBar, NSVariableStatusItemLength,
    NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{NSDate, NSPoint, NSRect, NSSize, NSString, NSTimer, NSURL, ns_string};

use self::bubble::TaskBubble;
use self::scene::{HEIGHT, Key, Pose, Scene, WIDTH, keyboard};
use crate::notify::{Notice, Server};
use crate::skin;

const GAZE_HOLD: Duration = Duration::from_secs(2);
const REST_AFTER_IDLE: Duration = Duration::from_secs(30);

thread_local! {
    static MAIN_STATE: RefCell<Weak<State>> = const { RefCell::new(Weak::new()) };
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

struct InputMonitor {
    tap: CGEventTap<'static>,
    source: CFRunLoopSource,
}

impl Drop for InputMonitor {
    fn drop(&mut self) {
        // The source was added to the main run loop and this owner is main-thread-only.
        unsafe { CFRunLoop::get_current().remove_source(&self.source, kCFRunLoopCommonModes) }
    }
}

struct State {
    window: Retained<NSWindow>,
    scene: Scene,
    skins: RefCell<Vec<skin::Skin>>,
    skins_menu: Retained<NSMenu>,
    bubble: RefCell<Option<TaskBubble>>,
    notice_timer: Retained<NSTimer>,
    mtm: MainThreadMarker,
    keys: [Option<Key>; 128],
    visible_key: Cell<Option<usize>>,
    gesture: Cell<Option<Pose>>,
    gaze: Cell<Pose>,
    rest: Retained<NSTimer>,
    pointer: Retained<NSTimer>,
    pointer_pending: Cell<bool>,
    last_pointer_move: Cell<Option<Instant>>,
    idle_timer: Retained<NSTimer>,
    last_activity: Cell<Instant>,
    lying_down: Cell<bool>,
    input: RefCell<Option<InputMonitor>>,
}

impl State {
    fn notify(&self, notice: Notice) {
        self.activity();
        self.animate(Pose::Right, 0.55);
        self.bubble
            .borrow_mut()
            .get_or_insert_with(|| TaskBubble::new(self.mtm))
            .show(&notice, &self.window, self.mtm);
        self.notice_timer
            .setFireDate(&NSDate::dateWithTimeIntervalSinceNow(8.0));
    }

    fn show_key(&self, code: usize) {
        self.activity();
        let key = self.keys.get(code).copied().flatten();
        self.set_key(key.map(|_| code));
        let is_left = key
            .and_then(|key| key.rect)
            .is_some_and(|rect| rect.origin.x < 105.0);
        self.animate(if is_left { Pose::Left } else { Pose::Right }, 0.38);
    }

    fn set_key(&self, code: Option<usize>) {
        if self.visible_key.replace(code) != code {
            self.scene.show_key(code.and_then(|code| self.keys[code]));
        }
    }

    fn click(&self) {
        self.activity();
        self.set_key(None);
        self.animate(Pose::Mouse, 0.15);
    }

    fn animate(&self, pose: Pose, seconds: f64) {
        if self.window.isVisible() {
            self.gesture.set(Some(pose));
            self.scene.show_pose(pose);
            self.rest
                .setFireDate(&NSDate::dateWithTimeIntervalSinceNow(seconds));
        }
    }

    fn rest(&self) {
        self.set_key(None);
        self.gesture.set(None);
        self.show_resting_pose();
    }

    fn show_resting_pose(&self) {
        if self.gesture.get().is_none() && self.window.isVisible() {
            let pose = if self.lying_down.get() {
                Pose::Resting
            } else {
                self.gaze.get()
            };
            self.scene.show_pose(pose);
        }
    }

    fn activity(&self) {
        self.last_activity.set(Instant::now());
        if self.lying_down.replace(false) {
            self.check_idle();
            self.show_resting_pose();
        }
    }

    fn check_idle(&self) {
        // Recheck only at the deadline, so frequent input never rearms this timer.
        let remaining = REST_AFTER_IDLE.saturating_sub(self.last_activity.get().elapsed());
        if remaining.is_zero() {
            self.lying_down.set(true);
            self.gaze.set(Pose::Idle);
            self.rest();
        } else {
            self.idle_timer
                .setFireDate(&NSDate::dateWithTimeIntervalSinceNow(
                    remaining.as_secs_f64(),
                ));
        }
    }

    fn update_gaze(&self, pointer: NSPoint) {
        let frame = self.window.frame();
        let dx = pointer.x - (frame.origin.x + 93.0);
        let dy = pointer.y - (frame.origin.y + HEIGHT - 52.0);
        self.gaze.set(Pose::gaze(dx, dy));
        self.show_resting_pose();
    }

    fn pointer_tick(&self) {
        self.pointer_pending.set(false);
        if let Some(last_move) = self.last_pointer_move.get() {
            let remaining = GAZE_HOLD.saturating_sub(last_move.elapsed());
            if remaining.is_zero() {
                self.last_pointer_move.set(None);
                self.gaze.set(Pose::Idle);
                self.show_resting_pose();
            } else if self.window.isVisible() {
                self.update_gaze(NSEvent::mouseLocation());
                self.pointer
                    .setFireDate(&NSDate::dateWithTimeIntervalSinceNow(
                        remaining.as_secs_f64(),
                    ));
            }
        }
    }

    fn track_pointer(&self) {
        self.activity();
        if self.window.isVisible() {
            self.last_pointer_move.set(Some(Instant::now()));
            if !self.pointer_pending.replace(true) {
                self.pointer
                    .setFireDate(&NSDate::dateWithTimeIntervalSinceNow(1.0 / 30.0));
            }
        }
    }

    fn connect_input(self: &Rc<Self>) -> bool {
        self.input.borrow_mut().take();
        // CoreGraphics can check the current process's listen permission without prompting.
        let keyboard_allowed = unsafe { CGPreflightListenEventAccess() };
        let mut events = vec![
            CGEventType::LeftMouseDown,
            CGEventType::RightMouseDown,
            CGEventType::OtherMouseDown,
            CGEventType::MouseMoved,
            CGEventType::LeftMouseDragged,
            CGEventType::RightMouseDragged,
            CGEventType::OtherMouseDragged,
            CGEventType::ScrollWheel,
        ];
        if keyboard_allowed {
            events.extend([CGEventType::KeyDown, CGEventType::FlagsChanged]);
        }
        let state = Rc::downgrade(self);
        let Ok(tap) = CGEventTap::new(
            CGEventTapLocation::Session,
            CGEventTapPlacement::TailAppendEventTap,
            CGEventTapOptions::ListenOnly,
            events,
            move |_, event_type, event| {
                if let Some(state) = state.upgrade() {
                    match event_type {
                        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
                            if let Some(monitor) = state.input.borrow().as_ref() {
                                monitor.tap.enable();
                            }
                        }
                        CGEventType::KeyDown | CGEventType::FlagsChanged => {
                            if !state.window.isVisible()
                                || unsafe { IsSecureEventInputEnabled() } != 0
                            {
                                state.activity();
                                state.rest();
                            } else {
                                let field: CGEventField = EventField::KEYBOARD_EVENT_KEYCODE;
                                let code = event.get_integer_value_field(field) as u16;
                                // Query the physical modifier state so releases do not flash the badge.
                                let pressed = matches!(event_type, CGEventType::KeyDown)
                                    || unsafe { CGEventSourceKeyState(1, code) };
                                if pressed {
                                    state.show_key(usize::from(code));
                                }
                            }
                        }
                        CGEventType::LeftMouseDown
                        | CGEventType::RightMouseDown
                        | CGEventType::OtherMouseDown => state.click(),
                        CGEventType::MouseMoved
                        | CGEventType::LeftMouseDragged
                        | CGEventType::RightMouseDragged
                        | CGEventType::OtherMouseDragged => state.track_pointer(),
                        CGEventType::ScrollWheel => state.activity(),
                        _ => {}
                    }
                }
                None
            },
        ) else {
            return false;
        };
        let Ok(source) = tap.mach_port.create_runloop_source(0) else {
            return false;
        };
        // Installed and removed by InputMonitor on the main AppKit run loop.
        unsafe { CFRunLoop::get_current().add_source(&source, kCFRunLoopCommonModes) };
        tap.enable();
        *self.input.borrow_mut() = Some(InputMonitor { tap, source });
        keyboard_allowed
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Rc<State>]
    struct MenuActions;

    impl MenuActions {
        #[unsafe(method(togglePet:))]
        fn toggle_pet(&self, sender: &NSMenuItem) {
            let window = &self.ivars().window;
            if window.isVisible() {
                window.orderOut(None);
                self.ivars().last_pointer_move.set(None);
                self.ivars().gaze.set(Pose::Idle);
                self.ivars().rest();
                sender.setTitle(ns_string!("显示桌宠"));
            } else {
                window.orderFrontRegardless();
                self.ivars().activity();
                self.ivars().show_resting_pose();
                sender.setTitle(ns_string!("隐藏桌宠"));
            }
        }

        #[unsafe(method(togglePassthrough:))]
        fn toggle_passthrough(&self, sender: &NSMenuItem) {
            let window = &self.ivars().window;
            let enabled = !window.ignoresMouseEvents();
            window.setIgnoresMouseEvents(enabled);
            sender.setState(isize::from(enabled));
        }

        #[unsafe(method(enableKeyboard:))]
        fn enable_keyboard(&self, sender: &NSMenuItem) {
            // macOS shows its own Input Monitoring permission dialog when applicable.
            unsafe { CGRequestListenEventAccess() };
            let enabled = self.ivars().connect_input();
            sender.setState(isize::from(enabled));
        }

        #[unsafe(method(selectSkin:))]
        fn select_skin(&self, sender: &NSMenuItem) {
            let state = self.ivars();
            let Some(skin) = state.skins.borrow().get(sender.tag() as usize).cloned() else { return };
            let id = skin.id.clone();
            if let Err(error) = state.scene.set_skin(skin) {
                state.notify(Notice { title: "无法切换皮肤".into(), message: error.into() });
                return;
            }
            if skin::save_selection(&id).is_err() {
                state.notify(Notice { title: "皮肤已切换".into(), message: "本次选择无法保存到磁盘。".into() });
            }
            self.populate_skin_menu();
        }

        #[unsafe(method(reloadSkins:))]
        fn reload_skins(&self, _sender: &NSMenuItem) {
            *self.ivars().skins.borrow_mut() = skin::available();
            self.populate_skin_menu();
        }

        #[unsafe(method(openSkinFolder:))]
        fn open_skin_folder(&self, _sender: &NSMenuItem) {
            if let Ok(path) = skin::skin_directory() {
                NSWorkspace::sharedWorkspace().openURL(&NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy())));
            }
        }

        #[unsafe(method(quitPet:))]
        fn quit_pet(&self, _sender: &NSMenuItem) {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }
    }
);

impl MenuActions {
    fn populate_skin_menu(&self) {
        let state = self.ivars();
        let menu = &state.skins_menu;
        menu.removeAllItems();
        let active = state.scene.skin_id();
        for (index, skin) in state.skins.borrow().iter().enumerate() {
            let item = add_menu_item(
                menu,
                self,
                &NSString::from_str(&skin.name),
                sel!(selectSkin:),
                state.mtm,
            );
            item.setTag(index as isize);
            item.setState(isize::from(active == skin.id));
        }
        menu.addItem(&NSMenuItem::separatorItem(state.mtm));
        add_menu_item(
            menu,
            self,
            ns_string!("打开皮肤文件夹"),
            sel!(openSkinFolder:),
            state.mtm,
        );
        add_menu_item(
            menu,
            self,
            ns_string!("重新扫描皮肤"),
            sel!(reloadSkins:),
            state.mtm,
        );
    }
}

pub(crate) fn run(smoke: bool) -> Result<(), &'static str> {
    let mtm = MainThreadMarker::new().ok_or("AppKit requires the main thread")?;
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let skins = skin::available();
    let selected_id = skin::selected_id();
    let default = &skins[0];
    let selected = skins
        .iter()
        .find(|skin| Some(&skin.id) == selected_id.as_ref())
        .unwrap_or(default);
    let scene = Scene::new(mtm, selected.clone()).or_else(|_| Scene::new(mtm, default.clone()))?;
    let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, HEIGHT));
    // The borderless window is owned here for the lifetime of the application.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            bounds,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(ns_string!("maomao-cat"));
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(false);
    window.setLevel(NSFloatingWindowLevel);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    window.setMovableByWindowBackground(true);
    if let Some(screen) = NSScreen::mainScreen(mtm) {
        let visible = screen.visibleFrame();
        window.setFrameOrigin(NSPoint::new(
            visible.origin.x + visible.size.width - WIDTH - 24.0,
            visible.origin.y + 24.0,
        ));
    }

    window.setContentView(Some(&scene.root));

    let state = Rc::new_cyclic(|weak: &Weak<State>| {
        let resting = weak.clone();
        let rest = parked_timer(move || {
            if let Some(state) = resting.upgrade() {
                state.rest();
            }
        });
        let looking = weak.clone();
        let pointer = parked_timer(move || {
            if let Some(state) = looking.upgrade() {
                state.pointer_tick();
            }
        });
        let inactive = weak.clone();
        let idle_timer = parked_timer(move || {
            if let Some(state) = inactive.upgrade() {
                state.check_idle();
            }
        });
        let notified = weak.clone();
        let notice_timer = parked_timer(move || {
            if let Some(state) = notified.upgrade()
                && let Some(bubble) = state.bubble.borrow().as_ref()
            {
                bubble.hide();
            }
        });
        State {
            window,
            scene,
            skins: RefCell::new(skins),
            skins_menu: NSMenu::new(mtm),
            bubble: RefCell::new(None),
            notice_timer,
            mtm,
            keys: keyboard(),
            visible_key: Cell::new(None),
            gesture: Cell::new(None),
            gaze: Cell::new(Pose::Idle),
            rest,
            pointer,
            pointer_pending: Cell::new(false),
            last_pointer_move: Cell::new(None),
            idle_timer,
            last_activity: Cell::new(Instant::now()),
            lying_down: Cell::new(false),
            input: RefCell::new(None),
        }
    });

    let menu_target = MenuActions::alloc(mtm).set_ivars(state.clone());
    // The superclass initializer is called once on the allocated custom object.
    let menu_target: Retained<MenuActions> = unsafe { msg_send![super(menu_target), init] };
    let menu = NSMenu::new(mtm);
    let skin_item = NSMenuItem::new(mtm);
    skin_item.setTitle(ns_string!("换肤"));
    skin_item.setSubmenu(Some(&state.skins_menu));
    menu_target.populate_skin_menu();
    menu.addItem(&skin_item);

    let toggle = add_menu_item(
        &menu,
        &menu_target,
        ns_string!("隐藏桌宠"),
        sel!(togglePet:),
        mtm,
    );
    let passthrough = add_menu_item(
        &menu,
        &menu_target,
        ns_string!("鼠标穿透"),
        sel!(togglePassthrough:),
        mtm,
    );
    let keyboard = add_menu_item(
        &menu,
        &menu_target,
        ns_string!("启用全局打字动画"),
        sel!(enableKeyboard:),
        mtm,
    );
    let quit = add_menu_item(
        &menu,
        &menu_target,
        ns_string!("退出 maomao-cat"),
        sel!(quitPet:),
        mtm,
    );
    let status = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = status.button(mtm) {
        button.setTitle(ns_string!("🐈"));
    }
    status.setMenu(Some(&menu));

    let keyboard_ready = state.connect_input();
    keyboard.setState(isize::from(keyboard_ready));
    eprintln!(
        "maomao-cat input: mouse={}, keyboard={}",
        state.input.borrow().is_some(),
        keyboard_ready
    );

    state.window.orderFrontRegardless();
    state.check_idle();
    MAIN_STATE.with(|slot| *slot.borrow_mut() = Rc::downgrade(&state));
    let server = if smoke {
        None
    } else {
        match Server::start(|notice| {
            DispatchQueue::main().exec_async(move || {
                MAIN_STATE.with(|slot| {
                    if let Some(state) = slot.borrow().upgrade() {
                        state.notify(notice);
                    }
                });
            });
        }) {
            Ok(server) => Some(server),
            Err(error) => {
                eprintln!("maomao-cat local notifications: {error}");
                None
            }
        }
    };
    let smoke = smoke.then(|| schedule_smoke(Rc::downgrade(&state), mtm));
    app.run();
    state.rest.invalidate();
    state.pointer.invalidate();
    state.idle_timer.invalidate();
    state.notice_timer.invalidate();
    drop(server);
    drop((
        smoke,
        status,
        menu_target,
        toggle,
        passthrough,
        keyboard,
        quit,
    ));
    Ok(())
}

fn parked_timer(action: impl Fn() + 'static) -> Retained<NSTimer> {
    let block = RcBlock::new(move |timer: std::ptr::NonNull<NSTimer>| {
        // AppKit owns the callback argument until the end of this call.
        unsafe { timer.as_ref() }.setFireDate(&NSDate::distantFuture());
        action();
    });
    // Each timer fires only when explicitly rearmed on the main run loop.
    let timer =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(86_400.0, true, &block) };
    timer.setFireDate(&NSDate::distantFuture());
    timer
}

fn add_menu_item(
    menu: &NSMenu,
    target: &MenuActions,
    title: &NSString,
    action: objc2::runtime::Sel,
    mtm: MainThreadMarker,
) -> Retained<NSMenuItem> {
    // Each selector is defined above, and the target outlives the items.
    let item = unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            title,
            Some(action),
            ns_string!(""),
        );
        item.setTarget(Some(target));
        item
    };
    menu.addItem(&item);
    item
}

fn schedule_smoke(state: Weak<State>, mtm: MainThreadMarker) -> Retained<NSTimer> {
    let step = Cell::new(0);
    let block = RcBlock::new(move |timer: std::ptr::NonNull<NSTimer>| {
        let Some(state) = state.upgrade() else { return };
        let frame = state.window.frame();
        match step.get() {
            0 => println!("Opened the AppKit overlay"),
            1 => {
                state.show_key(0);
                assert_eq!(state.keys[0].unwrap().label, "A");
                assert_eq!(state.visible_key.get(), Some(0));
                println!("Rendered A and its keyboard highlight");
            }
            2 => {
                state.show_key(49);
                assert_eq!(state.keys[49].unwrap().label, "Space");
                assert_eq!(state.visible_key.get(), Some(49));
                println!("Rendered Space and its keyboard highlight");
            }
            3 => {
                state.click();
                println!("Rendered mouse click");
            }
            4 => {
                state.update_gaze(NSPoint::new(
                    frame.origin.x - 100.0,
                    frame.origin.y + HEIGHT - 52.0,
                ));
                assert_eq!(state.gaze.get(), Pose::LookLeft);
                println!("Rendered left gaze");
            }
            5 => {
                state.update_gaze(NSPoint::new(
                    frame.origin.x + 300.0,
                    frame.origin.y + HEIGHT + 120.0,
                ));
                assert_eq!(state.gaze.get(), Pose::UpRight);
                println!("Rendered upper-right gaze");
            }
            6 => {
                state
                    .last_pointer_move
                    .set(Some(Instant::now() - GAZE_HOLD));
                state.pointer_tick();
                assert_eq!(state.gaze.get(), Pose::Idle);
                println!("Returned to front after pointer stopped");
            }
            7 => {
                state.last_activity.set(Instant::now() - REST_AFTER_IDLE);
                state.check_idle();
                assert!(state.lying_down.get());
                println!("Lay down after inactivity");
            }
            8 => {
                state.show_key(0);
                assert!(!state.lying_down.get());
                assert_eq!(state.visible_key.get(), Some(0));
                println!("Woke up and showed a key");
            }
            9 => {
                state.last_activity.set(Instant::now() - REST_AFTER_IDLE);
                state.check_idle();
                state.track_pointer();
                assert!(!state.lying_down.get());
                println!("Woke up on mouse movement");
            }
            10 => {
                let cream = state
                    .skins
                    .borrow()
                    .iter()
                    .find(|skin| skin.id == "cream")
                    .expect("Cream is a built-in skin")
                    .clone();
                state.scene.set_skin(cream).unwrap();
                assert_eq!(state.scene.skin_id(), "cream");
                println!("Switched to the Cream skin");
            }
            11 => {
                state.notify(Notice {
                    title: "任务完成".into(),
                    message: "Agent 已构建项目，测试通过。".into(),
                });
                println!("Rendered the completion bubble");
            }
            _ => {
                assert_eq!(state.visible_key.get(), None);
                // The timer remains valid inside its callback.
                unsafe { timer.as_ref() }.invalidate();
                NSApplication::sharedApplication(mtm).terminate(None);
            }
        }
        step.set(step.get() + 1);
    });
    // AppKit invokes this block on the main run loop.
    unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.8, true, &block) }
}
