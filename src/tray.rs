//! 系统托盘图标。
//!
//! 左键单击：显示 / 隐藏主窗口
//! 右键单击：弹出菜单（退出）
//!
//! 实现放在独立线程 + 自己的消息循环里，与 eframe 的事件循环解耦，
//! 这样不需要给 winit 增加任何依赖或钩子。

#![allow(non_snake_case)]

type Hwnd = isize;

use std::sync::atomic::AtomicBool;

/// 托盘自己的隐藏窗口用另一个名字，避免按标题查找主窗口时误命中托盘窗口
const TRAY_WINDOW_NAME: &str = "WebDavMountTray";

/// 托盘菜单点了「退出」：主窗口的 × 只收进托盘，真正退出要认这个标记
static QUIT_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn quit_requested() -> bool {
    QUIT_REQUESTED.load(std::sync::atomic::Ordering::SeqCst)
}

/// 托盘菜单点了「关于」：界面线程下一帧读这个标记，弹出关于窗口
static ABOUT_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn about_requested() -> bool {
    ABOUT_REQUESTED.swap(false, std::sync::atomic::Ordering::SeqCst)
}

/// 请求退出程序（托盘菜单「退出」和主窗口右键共用）：
/// 先置退出标记，主窗口收到 WM_CLOSE 才会真的关闭而不是收进托盘，
/// 走的是正常流程，能卸载挂载、保存配置。
pub fn request_quit() {
    QUIT_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
    let main = main_window();
    if main != 0 {
        unsafe { PostMessageW(main, WM_CLOSE, 0, 0) };
    }
    // 兜底：界面线程要是正卡在网络等待里，收不到 WM_CLOSE，
    // 5 秒后自己结束进程，保证「退出」任何时候都退得掉
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(5));
        unsafe {
            TerminateProcess(GetCurrentProcess(), 0);
        }
    });
}

const WM_APP: u32 = 0x8000;
const WM_TRAY: u32 = WM_APP + 1;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;

const NIF_MESSAGE: u32 = 0x0001;
const NIF_ICON: u32 = 0x0002;
const NIF_TIP: u32 = 0x0004;
const NIM_ADD: u32 = 0x0000;
const NIM_MODIFY: u32 = 0x0001;
const NIM_DELETE: u32 = 0x0002;
const NIM_SETVERSION: u32 = 0x0004;
/// NOTIFYICON_VERSION_4，Windows 7 以后的行为
const NOTIFYICON_VERSION_4: u32 = 4;

const MF_STRING: u32 = 0x0000;
/// 自绘菜单项：只有自绘才能自定义字号与行高
const MF_OWNERDRAW: u32 = 0x0100;
const WM_MEASUREITEM: u32 = 0x002C;
const WM_DRAWITEM: u32 = 0x002B;
const ODT_MENU: u32 = 1;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RETURNCMD: u32 = 0x0100;
const TPM_NONOTIFY: u32 = 0x0080;
/// 菜单底边对齐指定 y 坐标，配合工作区底边保证菜单紧贴任务栏上沿
const TPM_BOTTOMALIGN: u32 = 0x0020;
const TPM_TOPALIGN: u32 = 0x0000;

const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;

#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: Option<extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: isize,
    h_icon: isize,
    h_cursor: isize,
    hbr_background: isize,
    menu_name: *const u16,
    class_name: *const u16,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    hwnd: Hwnd,
    uid: u32,
    uflags: u32,
    callback_message: u32,
    hicon: isize,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    timeout_or_version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid_item: [u8; 16],
    balloon_icon: isize,
}

/// 菜单自绘数据：行高 48、字号 20（比系统默认略大，看着正常不显小）
const MENU_ITEM_H: u32 = 40;
const MENU_ITEM_W: u32 = 104;
const MENU_FONT_H: i32 = 22;

#[repr(C)]
struct MeasureItemStruct {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_width: u32,
    item_height: u32,
    item_data: usize,
}

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: Rect,
    rc_work: Rect,
    flags: u32,
}

/// MONITOR_DEFAULTTONEAREST
const MONITOR_DEFAULTTONEAREST: u32 = 2;
/// GWL_STYLE
const GWL_STYLE: i32 = -16;
const WS_VISIBLE: i32 = 0x1000_0000u32 as i32;

#[repr(C)]
struct DrawItemStruct {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    hwnd_item: Hwnd,
    hdc: isize,
    rc_item: Rect,
    item_data: usize,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const WndClassW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Hwnd,
        menu: isize,
        instance: isize,
        param: *mut core::ffi::c_void,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
    fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn LoadIconW(instance: isize, name: *const u16) -> isize;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn FindWindowW(class_name: *const u16, window_name: *const u16) -> Hwnd;
    fn EnumWindows(
        callback: Option<extern "system" fn(Hwnd, isize) -> i32>,
        param: isize,
    ) -> i32;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
    fn GetWindowTextW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
    fn GetWindowLongW(hwnd: Hwnd, index: i32) -> i32;
    fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
    fn MonitorFromPoint(pt: Point, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
    fn CreatePopupMenu() -> isize;
    fn AppendMenuW(menu: isize, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(
        menu: isize,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: Hwnd,
        rect: *const core::ffi::c_void,
    ) -> i32;
    fn DestroyMenu(menu: isize) -> i32;
    fn GetCursorPos(pt: *mut Point) -> i32;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn MessageBoxW(hwnd: Hwnd, text: *const u16, caption: *const u16, flags: u32) -> i32;
    fn SetBkMode(hdc: isize, mode: i32) -> i32;
    fn FillRect(hdc: isize, rect: *const Rect, brush: isize) -> i32;
    fn DrawTextW(hdc: isize, text: *const u16, len: i32, rect: *mut Rect, format: u32) -> i32;
    fn SelectObject(hdc: isize, obj: isize) -> isize;
    fn SetTextColor(hdc: isize, color: u32) -> u32;
    fn GetSysColorBrush(index: i32) -> isize;
    /// 自绘菜单高亮用的纯色刷子（颜色值，不是系统色号）
    fn CreateSolidBrush(color: u32) -> isize;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        char_set: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face: *const u16,
    ) -> isize;
    fn DeleteObject(obj: isize) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(op: u32, data: *const NotifyIconDataW) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetCurrentProcess() -> isize;
    fn GetCurrentProcessId() -> u32;
    fn TerminateProcess(process: isize, code: u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// 托盘出了问题时留个痕迹，方便排查（写到安装目录下的 tray.log）
pub fn log(msg: &str) {
    use std::io::Write;
    let dir = crate::config::install_root();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("tray.log"))
    {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{}] {}", stamp, msg);
    }
}

/// 找到本进程的主窗口。
/// FindWindowW 对中文标题经常返回 0（编码/标题对不上），
/// 所以再按「属于本进程 + 标题与主窗口完全一致」枚举一遍兜底。
/// 注意不能要求窗口可见：窗口收在托盘里时也要能找回来。
fn main_window() -> Hwnd {
    let title = wide(&crate::main_window_title());
    let found = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
    if found != 0 {
        return found;
    }
    unsafe { find_own_window() }
}

extern "system" fn enum_own_window(hwnd: Hwnd, param: isize) -> i32 {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != GetCurrentProcessId() as u32 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = [0u16; 160];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n <= 0 {
            return 1;
        }
        // 只认标题与主窗口完全一致的那个，排除输入法、托盘之类的杂窗口
        if String::from_utf16_lossy(&buf[..n as usize]) != crate::main_window_title() {
            return 1;
        }
        *(param as *mut Hwnd) = hwnd;
        return 0; // 找到就停
    }
}

unsafe fn find_own_window() -> Hwnd {
    let mut out: Hwnd = 0;
    EnumWindows(Some(enum_own_window), &mut out as *mut Hwnd as isize);
    out
}

/// 主窗口此刻是否真的显示在桌面上（看门狗用它排除「收在托盘里不重绘」的情况）
pub fn main_window_visible() -> bool {
    let hwnd = main_window();
    hwnd != 0 && unsafe { IsWindowVisible(hwnd) != 0 }
}

/// 隐藏主窗口。egui 的 Visible(false) 在部分情况下不生效，
/// 这里直接用 Win32 兜一层，保证点 × 一定收得进托盘。
pub fn hide_main_window() {
    let hwnd = main_window();
    if hwnd != 0 {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn toggle_main_window() {
    let hwnd = main_window();
    if hwnd == 0 {
        return;
    }
    unsafe {
        if IsWindowVisible(hwnd) != 0 {
            ShowWindow(hwnd, SW_HIDE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
            // 窗口藏起来期间界面不重绘，唤回时强制刷一帧，避免白屏/花屏
            InvalidateRect(hwnd, std::ptr::null(), 1);
            SetForegroundWindow(hwnd);
        }
    }
}

fn show_menu(tray_hwnd: Hwnd) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu == 0 {
            return;
        }
        let exit_text = wide("退出");
        let about_text = wide("关于");
        // 自绘：系统默认菜单字号/行高太小，这里放大一倍
        AppendMenuW(menu, MF_STRING | MF_OWNERDRAW, 2, about_text.as_ptr());
        AppendMenuW(menu, MF_STRING | MF_OWNERDRAW, 1, exit_text.as_ptr());

        let mut pt = Point { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // 必须先置前台，否则点击菜单外部时菜单不会消失
        SetForegroundWindow(tray_hwnd);

        // 菜单底边直接贴住任务栏上沿：用 BOTTOMALIGN + 工作区底边作为基准，
        // 菜单有多高都不用猜（自绘菜单带边框，高度不等于行高）。
        // 之前是「鼠标位置 - 行高 - 8」，鼠标在任务栏里，结果整块菜单悬在半空。
        let mut anchor_y = pt.y;
        let monitor = MonitorFromPoint(Point { x: pt.x, y: pt.y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rc_work: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            flags: 0,
        };
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            anchor_y = info.rc_work.bottom - 1;
        }

        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN,
            pt.x,
            anchor_y,
            0,
            tray_hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);

        if cmd == 1 {
            request_quit();
            PostMessageW(tray_hwnd, WM_CLOSE, 0, 0);
        } else if cmd == 2 {
            // 先亮出主窗口，关于窗口挂它上面；界面线程下一次重绘时读标记
            ABOUT_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
            let main = main_window();
            if main != 0 {
                ShowWindow(main, SW_SHOW);
                SetForegroundWindow(main);
                InvalidateRect(main, std::ptr::null(), 1);
            }
        }
    }
}

/// 自绘菜单项：行高/宽度是系统默认的两倍
fn on_measure_item(lparam: isize) -> isize {
    unsafe {
        let mi = &mut *(lparam as *mut MeasureItemStruct);
        if mi.ctl_type == ODT_MENU {
            mi.item_width = MENU_ITEM_W;
            mi.item_height = MENU_ITEM_H;
        }
    }
    1
}

/// 自绘菜单项：正常字号 + 水平居中
fn on_draw_item(lparam: isize) -> isize {
    unsafe {
        let di = &*(lparam as *const DrawItemStruct);
        if di.ctl_type != ODT_MENU {
            return 0;
        }
        const ODS_SELECTED: u32 = 0x0001;
        // 选中项用程序主题蓝 #2B6CF6（COLORREF 是 0x00BBGGRR），
        // 不再用系统的 COLOR_MENUHILIGHT，那样跟界面其它蓝色对不上
        let selected = di.item_state & ODS_SELECTED != 0;
        let brush = if selected {
            CreateSolidBrush(0x00F6_6C_2B)
        } else {
            // COLOR_MENU=4
            GetSysColorBrush(4)
        };
        FillRect(di.hdc, &di.rc_item as *const Rect as *mut Rect, brush);
        if selected {
            DeleteObject(brush);
        }
        // 白色/黑色文字（COLOR_MENUTEXT=7）
        SetTextColor(di.hdc, if selected { 0x00FF_FFFF } else { 0x0000_0000 });
        SetBkMode(di.hdc, 1); // TRANSPARENT
        let face = wide("Microsoft YaHei UI");
        let font = CreateFontW(
            MENU_FONT_H, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr(),
        );
        let old = if font != 0 { SelectObject(di.hdc, font) } else { 0 };
        let text = wide(if di.item_id == 2 { "关于" } else { "退出" });
        // 整行都给文字，配合 DT_CENTER 水平居中
        let mut rc = Rect {
            left: di.rc_item.left,
            top: di.rc_item.top,
            right: di.rc_item.right,
            bottom: di.rc_item.bottom,
        };
        // DT_CENTER | DT_SINGLELINE | DT_VCENTER
        DrawTextW(di.hdc, text.as_ptr(), -1, &mut rc, 0x0001 | 0x0020 | 0x0004);
        if font != 0 {
            SelectObject(di.hdc, old);
            DeleteObject(font);
        }
    }
    1
}

extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
    match msg {
        WM_MEASUREITEM => on_measure_item(lparam),
        WM_DRAWITEM => on_draw_item(lparam),
        WM_TRAY => {
            let event = (lparam as u32) & 0xFFFF;
            if event == WM_LBUTTONUP {
                toggle_main_window();
            } else if event == WM_RBUTTONUP {
                show_menu(hwnd);
            }
            0
        }
        WM_CLOSE => {
            unsafe { PostQuitMessage(0) };
            0
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            0
        }
        msg if msg != 0 && msg == unsafe { TASKBAR_CREATED } => {
            // 资源管理器重启（explorer 崩溃或被结束）后图标会消失，这里自动补回来
            log("收到 TaskbarCreated，重建托盘图标");
            add_icon(hwnd);
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// 启动托盘线程。失败时静默返回，不影响主程序运行。
pub fn spawn() {
    std::thread::spawn(|| unsafe {
        run();
    });
}

unsafe fn run() {
    let instance = GetModuleHandleW(std::ptr::null());
    let class_name = wide("WebDavMountTrayWnd");

    let class = WndClassW {
        style: 0,
        lpfn_wnd_proc: Some(wnd_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: instance,
        h_icon: 0,
        h_cursor: 0,
        hbr_background: 0,
        menu_name: std::ptr::null(),
        class_name: class_name.as_ptr(),
    };
    if RegisterClassW(&class) == 0 {
        log("RegisterClassW 失败");
        return;
    }

    let window_name = wide(TRAY_WINDOW_NAME);
    let hwnd = CreateWindowExW(
        0,
        class_name.as_ptr(),
        window_name.as_ptr(),
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        instance,
        std::ptr::null_mut(),
    );
    if hwnd == 0 {
        log("CreateWindowExW 失败");
        return;
    }

    // 图标直接取 exe 内嵌资源（app.rc 里 ID 为 1）
    let icon = LoadIconW(instance, 1 as *const u16);
    if icon == 0 {
        log("LoadIconW 取不到图标资源");
    }
    TRAY_HICON = icon;
    TASKBAR_CREATED = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());

    // 开机自启时资源管理器可能还没准备好，加不上就等一会儿重试
    let mut ok = false;
    for _ in 0..20 {
        if add_icon(hwnd) {
            ok = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    if !ok {
        log("Shell_NotifyIconW(NIM_ADD) 连续失败，托盘图标未创建");
        return;
    }
    log("托盘图标已创建");

    // 消息循环
    let mut msg: Msg = std::mem::zeroed();
    while GetMessageW(&mut msg, 0, 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    let nid = build_nid(hwnd);
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

/// 托盘图标是否真的加上了：加不上的话点 × 就不能只收进托盘，否则窗口一去不回
static ICON_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn icon_ok() -> bool {
    ICON_OK.load(std::sync::atomic::Ordering::SeqCst)
}

/// 保存图标句柄和 TaskbarCreated 消息号：资源管理器重启后要能自动补图标
static mut TRAY_HICON: isize = 0;
static mut TASKBAR_CREATED: u32 = 0;

fn build_nid(hwnd: Hwnd) -> NotifyIconDataW {
    let mut tip = [0u16; 128];
    for (i, c) in "WebDAV 挂载客户端".encode_utf16().take(127).enumerate() {
        tip[i] = c;
    }
    NotifyIconDataW {
        cb_size: std::mem::size_of::<NotifyIconDataW>() as u32,
        hwnd,
        uid: 1,
        uflags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        callback_message: WM_TRAY,
        hicon: unsafe { TRAY_HICON },
        tip,
        state: 0,
        state_mask: 0,
        info: [0u16; 256],
        timeout_or_version: NOTIFYICON_VERSION_4,
        info_title: [0u16; 64],
        info_flags: 0,
        guid_item: [0u8; 16],
        balloon_icon: 0,
    }
}

/// 添加托盘图标（先删一次，避免上次没清干净的残留 ID 冲突）
fn add_icon(hwnd: Hwnd) -> bool {
    let nid = build_nid(hwnd);
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &nid);
        if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
            return false;
        }
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
    }
    ICON_OK.store(true, std::sync::atomic::Ordering::SeqCst);
    true
}
