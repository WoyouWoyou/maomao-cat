mod scene;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::ptr::{null, null_mut};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicIsize, Ordering},
};
use std::time::{Duration, Instant};

use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::*,
    },
};

use crate::{
    notify::{self, Notice, Server},
    pose::Pose,
    skin,
};
use scene::{HEIGHT, Key, Scene, TOP, WIDTH};

const WINDOW_CLASS: *const u16 = windows_sys::w!("maomao-cat window");
const TRAY: u32 = WM_APP + 1;
const KEY: u32 = WM_APP + 2;
const POINTER: u32 = WM_APP + 3;
const CLICK: u32 = WM_APP + 4;
const ACTIVITY: u32 = WM_APP + 5;
const NOTICE: u32 = WM_APP + 6;
const T_GESTURE: usize = 1;
const T_GAZE: usize = 2;
const T_IDLE: usize = 3;
const T_NOTICE: usize = 4;
const CMD_VISIBLE: u32 = 10;
const CMD_PASS: u32 = 11;
const CMD_FOLDER: u32 = 12;
const CMD_RESCAN: u32 = 13;
const CMD_QUIT: u32 = 14;
const FIRST_SKIN: u32 = 100;
const IDLE: Duration = Duration::from_secs(30);
const GAZE: Duration = Duration::from_secs(2);

static HOOK_WINDOW: AtomicIsize = AtomicIsize::new(0);
static POINTER_QUEUED: AtomicBool = AtomicBool::new(false);
thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

struct App {
    hwnd: HWND,
    scene: Scene,
    skins: Vec<skin::Skin>,
    keys: [Option<Key>; 128],
    tray: NOTIFYICONDATAW,
    queue: Arc<Mutex<VecDeque<Notice>>>,
    gesture: Option<Pose>,
    gaze: Pose,
    key: Option<Key>,
    lying: bool,
    visible: bool,
    passthrough: bool,
    last_input: Instant,
    last_pointer: Option<Instant>,
    pointer_pending: bool,
    notice: Option<Notice>,
}

impl App {
    fn new(hwnd: HWND, queue: Arc<Mutex<VecDeque<Notice>>>) -> io::Result<Self> {
        let skins = skin::available();
        let selection = skin::selected_id();
        let selected = skins
            .iter()
            .find(|s| Some(&s.id) == selection.as_ref())
            .unwrap_or(&skins[0]);
        let scene = Scene::new(selected.clone()).or_else(|_| Scene::new(skins[0].clone()))?;
        let mut tray = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: unsafe { LoadIconW(null_mut(), IDI_APPLICATION) },
            ..Default::default()
        };
        for (out, unit) in tray.szTip.iter_mut().zip("maomao-cat".encode_utf16()) {
            *out = unit;
        }
        Ok(Self {
            hwnd,
            scene,
            skins,
            keys: scene::keys(),
            tray,
            queue,
            gesture: None,
            gaze: Pose::Idle,
            key: None,
            lying: false,
            visible: true,
            passthrough: false,
            last_input: Instant::now(),
            last_pointer: None,
            pointer_pending: false,
            notice: None,
        })
    }

    fn redraw(&mut self) -> io::Result<()> {
        if !self.visible && self.notice.is_none() {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            return Ok(());
        }
        let pose = self
            .gesture
            .unwrap_or(if self.lying { Pose::Resting } else { self.gaze });
        self.scene.render(pose, self.key, self.notice.as_ref());
        let mut point = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut point) };
        self.scene.present(
            self.hwnd,
            point.left,
            point.top,
            self.key,
            self.notice.as_ref(),
        )?;
        unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        Ok(())
    }

    fn timer(&self, id: usize, duration: Duration) {
        unsafe {
            SetTimer(
                self.hwnd,
                id,
                duration.as_millis().clamp(10, u32::MAX as u128) as u32,
                None,
            )
        };
    }

    fn activity(&mut self) {
        self.last_input = Instant::now();
        if std::mem::replace(&mut self.lying, false) {
            self.timer(T_IDLE, IDLE);
            let _ = self.redraw();
        }
    }

    fn gesture(&mut self, pose: Pose, delay: u64) {
        self.gesture = Some(pose);
        self.timer(T_GESTURE, Duration::from_millis(delay));
        let _ = self.redraw();
    }

    fn pointer_changed(&mut self) {
        self.activity();
        self.last_pointer = Some(Instant::now());
        if !self.pointer_pending {
            self.pointer_pending = true;
            self.timer(T_GAZE, Duration::from_millis(33));
        }
    }

    fn timer_fired(&mut self, id: usize) {
        unsafe { KillTimer(self.hwnd, id) };
        match id {
            T_IDLE => {
                let remaining = IDLE.saturating_sub(self.last_input.elapsed());
                if remaining.is_zero() {
                    self.lying = true;
                    self.gaze = Pose::Idle;
                    let _ = self.redraw();
                } else {
                    self.timer(T_IDLE, remaining);
                }
            }
            T_GAZE => {
                self.pointer_pending = false;
                let Some(start) = self.last_pointer else {
                    return;
                };
                let remaining = GAZE.saturating_sub(start.elapsed());
                let next = if remaining.is_zero() {
                    self.last_pointer = None;
                    Pose::Idle
                } else {
                    let mut pointer = POINT::default();
                    let mut bounds = RECT::default();
                    unsafe {
                        GetCursorPos(&mut pointer);
                        GetWindowRect(self.hwnd, &mut bounds);
                    }
                    self.timer(T_GAZE, remaining);
                    Pose::gaze(
                        (pointer.x - bounds.left - 93) as f64,
                        (bounds.top + TOP + 52 - pointer.y) as f64,
                    )
                };
                if self.gaze != next {
                    self.gaze = next;
                    if self.gesture.is_none() {
                        let _ = self.redraw();
                    }
                }
            }
            T_GESTURE => {
                self.gesture = None;
                self.key = None;
                let _ = self.redraw();
            }
            T_NOTICE => {
                self.notice = None;
                let _ = self.redraw();
            }
            _ => {}
        }
    }

    fn notice_received(&mut self) {
        let next = match self.queue.lock() {
            Ok(mut q) => q.pop_front(),
            Err(_) => None,
        };
        if let Some(notice) = next {
            self.activity();
            self.key = None;
            self.notice = Some(notice);
            self.timer(T_NOTICE, Duration::from_secs(8));
            self.gesture(Pose::Right, 550);
        }
    }

    fn tray_menu(&mut self) {
        unsafe {
            let menu = CreatePopupMenu();
            let skins = CreatePopupMenu();
            if menu.is_null() || skins.is_null() {
                if !menu.is_null() {
                    DestroyMenu(menu);
                }
                if !skins.is_null() {
                    DestroyMenu(skins);
                }
                return;
            }
            for (index, skin) in self.skins.iter().enumerate() {
                menu_item(
                    skins,
                    FIRST_SKIN + index as u32,
                    &skin.name,
                    self.scene.skin_id() == skin.id,
                );
            }
            AppendMenuW(menu, MF_POPUP, skins as usize, windows_sys::w!("换肤"));
            menu_item(
                menu,
                CMD_VISIBLE,
                if self.visible {
                    "隐藏桌宠"
                } else {
                    "显示桌宠"
                },
                false,
            );
            menu_item(menu, CMD_PASS, "鼠标穿透", self.passthrough);
            menu_item(menu, CMD_FOLDER, "打开皮肤文件夹", false);
            menu_item(menu, CMD_RESCAN, "重新扫描皮肤", false);
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            menu_item(menu, CMD_QUIT, "退出", false);

            let mut cursor = POINT::default();
            GetCursorPos(&mut cursor);
            SetForegroundWindow(self.hwnd);
            let id = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                cursor.x,
                cursor.y,
                0,
                self.hwnd,
                null(),
            );
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            match id as u32 {
                CMD_QUIT => {
                    PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
                }
                CMD_VISIBLE => {
                    self.visible = !self.visible;
                    let _ = self.redraw();
                }
                CMD_PASS => {
                    self.passthrough = !self.passthrough;
                    let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
                    let bit = WS_EX_TRANSPARENT as isize;
                    SetWindowLongPtrW(
                        self.hwnd,
                        GWL_EXSTYLE,
                        if self.passthrough {
                            style | bit
                        } else {
                            style & !bit
                        },
                    );
                }
                CMD_FOLDER => {
                    if let Ok(path) = skin::skin_directory() {
                        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
                    }
                }
                CMD_RESCAN => self.skins = skin::available(),
                n if n >= FIRST_SKIN => {
                    if let Some(skin) = self.skins.get((n - FIRST_SKIN) as usize).cloned()
                        && self.scene.set_skin(skin).is_ok()
                    {
                        let _ = skin::save_selection(self.scene.skin_id());
                        let _ = self.redraw();
                    }
                }
                _ => {}
            }
        }
    }
}

unsafe fn menu_item(menu: HMENU, id: u32, label: &str, checked: bool) {
    let text: Vec<u16> = label.encode_utf16().chain([0]).collect();
    unsafe {
        AppendMenuW(
            menu,
            MF_STRING | if checked { MF_CHECKED } else { 0 },
            id as usize,
            text.as_ptr(),
        );
    }
}

fn secure_edit_has_focus() -> bool {
    unsafe {
        let mut focused = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(0, &mut focused) == 0 || focused.hwndFocus.is_null() {
            return false;
        }
        let mut class = [0u16; 64];
        let size = GetClassNameW(focused.hwndFocus, class.as_mut_ptr(), class.len() as i32).max(0)
            as usize;
        String::from_utf16_lossy(&class[..size]).eq_ignore_ascii_case("Edit")
            && GetWindowLongPtrW(focused.hwndFocus, GWL_STYLE) & ES_PASSWORD as isize != 0
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        return HTCAPTION as LRESULT;
    }
    if msg == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    if msg == WM_DESTROY {
        APP.with(|slot| {
            if let Ok(state) = slot.try_borrow()
                && let Some(app) = state.as_ref()
            {
                unsafe { Shell_NotifyIconW(NIM_DELETE, &app.tray) };
            }
        });
        unsafe { PostQuitMessage(0) };
        return 0;
    }
    let handled = APP.with(|slot| {
        let Ok(mut current) = slot.try_borrow_mut() else {
            return false;
        };
        let Some(app) = current.as_mut() else {
            return false;
        };
        match msg {
            KEY => {
                app.activity();
                if secure_edit_has_focus() {
                    app.key = None;
                    app.gesture = None;
                    let _ = app.redraw();
                    return true;
                }
                if let Some(key) = scene::vk_to_key(w as u32).and_then(|i| app.keys[i]) {
                    app.key = Some(key);
                    let pose = if key.rect.is_some_and(|r| r[0] < 105) {
                        Pose::Left
                    } else {
                        Pose::Right
                    };
                    app.gesture(pose, 380);
                }
            }
            POINTER => {
                POINTER_QUEUED.store(false, Ordering::Relaxed);
                app.pointer_changed();
            }
            CLICK => {
                app.activity();
                app.key = None;
                app.gesture(Pose::Mouse, 150);
            }
            ACTIVITY => app.activity(),
            NOTICE => app.notice_received(),
            WM_TIMER => app.timer_fired(w),
            TRAY if l as u32 == WM_RBUTTONUP || l as u32 == WM_LBUTTONUP => app.tray_menu(),
            _ => return false,
        }
        true
    });
    if handled {
        0
    } else {
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }
}

unsafe extern "system" fn keyboard_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && matches!(w as u32, WM_KEYDOWN | WM_SYSKEYDOWN) && l != 0 {
        let hwnd = HOOK_WINDOW.load(Ordering::Relaxed) as HWND;
        if !hwnd.is_null() {
            let key = unsafe { &*(l as *const KBDLLHOOKSTRUCT) };
            // The callback passes only a physical key identifier to the UI thread.
            unsafe {
                PostMessageW(hwnd, KEY, key.vkCode as usize, 0);
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, w, l) }
}

unsafe extern "system" fn mouse_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let hwnd = HOOK_WINDOW.load(Ordering::Relaxed) as HWND;
        if !hwnd.is_null() {
            match w as u32 {
                WM_MOUSEMOVE => {
                    if !POINTER_QUEUED.swap(true, Ordering::Relaxed)
                        && unsafe { PostMessageW(hwnd, POINTER, 0, 0) } == 0
                    {
                        POINTER_QUEUED.store(false, Ordering::Relaxed);
                    }
                }
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => unsafe {
                    PostMessageW(hwnd, CLICK, 0, 0);
                },
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => unsafe {
                    PostMessageW(hwnd, ACTIVITY, 0, 0);
                },
                _ => {}
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, w, l) }
}

fn window(instance: HINSTANCE) -> io::Result<HWND> {
    unsafe {
        let class = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(window_proc),
            lpszClassName: WINDOW_CLASS,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            WINDOW_CLASS,
            windows_sys::w!("maomao-cat"),
            WS_POPUP,
            0,
            0,
            WIDTH,
            HEIGHT,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (x, y) = if GetMonitorInfoW(monitor, &mut info) != 0 {
            (
                info.rcWork.right - WIDTH - 24,
                info.rcWork.bottom - HEIGHT - 24,
            )
        } else {
            (48, 48)
        };
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, WIDTH, HEIGHT, SWP_NOACTIVATE);
        Ok(hwnd)
    }
}

pub(crate) fn run(smoke: bool) -> io::Result<()> {
    let instance = unsafe { GetModuleHandleW(null()) };
    let hwnd = window(instance)?;
    let queue: Arc<Mutex<VecDeque<Notice>>> = Arc::new(Mutex::new(VecDeque::new()));
    let mut app = App::new(hwnd, queue.clone())?;
    app.redraw()?;

    if smoke {
        let feifei = app
            .skins
            .first()
            .filter(|skin| skin.name == "肥肥" && skin.id == "ember")
            .ok_or_else(|| io::Error::other("the default Feifei skin is missing"))?;
        app.scene.set_skin(feifei.clone())?;
        app.redraw()?;
        println!("Loaded the built-in Feifei skin");
        let (feed, check) = std::sync::mpsc::sync_channel(1);
        let _server = Server::start(move |notice| {
            let _ = feed.try_send(notice);
        })?;
        notify::send(Notice {
            title: "Release smoke".into(),
            message: "The local pipe is working.".into(),
        })?;
        let notice = check
            .recv_timeout(Duration::from_secs(2))
            .map_err(io::Error::other)?;
        if let Ok(mut q) = queue.lock() {
            q.push_back(notice);
        }
        app.notice_received();
        app.redraw()?;
        if app
            .notice
            .as_ref()
            .is_none_or(|n| n.title != "Release smoke")
        {
            return Err(io::Error::other("the notification was not rendered"));
        }
        app.gaze = Pose::LookLeft;
        app.key = app.keys[0];
        app.redraw()?;
        let cream = app
            .skins
            .iter()
            .find(|skin| skin.id == "cream")
            .ok_or_else(|| io::Error::other("the built-in Cream skin is missing"))?;
        app.scene.set_skin(cream.clone())?;
        app.gesture = None;
        app.lying = true;
        app.key = None;
        app.notice = None;
        app.redraw()?;
        unsafe { DestroyWindow(hwnd) };
        println!(
            "Windows smoke passed: transparent overlay, key badge, skins and local notification."
        );
        return Ok(());
    }

    unsafe {
        Shell_NotifyIconW(NIM_ADD, &app.tray);
    }
    app.timer(T_IDLE, IDLE);
    APP.with(|slot| *slot.borrow_mut() = Some(app));
    HOOK_WINDOW.store(hwnd as isize, Ordering::Relaxed);

    let weak_handle = hwnd as isize;
    let _server = Server::start(move |notice| {
        if let Ok(mut pending) = queue.lock() {
            if pending.len() == 8 {
                pending.pop_front();
            }
            pending.push_back(notice);
            unsafe {
                PostMessageW(weak_handle as HWND, NOTICE, 0, 0);
            }
        }
    })
    .map_err(|err| eprintln!("maomao-cat local notifications: {err}"))
    .ok();

    unsafe {
        let keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), instance, 0);
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), instance, 0);
        let mut event = MSG::default();
        loop {
            let outcome = GetMessageW(&mut event, null_mut(), 0, 0);
            if outcome <= 0 {
                break;
            }
            TranslateMessage(&event);
            DispatchMessageW(&event);
        }
        HOOK_WINDOW.store(0, Ordering::Relaxed);
        if !keyboard.is_null() {
            UnhookWindowsHookEx(keyboard);
        }
        if !mouse.is_null() {
            UnhookWindowsHookEx(mouse);
        }
    }
    APP.with(|slot| slot.borrow_mut().take());
    Ok(())
}

pub(crate) fn attach_cli_console() {
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE},
    };
    unsafe {
        let output = GetStdHandle(STD_OUTPUT_HANDLE);
        if output.is_null() || output == INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}
