//! Layered desktop window that follows the fly.
//!
//! The window is a small transparent popup with per-pixel alpha. When possible
//! it is parented to the WorkerW window behind the desktop icons, which makes it
//! behave like part of the wallpaper without touching Explorer's z-order. If
//! WorkerW is unavailable it falls back to a topmost, non-activating popup.

use std::ffi::c_void;
use std::ptr;

use desktop_fly::Organism;

use crate::render::{draw_fly, FlyRender};
use crate::win32::*;

pub const HOTKEY_PAUSE: i32 = 1;
pub const HOTKEY_HIDE: i32 = 2;
pub const HOTKEY_CLICK_THROUGH: i32 = 3;
pub const HOTKEY_SAVE: i32 = 4;
pub const HOTKEY_QUIT: i32 = 5;

const HOTKEY_IDS: [i32; 5] = [
    HOTKEY_PAUSE,
    HOTKEY_HIDE,
    HOTKEY_CLICK_THROUGH,
    HOTKEY_SAVE,
    HOTKEY_QUIT,
];

pub struct Overlay {
    hwnd: HWND,
    screen_dc: HDC,
    memory_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    pixels: *mut u32,
    width: i32,
    height: i32,
    parent: HWND,
    click_through: bool,
    visible: bool,
    last_update_failed: bool,
}

impl Overlay {
    /// Create the layered overlay and register global hotkeys.
    pub fn create(width: i32, height: i32, click_through: bool) -> Result<Self, String> {
        let width = width.max(32);
        let height = height.max(32);
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let class_name = wide("DesktopFlyOverlay");
            let window_name = wide("Desktop Fly");
            let class = WndClassExW {
                cb_size: std::mem::size_of::<WndClassExW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfn_wnd_proc: Some(window_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: instance,
                h_icon: ptr::null_mut(),
                h_cursor: ptr::null_mut(),
                hbr_background: ptr::null_mut(),
                lpsz_menu_name: ptr::null(),
                lpsz_class_name: class_name.as_ptr(),
                h_icon_sm: ptr::null_mut(),
            };
            // A previous instance in the same process would already have the
            // class; either result is fine as long as CreateWindow succeeds.
            RegisterClassExW(&class);

            let mut ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            if click_through {
                ex_style |= WS_EX_TRANSPARENT;
            }
            let hwnd = CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                window_name.as_ptr(),
                WS_POPUP,
                0,
                0,
                width,
                height,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null_mut(),
            );
            if hwnd.is_null() {
                return Err(format!("CreateWindowExW failed (error {})", GetLastError()));
            }

            let screen_dc = GetDC(ptr::null_mut());
            if screen_dc.is_null() {
                DestroyWindow(hwnd);
                return Err("GetDC failed".to_string());
            }
            let memory_dc = CreateCompatibleDC(screen_dc);
            if memory_dc.is_null() {
                ReleaseDC(ptr::null_mut(), screen_dc);
                DestroyWindow(hwnd);
                return Err("CreateCompatibleDC failed".to_string());
            }

            let info = BitmapInfo {
                bmi_header: BitmapInfoHeader {
                    bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                    bi_width: width,
                    bi_height: -height,
                    bi_planes: 1,
                    bi_bit_count: 32,
                    bi_compression: BI_RGB,
                    bi_size_image: (width * height * 4) as u32,
                    bi_x_pels_per_meter: 0,
                    bi_y_pels_per_meter: 0,
                    bi_clr_used: 0,
                    bi_clr_important: 0,
                },
                bmi_colors: [0],
            };
            let mut bits: *mut c_void = ptr::null_mut();
            let bitmap = CreateDIBSection(
                memory_dc,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                ptr::null_mut(),
                0,
            );
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(memory_dc);
                ReleaseDC(ptr::null_mut(), screen_dc);
                DestroyWindow(hwnd);
                return Err("CreateDIBSection failed".to_string());
            }
            let old_bitmap = SelectObject(memory_dc, bitmap);

            let parent = find_workerw();
            if !parent.is_null() {
                SetParent(hwnd, parent);
            } else {
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }

            ShowWindow(hwnd, SW_SHOWNOACTIVATE);

            let modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
            let hotkeys = [
                (HOTKEY_PAUSE, VK_P),
                (HOTKEY_HIDE, VK_H),
                (HOTKEY_CLICK_THROUGH, VK_C),
                (HOTKEY_SAVE, VK_S),
                (HOTKEY_QUIT, VK_Q),
            ];
            for (id, vk) in hotkeys {
                if RegisterHotKey(hwnd, id, modifiers, vk) == 0 {
                    eprintln!(
                        "warning: could not register hotkey Ctrl+Alt+{} (id {id})",
                        char::from_u32(vk).unwrap_or('?')
                    );
                }
            }

            Ok(Self {
                hwnd,
                screen_dc,
                memory_dc,
                bitmap,
                old_bitmap,
                pixels: bits.cast::<u32>(),
                width,
                height,
                parent,
                click_through,
                visible: true,
                last_update_failed: false,
            })
        }
    }

    /// Render the current organism state and move the window to follow it.
    pub fn render(&mut self, organism: &Organism, paused: bool, time_s: f64) {
        if !self.visible {
            return;
        }
        unsafe {
            if !self.parent.is_null() && IsWindow(self.parent) == 0 {
                // Explorer restarted or the wallpaper window disappeared.
                SetParent(self.hwnd, ptr::null_mut());
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                self.parent = ptr::null_mut();
            }

            let length = (self.width * self.height) as usize;
            let pixels = std::slice::from_raw_parts_mut(self.pixels, length);
            let speed_ratio = if organism.body.config.max_speed > 0.0 {
                (organism.body.speed / organism.body.config.max_speed).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let phase = (time_s * 18.0).sin() as f32 * 0.5 + 0.5;
            let flap = if paused {
                0.15
            } else {
                0.2 + 0.8 * speed_ratio * phase
            };
            draw_fly(
                pixels,
                self.width as usize,
                self.height as usize,
                &FlyRender {
                    angle: -organism.body.heading,
                    flap,
                    energy: organism.survival.energy,
                    paused,
                },
            );

            let (x, y) = screen_position(organism, self.width, self.height);
            let destination = Point { x, y };
            let size = Size {
                cx: self.width,
                cy: self.height,
            };
            let source = Point { x: 0, y: 0 };
            let blend = BlendFunction {
                blend_op: AC_SRC_OVER,
                blend_flags: 0,
                source_constant_alpha: 255,
                alpha_format: AC_SRC_ALPHA,
            };
            let updated = UpdateLayeredWindow(
                self.hwnd,
                self.screen_dc,
                &destination,
                &size,
                self.memory_dc,
                &source,
                0,
                &blend,
                ULW_ALPHA,
            );
            if updated == 0 {
                if !self.last_update_failed {
                    eprintln!(
                        "warning: UpdateLayeredWindow failed (error {})",
                        GetLastError()
                    );
                    self.last_update_failed = true;
                }
            } else {
                self.last_update_failed = false;
            }
        }
    }

    /// Enable or disable mouse pass-through.
    pub fn set_click_through(&mut self, enabled: bool) {
        unsafe {
            let mut style = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32;
            if enabled {
                style |= WS_EX_TRANSPARENT;
            } else {
                style &= !WS_EX_TRANSPARENT;
            }
            SetWindowLongW(self.hwnd, GWL_EXSTYLE, style as i32);
            SetWindowPos(
                self.hwnd,
                ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            self.click_through = enabled;
        }
    }

    /// Show or hide the overlay. Hotkeys keep working while hidden.
    pub fn set_visible(&mut self, visible: bool) {
        unsafe {
            if visible {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            } else {
                ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        self.visible = visible;
    }

    pub fn click_through(&self) -> bool {
        self.click_through
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            for id in HOTKEY_IDS {
                UnregisterHotKey(self.hwnd, id);
            }
            if !self.old_bitmap.is_null() {
                SelectObject(self.memory_dc, self.old_bitmap);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.memory_dc.is_null() {
                DeleteDC(self.memory_dc);
            }
            if !self.screen_dc.is_null() {
                ReleaseDC(ptr::null_mut(), self.screen_dc);
            }
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        WM_ERASEBKGND => 1,
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// Find the WorkerW window that sits behind the desktop icons.
///
/// The usual trick is to ask Progman to spawn WorkerW, then locate the
/// `SHELLDLL_DefView` window and take the `WorkerW` that follows it.
unsafe fn find_workerw() -> HWND {
    let progman_class = wide("Progman");
    let progman = FindWindowW(progman_class.as_ptr(), ptr::null());
    if progman.is_null() {
        return ptr::null_mut();
    }
    // 0x052C is the undocumented "spawn WorkerW" message.
    let mut result: usize = 0;
    SendMessageTimeoutW(progman, 0x052C, 0, 0, SMTO_NORMAL, 1000, &mut result);

    unsafe extern "system" fn enum_proc(top: HWND, lparam: LPARAM) -> i32 {
        let shell_class = wide("SHELLDLL_DefView");
        let shell = FindWindowExW(top, ptr::null_mut(), shell_class.as_ptr(), ptr::null());
        if !shell.is_null() {
            let worker_class = wide("WorkerW");
            let next = FindWindowExW(ptr::null_mut(), top, worker_class.as_ptr(), ptr::null());
            if !next.is_null() {
                let out = lparam as *mut HWND;
                *out = next;
            }
        }
        1
    }

    let mut worker: HWND = ptr::null_mut();
    EnumWindows(Some(enum_proc), &mut worker as *mut HWND as LPARAM);
    worker
}

fn screen_position(organism: &Organism, width: i32, height: i32) -> (i32, i32) {
    let work = work_area();
    let bounds = organism.world.config().bounds;
    let world_width = bounds.width().max(1.0e-9);
    let world_height = bounds.height().max(1.0e-9);
    let nx = ((organism.body.x - bounds.min_x) / world_width).clamp(0.0, 1.0);
    let ny = ((organism.body.y - bounds.min_y) / world_height).clamp(0.0, 1.0);

    let margin = 40.0;
    let usable_width = ((work.right - work.left) as f64 - 2.0 * margin).max(0.0);
    let usable_height = ((work.bottom - work.top) as f64 - 2.0 * margin).max(0.0);
    let centre_x = work.left as f64 + margin + nx * usable_width;
    let centre_y = work.top as f64 + margin + (1.0 - ny) * usable_height;

    let x = (centre_x - width as f64 * 0.5).round() as i32;
    let y = (centre_y - height as f64 * 0.5).round() as i32;
    let max_x = (work.right - width).max(work.left);
    let max_y = (work.bottom - height).max(work.top);
    (x.clamp(work.left, max_x), y.clamp(work.top, max_y))
}

fn work_area() -> Rect {
    let mut rect = Rect::default();
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut rect as *mut Rect as *mut c_void, 0)
    };
    if ok == 0 {
        let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        rect = Rect {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
    }
    rect
}
