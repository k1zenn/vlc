use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

#[cfg(target_os = "windows")]
use winit::platform::windows::{
    Color as WinColor, CornerPreference, WindowAttributesExtWindows, WindowExtWindows,
};
#[cfg(target_os = "windows")]
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_STYLECHANGING: u32 = 0x007C;
const WM_SETICON: u32 = 0x0080;
const WM_NCCALCSIZE: u32 = 0x0083;
const WM_NCPAINT: u32 = 0x0085;
const WM_NCACTIVATE: u32 = 0x0086;
const WM_NCUAHDRAWCAPTION: u32 = 0x00AE;
const WM_NCUAHDRAWFRAME: u32 = 0x00AF;

const GWLP_WNDPROC: i32 = -4;
const GCLP_HBRBACKGROUND: i32 = -10;
const GWL_STYLE: i32 = -16;

const WS_CAPTION: u32 = 0x00C0_0000; // WS_BORDER | WS_DLGFRAME
const WS_CHILD: u32 = 0x4000_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const WS_DISABLED: u32 = 0x0800_0000;
const WS_EX_NOPARENTNOTIFY: u32 = 0x0000_0004;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

const SW_HIDE: i32 = 0;
const RGN_AND: i32 = 1;
const RGN_DIFF: i32 = 4;
const GW_HWNDNEXT: u32 = 2;
const GW_CHILD: u32 = 5;

const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;
const SWP_SHOWWINDOW: u32 = 0x0040;

const MONITOR_DEFAULTTONEAREST: u32 = 2;

const ICON_SMALL: usize = 0;
const ICON_BIG: usize = 1;
const IMAGE_ICON: u32 = 1;
const LR_SHARED: u32 = 0x8000;
const SM_CXICON: i32 = 11;
const SM_CYICON: i32 = 12;
const SM_CXSMICON: i32 = 49;
const SM_CYSMICON: i32 = 50;

const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_CAPTION_COLOR: u32 = 35;
const DWMWCP_DONOTROUND: i32 = 1;
const DWMWCP_ROUND: i32 = 2;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

static ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static VIDEO_HWND: AtomicIsize = AtomicIsize::new(0);
static ICONS_APPLIED_HWND: AtomicIsize = AtomicIsize::new(0);
static VIDEO_BLACK_BRUSH: AtomicIsize = AtomicIsize::new(0);
static DARK_BRUSH: AtomicIsize = AtomicIsize::new(0);
static LIGHT_BRUSH: AtomicIsize = AtomicIsize::new(0);
static CURRENT_IS_LIGHT: AtomicBool = AtomicBool::new(false);
static IS_FULLSCREEN: AtomicBool = AtomicBool::new(false);
pub type CutoutTuple = (i32, i32, i32, i32, i32, u8);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoGeomSnapshot {
    pub visible: bool,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub radius: i32,
    pub cutouts: Vec<CutoutTuple>,
}

pub enum AfterRenderSyncResult {
    Applied { exposed_cutouts: bool },
    NeedsDeferredGeometry,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct VideoLayoutState {
    shown: bool,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    radius: i32,
    out_clip: (i32, i32, i32, i32),
    cutouts: Vec<CutoutTuple>,
}

static LAST_VIDEO_LAYOUT: Mutex<Option<VideoLayoutState>> = Mutex::new(None);

#[cfg(target_os = "windows")]
#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: usize,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: isize,
    h_icon: isize,
    h_cursor: isize,
    hbr_background: isize,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Clone, Copy)]
struct WinPoint {
    x: i32,
    y: i32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Clone, Copy)]
struct WinRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct MinMaxInfo {
    pt_reserved: WinPoint,
    pt_max_size: WinPoint,
    pt_max_position: WinPoint,
    pt_min_track_size: WinPoint,
    pt_max_track_size: WinPoint,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct StyleStruct {
    style_old: u32,
    style_new: u32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct NccalcsizeParams {
    rgrc: [WinRect; 3],
    lppos: *const c_void,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: WinRect,
    rc_work: WinRect,
    dw_flags: u32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct PaintStruct {
    hdc: isize,
    f_erase: i32,
    rc_paint: WinRect,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lpModuleName: *const u16) -> isize;
}

#[cfg(target_os = "windows")]
#[link(name = "user32")]
unsafe extern "system" {
    fn DefWindowProcW(hWnd: isize, Msg: u32, wParam: usize, lParam: isize) -> isize;
    fn RegisterClassW(lpWndClass: *const WndClassW) -> u16;
    fn CreateWindowExW(
        dwExStyle: u32,
        lpClassName: *const u16,
        lpWindowName: *const u16,
        dwStyle: u32,
        X: i32,
        Y: i32,
        nWidth: i32,
        nHeight: i32,
        hWndParent: isize,
        hMenu: isize,
        hInstance: isize,
        lpParam: *const c_void,
    ) -> isize;
    fn ShowWindow(hWnd: isize, nCmdShow: i32) -> i32;
    fn SetWindowRgn(hWnd: isize, hRgn: isize, bRedraw: i32) -> i32;
    fn GetWindow(hWnd: isize, uCmd: u32) -> isize;
    fn GetParent(hWnd: isize) -> isize;
    fn InvalidateRect(hWnd: isize, lpRect: *const WinRect, bErase: i32) -> i32;
    fn GetWindowRect(hWnd: isize, lpRect: *mut WinRect) -> i32;
    fn GetClientRect(hWnd: isize, lpRect: *mut WinRect) -> i32;
    fn GetCursorPos(lpPoint: *mut WinPoint) -> i32;
    fn WindowFromPoint(Point: WinPoint) -> isize;
    fn IsChild(hWndParent: isize, hWnd: isize) -> i32;
    fn BeginPaint(hWnd: isize, lpPaint: *mut PaintStruct) -> isize;
    fn EndPaint(hWnd: isize, lpPaint: *const PaintStruct) -> i32;
    fn FillRect(hDC: isize, lprc: *const WinRect, hbr: isize) -> i32;
    fn GetWindowLongW(hWnd: isize, nIndex: i32) -> i32;
    fn SetWindowLongW(hWnd: isize, nIndex: i32, dwNewLong: i32) -> i32;
    fn SetWindowLongPtrW(hWnd: isize, nIndex: i32, dwNewLong: isize) -> isize;
    fn SetClassLongPtrW(hWnd: isize, nIndex: i32, dwNewLong: isize) -> usize;
    fn CallWindowProcW(
        lpPrevWndFunc: isize,
        hWnd: isize,
        Msg: u32,
        wParam: usize,
        lParam: isize,
    ) -> isize;
    fn IsZoomed(hWnd: isize) -> i32;
    fn GetSystemMetrics(nIndex: i32) -> i32;
    fn LoadImageW(
        hInst: isize,
        name: *const u16,
        img_type: u32,
        cx: i32,
        cy: i32,
        fu_load: u32,
    ) -> isize;
    fn SendMessageW(hWnd: isize, Msg: u32, wParam: usize, lParam: isize) -> isize;
    fn MonitorFromWindow(hwnd: isize, dwFlags: u32) -> isize;
    fn GetMonitorInfoW(hMonitor: isize, lpmi: *mut MonitorInfo) -> i32;
    fn SetWindowPos(
        hWnd: isize,
        hWndInsertAfter: isize,
        X: i32,
        Y: i32,
        cx: i32,
        cy: i32,
        uFlags: u32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        hkey: isize,
        lpSubKey: *const u16,
        lpValue: *const u16,
        dwFlags: u32,
        pdwType: *mut u32,
        pvData: *mut c_void,
        pcbData: *mut u32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateSolidBrush(color: u32) -> isize;
    fn CreateRectRgn(x1: i32, y1: i32, x2: i32, y2: i32) -> isize;
    fn CreateRoundRectRgn(x1: i32, y1: i32, x2: i32, y2: i32, w: i32, h: i32) -> isize;
    fn CombineRgn(hrgnDst: isize, hrgnSrc1: isize, hrgnSrc2: isize, iMode: i32) -> i32;
    fn DeleteObject(ho: isize) -> i32;
}

pub fn system_prefers_light() -> bool {
    #[cfg(target_os = "windows")]
    {
        const HKEY_CURRENT_USER: isize = -0x7FFF_FFFF; // 0x80000001
        const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
        let subkey: Vec<u16> =
            "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
                .encode_utf16()
                .collect();
        let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
        let mut data: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&raw mut data).cast(),
                &raw mut size,
            )
        };
        rc == 0 && data != 0
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: isize,
        dwAttribute: u32,
        pvAttribute: *const c_void,
        cbAttribute: u32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
unsafe fn get_monitor_info(hwnd: isize) -> Option<MonitorInfo> {
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon == 0 {
        return None;
    }
    let mut mi = MonitorInfo {
        cb_size: std::mem::size_of::<MonitorInfo>() as u32,
        rc_monitor: WinRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        rc_work: WinRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        dw_flags: 0,
    };
    if unsafe { GetMonitorInfoW(hmon, &raw mut mi) } != 0 {
        Some(mi)
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn frameless_subclass_proc(
    hwnd: isize,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let orig = ORIG_WNDPROC.load(Ordering::Acquire);
    match msg {
        WM_STYLECHANGING if wparam == (GWL_STYLE as isize as usize) && lparam != 0 => {
            let ss = unsafe { &mut *(lparam as *mut StyleStruct) };
            // Permanently keep WS_CAPTION stripped so Windows/DefWindowProc never draws a classic Aero titlebar
            ss.style_new &= !WS_CAPTION;
            if orig != 0 {
                unsafe { CallWindowProcW(orig, hwnd, msg, wparam, lparam) }
            } else {
                0
            }
        }
        WM_GETMINMAXINFO if lparam != 0 => {
            let ret = if orig != 0 {
                unsafe { CallWindowProcW(orig, hwnd, msg, wparam, lparam) }
            } else {
                0
            };
            if let Some(mi) = unsafe { get_monitor_info(hwnd) } {
                let is_fs = IS_FULLSCREEN.load(Ordering::Acquire);
                let target = if is_fs { mi.rc_monitor } else { mi.rc_work };
                let mmi = unsafe { &mut *(lparam as *mut MinMaxInfo) };
                mmi.pt_max_position.x = target.left - mi.rc_monitor.left;
                mmi.pt_max_position.y = target.top - mi.rc_monitor.top;
                mmi.pt_max_size.x = target.right - target.left;
                mmi.pt_max_size.y = target.bottom - target.top;
            }
            ret
        }
        WM_NCCALCSIZE if wparam != 0 => {
            if unsafe { IsZoomed(hwnd) } != 0 && lparam != 0 {
                if let Some(mi) = unsafe { get_monitor_info(hwnd) } {
                    let is_fs = IS_FULLSCREEN.load(Ordering::Acquire);
                    let params = unsafe { &mut *(lparam as *mut NccalcsizeParams) };
                    params.rgrc[0] = if is_fs { mi.rc_monitor } else { mi.rc_work };
                }
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_NCPAINT | WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME => 0,
        WM_NCACTIVATE => {
            if orig != 0 {
                unsafe { CallWindowProcW(orig, hwnd, msg, wparam, -1) }
            } else {
                1
            }
        }
        _ => {
            if orig != 0 {
                unsafe { CallWindowProcW(orig, hwnd, msg, wparam, lparam) }
            } else {
                0
            }
        }
    }
}

#[cfg(any(target_os = "windows", test))]
fn dx12_hwnd_wgpu_settings() -> slint::wgpu_30::WGPUSettings {
    let mut settings = slint::wgpu_30::WGPUSettings::default();
    settings.backends = slint::wgpu_30::wgpu::Backends::DX12;
    settings.backend_options.dx12.presentation_system =
        slint::wgpu_30::wgpu::Dx12SwapchainKind::DxgiFromHwnd;
    settings
}

#[cfg(any(target_os = "windows", test))]
fn wants_software_backend(slint_backend_env: Option<&str>) -> bool {
    let Some(raw) = slint_backend_env else {
        return false;
    };
    let norm = raw.trim().to_ascii_lowercase();
    matches!(norm.as_str(), "software" | "sw" | "winit-software") || norm.ends_with("-software")
}

#[cfg(target_os = "windows")]
fn make_attrs_hook(
) -> impl Fn(winit::window::WindowAttributes) -> winit::window::WindowAttributes + 'static {
    move |attrs| {
        let light = CURRENT_IS_LIGHT.load(Ordering::Acquire);
        let border = if light {
            WinColor::from_rgb(0xB8, 0xB8, 0xB8)
        } else {
            WinColor::from_rgb(0x22, 0x22, 0x22)
        };
        attrs
            .with_transparent(false)
            .with_decorations(false)
            .with_undecorated_shadow(false)
            .with_corner_preference(CornerPreference::Round)
            .with_border_color(Some(border))
            .with_theme(Some(if light {
                winit::window::Theme::Light
            } else {
                winit::window::Theme::Dark
            }))
    }
}

pub fn init_winit_backend(initial_is_light: bool) {
    CURRENT_IS_LIGHT.store(initial_is_light, Ordering::Release);

    #[cfg(target_os = "windows")]
    {
        let backend_env = std::env::var("SLINT_BACKEND").ok();
        let wants_software = wants_software_backend(backend_env.as_deref());
        let selected_dx12 = if !wants_software {
            slint::BackendSelector::new()
                .backend_name("winit".into())
                .renderer_name("femtovg-wgpu".into())
                .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::Automatic(
                    dx12_hwnd_wgpu_settings(),
                ))
                .with_winit_window_attributes_hook(make_attrs_hook())
                .select()
                .is_ok()
        } else {
            false
        };
        if !selected_dx12 {
            let mut fallback = slint::BackendSelector::new()
                .backend_name("winit".into())
                .with_winit_window_attributes_hook(make_attrs_hook());
            if wants_software {
                fallback = fallback.renderer_name("software".into());
            }
            let _ = fallback.select();
        }
    }
}

#[cfg(target_os = "windows")]
fn hwnd_of(win: &winit::window::Window) -> Option<isize> {
    let handle = win.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

#[cfg(target_os = "windows")]
fn apply_window_icons(hwnd: isize) {
    if ICONS_APPLIED_HWND.swap(hwnd, Ordering::AcqRel) == hwnd {
        return;
    }
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let res_id = 1usize as *const u16;
        let big_w = GetSystemMetrics(SM_CXICON);
        let big_h = GetSystemMetrics(SM_CYICON);
        let sm_w = GetSystemMetrics(SM_CXSMICON);
        let sm_h = GetSystemMetrics(SM_CYSMICON);
        let hicon_big = LoadImageW(hinst, res_id, IMAGE_ICON, big_w, big_h, LR_SHARED);
        if hicon_big != 0 {
            let _ = SendMessageW(hwnd, WM_SETICON, ICON_BIG, hicon_big);
        }
        let hicon_sm = LoadImageW(hinst, res_id, IMAGE_ICON, sm_w, sm_h, LR_SHARED);
        if hicon_sm != 0 {
            let _ = SendMessageW(hwnd, WM_SETICON, ICON_SMALL, hicon_sm);
        }
    }
}

#[cfg(target_os = "windows")]
fn strip_caption_style(hwnd: isize) {
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if (style & WS_CAPTION) != 0 {
            SetWindowLongW(hwnd, GWL_STYLE, (style & !WS_CAPTION) as i32);
            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

#[cfg(target_os = "windows")]
fn apply_dwm_attributes(hwnd: isize, is_light: bool) {
    unsafe {
        let is_fs = IS_FULLSCREEN.load(Ordering::Acquire);
        let dark_mode: i32 = if is_light { 0 } else { 1 };
        let corner_pref: i32 = if is_fs { DWMWCP_DONOTROUND } else { DWMWCP_ROUND };
        let border_col: u32 = if is_fs {
            DWMWA_COLOR_NONE
        } else if is_light {
            0x00B8B8B8
        } else {
            0x00222222
        };
        let caption_col: u32 = if is_light { 0x00C8C8C8 } else { 0x000E0E0E };

        let disable_transitions: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&raw const disable_transitions).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark_mode).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const corner_pref).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const border_col).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const caption_col).cast(),
            std::mem::size_of::<u32>() as u32,
        );

        let brush_atom = if is_light { &LIGHT_BRUSH } else { &DARK_BRUSH };
        let mut brush = brush_atom.load(Ordering::Acquire);
        if brush == 0 {
            brush = CreateSolidBrush(if is_light { 0x00DCDCDC } else { 0x00090909 });
            brush_atom.store(brush, Ordering::Release);
        }
        if brush != 0 {
            SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, brush);
        }
    }
}

#[cfg(target_os = "windows")]
fn get_video_black_brush() -> isize {
    let mut b = VIDEO_BLACK_BRUSH.load(Ordering::Acquire);
    if b == 0 {
        b = unsafe { CreateSolidBrush(0x0000_0000) };
        VIDEO_BLACK_BRUSH.store(b, Ordering::Release);
    }
    b
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn video_surface_wndproc(
    hwnd: isize,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match msg {
        WM_ERASEBKGND => {
            if wparam != 0 {
                let mut rc = WinRect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                unsafe { GetClientRect(hwnd, &raw mut rc) };
                let br = get_video_black_brush();
                if br != 0 {
                    unsafe { FillRect(wparam as isize, &raw const rc, br) };
                }
                1
            } else {
                0
            }
        }
        WM_PAINT => {
            let mut ps = PaintStruct {
                hdc: 0,
                f_erase: 0,
                rc_paint: WinRect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                f_restore: 0,
                f_inc_update: 0,
                rgb_reserved: [0; 32],
            };
            let hdc = unsafe { BeginPaint(hwnd, &raw mut ps) };
            if hdc != 0 {
                let br = get_video_black_brush();
                if br != 0 {
                    unsafe { FillRect(hdc, &raw const ps.rc_paint, br) };
                }
                unsafe { EndPaint(hwnd, &raw mut ps) };
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(target_os = "windows")]
fn active_video_output_rect(
    video_hwnd: isize,
    surf_w: i32,
    surf_h: i32,
) -> ((i32, i32, i32, i32), bool) {
    // Under Windows 11 DWM + Slint OpenGL (femtovg), GDI child surfaces painted with
    // RGB(0,0,0) (and libVLC's `VLC video main`, which ignores WM_ERASEBKGND/WM_PAINT)
    // composite as transparent holes outside the D3D11 `VLC video output` swapchain.
    // Intersect `VlcRustVideoSurface`'s region directly with `VLC video output` so Slint's
    // opaque #000000FF OpenGL stage paints every pillarbox/letterbox pixel cleanly.
    unsafe {
        let mut surf_rc = WinRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(video_hwnd, &raw mut surf_rc) == 0 {
            return ((0, 0, 0, 0), GetWindow(video_hwnd, GW_CHILD) != 0);
        }
        let mut main_child = GetWindow(video_hwnd, GW_CHILD);
        let has_child = main_child != 0;
        while main_child != 0 {
            let out_child = GetWindow(main_child, GW_CHILD);
            if out_child != 0 {
                let mut out_rc = WinRect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if GetWindowRect(out_child, &raw mut out_rc) != 0 {
                    let x1 = (out_rc.left - surf_rc.left).clamp(0, surf_w.max(0));
                    let y1 = (out_rc.top - surf_rc.top).clamp(0, surf_h.max(0));
                    let x2 = (out_rc.right - surf_rc.left).clamp(0, surf_w.max(0));
                    let y2 = (out_rc.bottom - surf_rc.top).clamp(0, surf_h.max(0));
                    if x2 > x1 && y2 > y1 {
                        return ((x1, y1, x2, y2), true);
                    }
                }
            }
            main_child = GetWindow(main_child, GW_HWNDNEXT);
        }
        ((0, 0, 0, 0), has_child)
    }
}

pub fn set_fullscreen_hint(is_fullscreen: bool) {
    let changed = IS_FULLSCREEN.swap(is_fullscreen, Ordering::AcqRel) != is_fullscreen;
    #[cfg(target_os = "windows")]
    if changed {
        let hwnd = MAIN_HWND.load(Ordering::Acquire);
        if hwnd != 0 {
            apply_dwm_attributes(hwnd, CURRENT_IS_LIGHT.load(Ordering::Acquire));
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = changed;
}

pub fn reapply_window_frame_after_exit_fullscreen() {
    #[cfg(target_os = "windows")]
    {
        if IS_FULLSCREEN.load(Ordering::Acquire) {
            return;
        }
        let hwnd = MAIN_HWND.load(Ordering::Acquire);
        if hwnd == 0 {
            return;
        }
        unsafe {
            if IsZoomed(hwnd) == 0 {
                return;
            }
            let Some(mi) = get_monitor_info(hwnd) else {
                return;
            };
            let work = mi.rc_work;
            let mut rc = WinRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &raw mut rc) != 0
                && rc.left == work.left
                && rc.top == work.top
                && rc.right == work.right
                && rc.bottom == work.bottom
            {
                return;
            }
            SetWindowPos(
                hwnd,
                0,
                work.left,
                work.top,
                work.right - work.left,
                work.bottom - work.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

#[cfg(target_os = "windows")]
fn create_video_child_hwnd(parent_hwnd: isize) -> isize {
    let existing = VIDEO_HWND.load(Ordering::Acquire);
    if existing != 0 {
        return existing;
    }
    let class_name: Vec<u16> = "VlcRustVideoSurface\0".encode_utf16().collect();
    let empty_name: Vec<u16> = "\0".encode_utf16().collect();
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let black_brush = get_video_black_brush();
        let wc = WndClassW {
            style: 0,
            lpfn_wnd_proc: video_surface_wndproc as *const () as usize,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: 0,
            h_cursor: 0,
            hbr_background: black_brush,
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        let _ = RegisterClassW(&raw const wc);
        let child = CreateWindowExW(
            WS_EX_NOPARENTNOTIFY | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            empty_name.as_ptr(),
            WS_CHILD | WS_CLIPCHILDREN | WS_DISABLED,
            0,
            0,
            1,
            1,
            parent_hwnd,
            0,
            hinst,
            std::ptr::null(),
        );
        if child != 0 {
            VIDEO_HWND.store(child, Ordering::Release);
        }
        child
    }
}

pub fn ensure_video_hwnd(slint_win: &slint::Window) -> isize {
    #[cfg(target_os = "windows")]
    {
        let existing = VIDEO_HWND.load(Ordering::Acquire);
        if existing != 0 {
            return existing;
        }
        let mut out = 0;
        slint_win.with_winit_window(|w| {
            apply_theme_to_winit_window(w, CURRENT_IS_LIGHT.load(Ordering::Acquire));
            if let Some(parent_hwnd) = hwnd_of(w) {
                out = create_video_child_hwnd(parent_hwnd);
            }
        });
        out
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = slint_win;
        0
    }
}

pub fn attach_window_fix<F, G, P, R>(
    slint_win: &slint::Window,
    initial_is_light: bool,
    mut on_video_hwnd_ready: G,
    mut key_handler: F,
    mut pointer_handler: P,
    mut pre_redraw_handler: R,
) where
    F: FnMut(&winit::event::KeyEvent, winit::keyboard::ModifiersState) -> EventResult + 'static,
    G: FnMut(isize) + 'static,
    P: FnMut(Option<(f64, f64)>, (u32, u32), f64, bool) + 'static,
    R: FnMut() + 'static,
{
    CURRENT_IS_LIGHT.store(initial_is_light, Ordering::Release);
    let installed = std::rc::Rc::new(std::cell::Cell::new(false));
    let installed_clone = std::rc::Rc::clone(&installed);
    let mods = std::rc::Rc::new(std::cell::Cell::new(
        winit::keyboard::ModifiersState::empty(),
    ));
    let left_btn_down = std::rc::Rc::new(std::cell::Cell::new(false));
    let last_logical_pos = std::rc::Rc::new(std::cell::Cell::new(None::<(f64, f64)>));

    slint_win.on_winit_window_event(move |win, ev| {
        if !installed_clone.get() {
            installed_clone.set(true);
            win.with_winit_window(|w| {
                apply_theme_to_winit_window(w, CURRENT_IS_LIGHT.load(Ordering::Acquire));
                #[cfg(target_os = "windows")]
                if let Some(parent_hwnd) = hwnd_of(w) {
                    let vhwnd = create_video_child_hwnd(parent_hwnd);
                    if vhwnd != 0 {
                        on_video_hwnd_ready(vhwnd);
                    }
                }
            });
        }
        match ev {
            winit::event::WindowEvent::ModifiersChanged(new_mods) => {
                mods.set(new_mods.state());
                EventResult::Propagate
            }
            winit::event::WindowEvent::Focused(false) => {
                mods.set(winit::keyboard::ModifiersState::empty());
                left_btn_down.set(false);
                last_logical_pos.set(None);
                let sz = win.size();
                let sf = win.scale_factor().max(0.5) as f64;
                pointer_handler(None, (sz.width, sz.height), sf, false);
                EventResult::Propagate
            }
            winit::event::WindowEvent::CursorMoved { position, .. } => {
                let sz = win.size();
                let sf = win.scale_factor().max(0.5) as f64;
                let lp = position.to_logical::<f64>(sf);
                let pt = Some((lp.x, lp.y));
                last_logical_pos.set(pt);
                pointer_handler(pt, (sz.width, sz.height), sf, left_btn_down.get());
                EventResult::Propagate
            }
            winit::event::WindowEvent::CursorLeft { .. } => {
                let should_clear = if !IS_FULLSCREEN.load(Ordering::Acquire) {
                    true
                } else {
                    #[cfg(target_os = "windows")]
                    {
                        let mut left_win = true;
                        win.with_winit_window(|w| {
                            if let Some(hwnd) = hwnd_of(w) {
                                let mut pt = WinPoint { x: 0, y: 0 };
                                let mut rc = WinRect {
                                    left: 0,
                                    top: 0,
                                    right: 0,
                                    bottom: 0,
                                };
                                unsafe {
                                    if GetCursorPos(&raw mut pt) != 0
                                        && GetWindowRect(hwnd, &raw mut rc) != 0
                                    {
                                        let inside = pt.x >= rc.left
                                            && pt.x < rc.right
                                            && pt.y >= rc.top
                                            && pt.y < rc.bottom;
                                        let top_hwnd = WindowFromPoint(pt);
                                        let owned = top_hwnd == hwnd || IsChild(hwnd, top_hwnd) != 0;
                                        left_win = !inside || !owned;
                                    }
                                }
                            }
                        });
                        left_win
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        true
                    }
                };
                if should_clear {
                    last_logical_pos.set(None);
                    let sz = win.size();
                    let sf = win.scale_factor().max(0.5) as f64;
                    pointer_handler(None, (sz.width, sz.height), sf, left_btn_down.get());
                    EventResult::Propagate
                } else {
                    EventResult::PreventDefault
                }
            }
            winit::event::WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Left,
                ..
            } => {
                let pressed = *state == winit::event::ElementState::Pressed;
                left_btn_down.set(pressed);
                let sz = win.size();
                let sf = win.scale_factor().max(0.5) as f64;
                pointer_handler(last_logical_pos.get(), (sz.width, sz.height), sf, pressed);
                EventResult::Propagate
            }
            winit::event::WindowEvent::Resized(sz) if sz.width == 0 || sz.height == 0 => {
                hide_video_surface_if_shown();
                EventResult::Propagate
            }
            winit::event::WindowEvent::RedrawRequested => {
                pre_redraw_handler();
                EventResult::Propagate
            }
            winit::event::WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == winit::event::ElementState::Pressed => {
                key_handler(event, mods.get())
            }
            _ => EventResult::Propagate,
        }
    });
}

fn cutout_rects_intersect(a: CutoutTuple, b: CutoutTuple) -> bool {
    let (ax, ay, aw, ah, _, _) = a;
    let (bx, by, bw, bh, _, _) = b;
    aw > 0 && ah > 0 && bw > 0 && bh > 0 && ax < bx + bw && ax + aw > bx && ay < by + bh && ay + ah > by
}

pub fn filter_pre_draw_cutouts(prev: &[CutoutTuple], next: &[CutoutTuple]) -> Vec<CutoutTuple> {
    prev.iter()
        .copied()
        .filter(|pc| {
            next.iter().any(|nc| {
                pc.5 == nc.5
                    && if pc.5 == 7 {
                        cutout_rects_intersect(*pc, *nc)
                    } else {
                        pc.0 == nc.0 && pc.1 == nc.1 && pc.2 == nc.2 && pc.3 == nc.3 && pc.4 == nc.4
                    }
            })
        })
        .collect()
}

pub fn clamp_video_rect_to_client(
    px: i32,
    py: i32,
    pw: i32,
    ph: i32,
    client_w: i32,
    client_h: i32,
) -> (i32, i32, i32, i32) {
    let cw = client_w.max(0);
    let ch = client_h.max(0);
    let x1 = px.clamp(0, cw);
    let y1 = py.clamp(0, ch);
    let x2 = px.saturating_add(pw.max(0)).clamp(x1, cw);
    let y2 = py.saturating_add(ph.max(0)).clamp(y1, ch);
    (x1, y1, x2 - x1, y2 - y1)
}

fn cutout_covers(outer: CutoutTuple, inner: CutoutTuple) -> bool {
    let (ox, oy, ow, oh, or, _) = outer;
    let (ix, iy, iw, ih, ir, _) = inner;
    if ow <= 0 || oh <= 0 || iw <= 0 || ih <= 0 {
        return false;
    }
    if ox > ix || oy > iy || ox + ow < ix + iw || oy + oh < iy + ih {
        return false;
    }
    or == 0 || (ox == ix && oy == iy && ow == iw && oh == ih && or <= ir)
}

pub fn newly_exposed_cutout_rects(
    prev: &[CutoutTuple],
    next: &[CutoutTuple],
) -> Vec<(i32, i32, i32, i32)> {
    next.iter()
        .copied()
        .filter(|nc| nc.2 > 0 && nc.3 > 0 && !prev.iter().copied().any(|pc| cutout_covers(pc, *nc)))
        .map(|(x, y, w, h, _, _)| (x, y, x.saturating_add(w), y.saturating_add(h)))
        .collect()
}

fn resolve_effective_out_clip(
    prev_clip: (i32, i32, i32, i32),
    queried_clip: (i32, i32, i32, i32),
    has_child: bool,
) -> (i32, i32, i32, i32) {
    let (qx1, qy1, qx2, qy2) = queried_clip;
    if qx2 > qx1 && qy2 > qy1 {
        return queried_clip;
    }
    // Preserve previous clip on transient empty lookup while libVLC's child HWND still exists.
    if has_child && prev_clip.2 > prev_clip.0 && prev_clip.3 > prev_clip.1 {
        prev_clip
    } else {
        (0, 0, 0, 0)
    }
}

fn resolve_refreshed_layout(
    prev: &VideoLayoutState,
    queried_clip: (i32, i32, i32, i32),
    has_child: bool,
) -> Option<VideoLayoutState> {
    if !prev.shown {
        return None;
    }
    let next_clip = resolve_effective_out_clip(prev.out_clip, queried_clip, has_child);
    if next_clip == prev.out_clip {
        return None;
    }
    let mut next = prev.clone();
    next.out_clip = next_clip;
    Some(next)
}

#[cfg(target_os = "windows")]
unsafe fn clamp_to_parent_client(hwnd: isize, x: i32, y: i32, w: i32, h: i32) -> (isize, i32, i32, i32, i32) {
    let parent = unsafe { GetParent(hwnd) };
    if parent != 0 {
        let mut prc = WinRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe { GetClientRect(parent, &raw mut prc) } != 0 {
            let (cx, cy, cw, ch) = clamp_video_rect_to_client(
                x,
                y,
                w,
                h,
                prc.right - prc.left,
                prc.bottom - prc.top,
            );
            return (parent, cx, cy, cw, ch);
        }
    }
    (parent, x, y, w, h)
}

#[cfg(target_os = "windows")]
unsafe fn build_and_apply_video_rgn(
    hwnd: isize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    radius: i32,
    out_clip: (i32, i32, i32, i32),
    cutouts: &[CutoutTuple],
) -> bool {
    let (ox1, oy1, ox2, oy2) = out_clip;
    let rgn = unsafe {
        if ox2 <= ox1 || oy2 <= oy1 {
            CreateRectRgn(0, 0, 0, 0)
        } else {
            let stage = if radius > 0 {
                let d = radius * 2;
                CreateRoundRectRgn(0, 0, w + 1, h + 1, d, d)
            } else {
                CreateRectRgn(0, 0, w, h)
            };
            let out_rgn = CreateRectRgn(ox1, oy1, ox2, oy2);
            if stage != 0 && out_rgn != 0 {
                CombineRgn(stage, stage, out_rgn, RGN_AND);
                DeleteObject(out_rgn);
            }
            for &(cx, cy, cw, ch, cr, _) in cutouts {
                if cw > 0 && ch > 0 {
                    let lx = cx - x;
                    let ly = cy - y;
                    let hole = if cr > 0 {
                        let d = cr * 2;
                        CreateRoundRectRgn(lx, ly, lx + cw + 1, ly + ch + 1, d, d)
                    } else {
                        CreateRectRgn(lx, ly, lx + cw, ly + ch)
                    };
                    if hole != 0 {
                        CombineRgn(stage, stage, hole, RGN_DIFF);
                        DeleteObject(hole);
                    }
                }
            }
            stage
        }
    };
    if rgn == 0 {
        return false;
    }
    if unsafe { SetWindowRgn(hwnd, rgn, 0) } == 0 {
        unsafe { DeleteObject(rgn) };
        return false;
    }
    true
}

#[cfg(target_os = "windows")]
unsafe fn invalidate_exposed_cutouts(parent: isize, exposed: &[(i32, i32, i32, i32)]) {
    if parent == 0 || exposed.is_empty() {
        return;
    }
    let mut prc = WinRect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let have_bounds = unsafe { GetClientRect(parent, &raw mut prc) } != 0;
    let cw = prc.right - prc.left;
    let ch = prc.bottom - prc.top;
    for &(x1, y1, x2, y2) in exposed {
        let (rx1, ry1, rx2, ry2) = if have_bounds {
            (x1.clamp(0, cw), y1.clamp(0, ch), x2.clamp(0, cw), y2.clamp(0, ch))
        } else {
            (x1, y1, x2, y2)
        };
        if rx2 > rx1 && ry2 > ry1 {
            let rc = WinRect {
                left: rx1,
                top: ry1,
                right: rx2,
                bottom: ry2,
            };
            unsafe { InvalidateRect(parent, &raw const rc, 0) };
        }
    }
}

pub fn sync_video_surface_phased(snap: &VideoGeomSnapshot, allow_new_visuals: bool) -> bool {
    if allow_new_visuals {
        return apply_video_surface_snapshot(snap);
    }

    let prev = LAST_VIDEO_LAYOUT.lock().ok().and_then(|g| g.clone());
    let Some(prev) = prev else {
        return false;
    };
    if !prev.shown || !snap.visible {
        return false;
    }
    let filtered = filter_pre_draw_cutouts(&prev.cutouts, &snap.cutouts);
    if filtered == prev.cutouts {
        return false;
    }

    #[cfg(target_os = "windows")]
    {
        let hwnd = VIDEO_HWND.load(Ordering::Acquire);
        if hwnd == 0 {
            return false;
        }
        let mut next = prev.clone();
        next.cutouts = filtered;
        if let Ok(mut last) = LAST_VIDEO_LAYOUT.lock() {
            *last = Some(next.clone());
        }
        unsafe {
            let _ = build_and_apply_video_rgn(
                hwnd,
                next.x,
                next.y,
                next.w,
                next.h,
                next.radius,
                next.out_clip,
                &next.cutouts,
            );
        }
    }
    false
}

pub fn try_apply_cutouts_sync(snap: &VideoGeomSnapshot) -> AfterRenderSyncResult {
    #[cfg(target_os = "windows")]
    {
        let hwnd = VIDEO_HWND.load(Ordering::Acquire);
        if hwnd == 0 {
            return AfterRenderSyncResult::Applied {
                exposed_cutouts: false,
            };
        }
        let prev = LAST_VIDEO_LAYOUT.lock().ok().and_then(|g| g.clone());
        if !snap.visible {
            return if prev.as_ref().is_some_and(|s| s.shown) {
                AfterRenderSyncResult::NeedsDeferredGeometry
            } else {
                AfterRenderSyncResult::Applied {
                    exposed_cutouts: false,
                }
            };
        }

        let (parent, x, y, w, h) =
            unsafe { clamp_to_parent_client(hwnd, snap.x, snap.y, snap.w, snap.h) };
        if w <= 2 || h <= 2 {
            return if prev.as_ref().is_some_and(|s| s.shown) {
                AfterRenderSyncResult::NeedsDeferredGeometry
            } else {
                AfterRenderSyncResult::Applied {
                    exposed_cutouts: false,
                }
            };
        }

        let Some(prev) = prev else {
            return AfterRenderSyncResult::NeedsDeferredGeometry;
        };
        if !prev.shown || prev.x != x || prev.y != y || prev.w != w || prev.h != h {
            return AfterRenderSyncResult::NeedsDeferredGeometry;
        }

        let (queried_clip, has_child) = active_video_output_rect(hwnd, w, h);
        let out_clip = resolve_effective_out_clip(prev.out_clip, queried_clip, has_child);
        let next = VideoLayoutState {
            shown: true,
            x,
            y,
            w,
            h,
            radius: snap.radius,
            out_clip,
            cutouts: snap.cutouts.clone(),
        };
        if prev == next {
            return AfterRenderSyncResult::Applied {
                exposed_cutouts: false,
            };
        }
        if let Ok(mut last) = LAST_VIDEO_LAYOUT.lock() {
            *last = Some(next.clone());
        }

        let applied = unsafe {
            build_and_apply_video_rgn(
                hwnd,
                next.x,
                next.y,
                next.w,
                next.h,
                next.radius,
                next.out_clip,
                &next.cutouts,
            )
        };
        let has_valid_out = out_clip.2 > out_clip.0 && out_clip.3 > out_clip.1;
        if applied && has_valid_out {
            let exposed = newly_exposed_cutout_rects(&prev.cutouts, &next.cutouts);
            if !exposed.is_empty() {
                unsafe { invalidate_exposed_cutouts(parent, &exposed) };
                return AfterRenderSyncResult::Applied {
                    exposed_cutouts: true,
                };
            }
        }
        AfterRenderSyncResult::Applied {
            exposed_cutouts: false,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = snap;
        AfterRenderSyncResult::Applied {
            exposed_cutouts: false,
        }
    }
}

pub fn refresh_video_output_clip() {
    #[cfg(target_os = "windows")]
    {
        let prev = LAST_VIDEO_LAYOUT.lock().ok().and_then(|g| g.clone());
        let Some(prev) = prev else {
            return;
        };
        if !prev.shown {
            return;
        }
        let hwnd = VIDEO_HWND.load(Ordering::Acquire);
        if hwnd == 0 {
            return;
        }
        let (queried_clip, has_child) = active_video_output_rect(hwnd, prev.w, prev.h);
        let Some(next) = resolve_refreshed_layout(&prev, queried_clip, has_child) else {
            return;
        };
        if let Ok(mut last) = LAST_VIDEO_LAYOUT.lock() {
            *last = Some(next.clone());
        }
        unsafe {
            let _ = build_and_apply_video_rgn(
                hwnd,
                next.x,
                next.y,
                next.w,
                next.h,
                next.radius,
                next.out_clip,
                &next.cutouts,
            );
        }
    }
}

pub fn hide_video_surface_if_shown() {
    let snap = VideoGeomSnapshot {
        visible: false,
        x: 0,
        y: 0,
        w: 0,
        h: 0,
        radius: 0,
        cutouts: Vec::new(),
    };
    let _ = apply_video_surface_snapshot(&snap);
}

pub fn apply_video_surface_snapshot(snap: &VideoGeomSnapshot) -> bool {
    #[cfg(target_os = "windows")]
    {
        let hwnd = VIDEO_HWND.load(Ordering::Acquire);
        if hwnd == 0 {
            return false;
        }
        let (parent, x, y, w, h) =
            unsafe { clamp_to_parent_client(hwnd, snap.x, snap.y, snap.w, snap.h) };
        let show = snap.visible && w > 2 && h > 2;
        if !show {
            let next_state = VideoLayoutState {
                shown: false,
                x: 0,
                y: 0,
                w: 0,
                h: 0,
                radius: 0,
                out_clip: (0, 0, 0, 0),
                cutouts: Vec::new(),
            };
            let was_shown = LAST_VIDEO_LAYOUT
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|s| s.shown))
                .unwrap_or(false);
            if was_shown {
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                    if parent != 0 {
                        InvalidateRect(parent, std::ptr::null(), 0);
                    }
                }
            }
            if let Ok(mut last) = LAST_VIDEO_LAYOUT.lock() {
                *last = Some(next_state);
            }
            return false;
        }

        let prev = LAST_VIDEO_LAYOUT.lock().ok().and_then(|g| g.clone());
        let pos_changed = prev
            .as_ref()
            .map(|s| !s.shown || s.x != x || s.y != y || s.w != w || s.h != h)
            .unwrap_or(true);
        if pos_changed {
            unsafe {
                SetWindowPos(
                    hwnd,
                    0,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }

        let prev_clip = prev
            .as_ref()
            .filter(|s| s.shown && s.w == w && s.h == h)
            .map(|s| s.out_clip)
            .unwrap_or((0, 0, 0, 0));
        let (queried_clip, has_child) = active_video_output_rect(hwnd, w, h);
        let out_clip = resolve_effective_out_clip(prev_clip, queried_clip, has_child);
        let next_state = VideoLayoutState {
            shown: true,
            x,
            y,
            w,
            h,
            radius: snap.radius,
            out_clip,
            cutouts: snap.cutouts.clone(),
        };
        if prev.as_ref() == Some(&next_state) {
            return false;
        }
        if let Ok(mut last) = LAST_VIDEO_LAYOUT.lock() {
            *last = Some(next_state.clone());
        }

        let applied = unsafe {
            build_and_apply_video_rgn(
                hwnd,
                next_state.x,
                next_state.y,
                next_state.w,
                next_state.h,
                next_state.radius,
                next_state.out_clip,
                &next_state.cutouts,
            )
        };
        let has_valid_out = out_clip.2 > out_clip.0 && out_clip.3 > out_clip.1;
        if applied && has_valid_out {
            let prev_cutouts = prev
                .as_ref()
                .filter(|s| s.shown)
                .map(|s| s.cutouts.as_slice())
                .unwrap_or(&[]);
            let exposed = newly_exposed_cutout_rects(prev_cutouts, &next_state.cutouts);
            if !exposed.is_empty() {
                unsafe { invalidate_exposed_cutouts(parent, &exposed) };
                return true;
            }
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = snap;
        false
    }
}

pub fn update_window_theme(slint_win: &slint::Window, is_light: bool) {
    CURRENT_IS_LIGHT.store(is_light, Ordering::Release);
    slint_win.with_winit_window(|w| {
        apply_theme_to_winit_window(w, is_light);
    });
}

fn apply_theme_to_winit_window(w: &winit::window::Window, is_light: bool) {
    #[cfg(target_os = "windows")]
    {
        let is_fs = IS_FULLSCREEN.load(Ordering::Acquire);
        w.set_decorations(false);
        w.set_undecorated_shadow(false);
        w.set_corner_preference(if is_fs {
            CornerPreference::DoNotRound
        } else {
            CornerPreference::Round
        });
        w.set_theme(Some(if is_light {
            winit::window::Theme::Light
        } else {
            winit::window::Theme::Dark
        }));
        w.set_border_color(if is_fs {
            None
        } else {
            Some(if is_light {
                WinColor::from_rgb(0xB8, 0xB8, 0xB8)
            } else {
                WinColor::from_rgb(0x22, 0x22, 0x22)
            })
        });

        if let Some(hwnd) = hwnd_of(w) {
            MAIN_HWND.store(hwnd, Ordering::Release);
            apply_window_icons(hwnd);
            if ORIG_WNDPROC.load(Ordering::Acquire) == 0 {
                unsafe {
                    let prev = SetWindowLongPtrW(
                        hwnd,
                        GWLP_WNDPROC,
                        frameless_subclass_proc as *const () as isize,
                    );
                    if prev != 0 {
                        ORIG_WNDPROC.store(prev, Ordering::Release);
                    }
                }
            }
            strip_caption_style(hwnd);
            apply_dwm_attributes(hwnd, is_light);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (w, is_light);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_video_rect_inside_client_bounds() {
        assert_eq!(
            clamp_video_rect_to_client(0, 0, 1920, 1081, 1920, 1080),
            (0, 0, 1920, 1080)
        );
        assert_eq!(
            clamp_video_rect_to_client(-5, -3, 200, 120, 100, 100),
            (0, 0, 100, 100)
        );
        assert_eq!(
            clamp_video_rect_to_client(900, 600, 300, 200, 1120, 640),
            (900, 600, 220, 40)
        );
    }

    #[test]
    fn closes_disappearing_cutouts_pre_draw_without_dropping_active_ones() {
        let top_bar = (0, 0, 1920, 38, 0, 3);
        let bottom_bar = (0, 1026, 1920, 54, 0, 4);
        let resume_top = (800, 50, 260, 38, 9, 5);
        let resume_up = (800, 16, 260, 38, 9, 5);
        let seek_a = (300, 996, 74, 26, 5, 7);
        let seek_b = (320, 996, 74, 26, 5, 7);
        let toast = (820, 982, 220, 32, 8, 6);

        // When top_bar disappears & resume shifts up, top_bar & old resume position both close immediately.
        let filtered = filter_pre_draw_cutouts(&[top_bar, resume_top, bottom_bar], &[resume_up, bottom_bar]);
        assert_eq!(filtered, vec![bottom_bar]);

        // Smooth horizontal movement of seek hover keeps the overlapping cutout until AfterRendering.
        let filtered_seek = filter_pre_draw_cutouts(&[bottom_bar, seek_a], &[bottom_bar, seek_b, toast]);
        assert_eq!(filtered_seek, vec![bottom_bar, seek_a]);

        // Leaving seekbar immediately closes seek cutout pre-draw.
        let filtered_leave = filter_pre_draw_cutouts(&[bottom_bar, seek_b], &[bottom_bar]);
        assert_eq!(filtered_leave, vec![bottom_bar]);
    }

    #[test]
    fn refreshed_out_clip_never_restores_dropped_cutouts() {
        let bottom_bar = (0, 1012, 1920, 68, 0, 4);
        let prev = VideoLayoutState {
            shown: true,
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
            radius: 0,
            out_clip: (0, 0, 1920, 1080),
            cutouts: vec![bottom_bar],
        };

        // Unchanged output rect is a no-op.
        assert_eq!(resolve_refreshed_layout(&prev, (0, 0, 1920, 1080), true), None);

        // Transient empty child lookup while child HWND exists preserves previous clip (no blink/hide).
        assert_eq!(resolve_refreshed_layout(&prev, (0, 0, 0, 0), true), None);

        // Genuine child teardown clears the clip.
        let cleared = resolve_refreshed_layout(&prev, (0, 0, 0, 0), false).unwrap();
        assert_eq!(cleared.out_clip, (0, 0, 0, 0));
        assert_eq!(cleared.cutouts, vec![bottom_bar]);

        // Genuine crop/aspect change updates out_clip while preserving the current (post-drop) cutouts.
        let cropped = resolve_refreshed_layout(&prev, (240, 0, 1680, 1080), true).unwrap();
        assert_eq!(cropped.out_clip, (240, 0, 1680, 1080));
        assert_eq!(cropped.cutouts, vec![bottom_bar]);

        // Hidden state is always a no-op.
        let mut hidden = prev;
        hidden.shown = false;
        assert_eq!(resolve_refreshed_layout(&hidden, (0, 0, 1920, 1080), true), None);
    }

    #[test]
    fn detects_newly_exposed_cutout_rects() {
        let top_bar = (0, 0, 1920, 48, 0, 3);
        let bottom_bar = (0, 1012, 1920, 68, 0, 4);
        let resume_top = (800, 63, 260, 38, 9, 5);
        let resume_up = (800, 20, 260, 38, 9, 5);
        let seek_a = (300, 996, 74, 26, 5, 7);
        let seek_b = (320, 996, 74, 26, 5, 7);
        let rounded_inner = (800, 63, 260, 38, 6, 5);

        assert_eq!(
            newly_exposed_cutout_rects(&[], &[top_bar]),
            vec![(0, 0, 1920, 48)]
        );
        assert_eq!(
            newly_exposed_cutout_rects(&[top_bar], &[top_bar]),
            Vec::<(i32, i32, i32, i32)>::new()
        );
        assert_eq!(
            newly_exposed_cutout_rects(&[top_bar, bottom_bar], &[bottom_bar]),
            Vec::<(i32, i32, i32, i32)>::new()
        );
        assert_eq!(
            newly_exposed_cutout_rects(&[top_bar, resume_top], &[resume_up]),
            vec![(800, 20, 1060, 58)]
        );
        assert_eq!(
            newly_exposed_cutout_rects(&[bottom_bar, seek_a], &[bottom_bar, seek_b]),
            vec![(320, 996, 394, 1022)]
        );
        // Smaller corner radius uncovers corner pixels relative to a larger-radius cutout.
        assert_eq!(
            newly_exposed_cutout_rects(&[resume_top], &[rounded_inner]),
            vec![(800, 63, 1060, 101)]
        );
    }

    #[test]
    fn configures_dx12_hwnd_wgpu_settings() {
        let settings = dx12_hwnd_wgpu_settings();
        assert_eq!(settings.backends, slint::wgpu_30::wgpu::Backends::DX12);
        assert!(matches!(
            settings.backend_options.dx12.presentation_system,
            slint::wgpu_30::wgpu::Dx12SwapchainKind::DxgiFromHwnd
        ));
    }

    #[test]
    fn detects_software_backend_override() {
        assert!(!wants_software_backend(None));
        assert!(!wants_software_backend(Some("")));
        assert!(!wants_software_backend(Some("winit-femtovg-wgpu")));
        assert!(wants_software_backend(Some("software")));
        assert!(wants_software_backend(Some("  Winit-Software ")));
        assert!(wants_software_backend(Some("sw")));
    }
}
