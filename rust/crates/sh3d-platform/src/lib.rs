//! Desktop launch and file-activation compatibility for Sweet Home 3D.
//!
//! This crate keeps OS integration separate from the application action shell.
//! It implements the r9047 `-open` contract, typed library/plugin activation,
//! a bounded loopback single-instance channel, and deterministic Windows
//! per-user file-association data. Applying registry data remains an installer
//! or explicit user action; this library never mutates the registry itself.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;

const STATE_MAGIC: &str = "SH3D-ACTIVATION-1";
const WIRE_MAGIC: &[u8; 8] = b"SH3DACT1";
const ACK: u8 = 0x06;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopFileKind {
    Home,
    FurnitureLibrary,
    TexturesLibrary,
    LanguageLibrary,
    Plugin,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFileRequest {
    pub path: PathBuf,
    pub kind: DesktopFileKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchRequest {
    ShowDefault,
    Open(OpenFileRequest),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesktopPointerState {
    pub screen_x: f32,
    pub screen_y: f32,
    pub primary_down: bool,
    pub primary_pressed_since_poll: bool,
    pub middle_down: bool,
}

#[cfg(windows)]
pub fn desktop_pointer_state() -> Option<DesktopPointerState> {
    windows_owned_window::desktop_pointer_state()
}

#[cfg(not(windows))]
pub fn desktop_pointer_state() -> Option<DesktopPointerState> {
    None
}

impl WindowRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }

    fn intersection_area(self, other: Self) -> f32 {
        let width = (self.x + self.width).min(other.x + other.width) - self.x.max(other.x);
        let height = (self.y + self.height).min(other.y + other.height) - self.y.max(other.y);
        width.max(0.0) * height.max(0.0)
    }
}

pub fn rectangle_partially_visible(rectangle: WindowRect, screens: &[WindowRect]) -> bool {
    rectangle.x.is_finite()
        && rectangle.y.is_finite()
        && rectangle.width.is_finite()
        && rectangle.height.is_finite()
        && screens.iter().any(|screen| {
            screen.is_valid()
                && rectangle.intersection_area(*screen) >= rectangle.width * rectangle.height / 10.0
        })
}

#[cfg(windows)]
pub fn system_screen_bounds() -> Vec<WindowRect> {
    windows_screens::enumerate()
}

#[cfg(not(windows))]
pub fn system_screen_bounds() -> Vec<WindowRect> {
    Vec::new()
}

#[cfg(windows)]
pub fn ensure_detached_window_owner(title: &str) -> bool {
    windows_owned_window::ensure_owner(title)
}

#[cfg(windows)]
pub fn register_main_window(bounds_points: WindowRect, scale_factor: f32) -> bool {
    windows_owned_window::register_main(bounds_points, scale_factor)
}

#[cfg(windows)]
pub fn set_detached_window_outer_bounds(
    title: &str,
    bounds: WindowRect,
    location_by_platform: bool,
) -> bool {
    windows_owned_window::set_outer_bounds(title, bounds, location_by_platform)
}

/// Embeds a visible top-level window owned by `process_id` into whichever
/// Sweet Home 3D viewport currently contains `bounds_points`. This is used by
/// the Unreal renderer process; keeping the cross-process HWND work here avoids
/// leaking platform handles into the renderer-neutral application code.
///
/// `corner_radius_points` rounds the embedded window's own corners. The window
/// manager composites a native child above everything the host paints into its
/// own surface, so a rounded card behind it cannot clip it: the corners have to
/// be cut out of the child window itself.
#[cfg(windows)]
pub fn embed_external_process_window(
    process_id: u32,
    bounds_points: WindowRect,
    scale_factor: f32,
    visible: bool,
    corner_radius_points: f32,
    exclusions: &[WindowRect],
) -> bool {
    windows_owned_window::embed_external(
        process_id,
        bounds_points,
        scale_factor,
        visible,
        corner_radius_points,
        exclusions,
    )
}

#[cfg(windows)]
pub fn external_process_window_responsive(process_id: u32) -> bool {
    windows_owned_window::external_responsive(process_id)
}

#[cfg(not(windows))]
pub fn embed_external_process_window(
    _process_id: u32,
    _bounds_points: WindowRect,
    _scale_factor: f32,
    _visible: bool,
    _corner_radius_points: f32,
    _exclusions: &[WindowRect],
) -> bool {
    false
}

#[cfg(not(windows))]
pub fn external_process_window_responsive(_process_id: u32) -> bool {
    true
}

/// Converts host popup bounds to clipped, physical child-window rectangles.
/// Only these pixels are removed from the native renderer, so menus do not
/// require hiding, suspending, or rebuilding the live viewport.
#[must_use]
pub fn embedded_exclusion_rects(
    bounds: WindowRect,
    scale: f32,
    exclusions: &[WindowRect],
) -> Vec<[i32; 4]> {
    if !bounds.is_valid() || !scale.is_finite() || scale <= 0.0 {
        return Vec::new();
    }
    let mut result: Vec<_> = exclusions
        .iter()
        .filter(|rect| rect.is_valid())
        .filter_map(|rect| {
            let left = rect.x.max(bounds.x);
            let top = rect.y.max(bounds.y);
            let right = (rect.x + rect.width).min(bounds.x + bounds.width);
            let bottom = (rect.y + rect.height).min(bounds.y + bounds.height);
            (right > left && bottom > top).then(|| {
                [
                    ((left - bounds.x) * scale).floor() as i32,
                    ((top - bounds.y) * scale).floor() as i32,
                    ((right - bounds.x) * scale).ceil() as i32,
                    ((bottom - bounds.y) * scale).ceil() as i32,
                ]
            })
        })
        .collect();
    result.sort_unstable();
    result.dedup();
    result
}

/// Corner radius a window region may actually use for a `width` × `height`
/// window.
///
/// A radius past half the shorter side would make the two arcs of one edge
/// overlap, which produces a lens instead of a rounded rectangle; a negative
/// radius means no rounding at all.
#[must_use]
pub fn rounded_region_radius(width: i32, height: i32, requested: i32) -> i32 {
    requested.clamp(0, width.min(height).max(0) / 2)
}

#[cfg(not(windows))]
pub fn ensure_detached_window_owner(_title: &str) -> bool {
    true
}

#[cfg(not(windows))]
pub fn register_main_window(_bounds_points: WindowRect, _scale_factor: f32) -> bool {
    true
}

#[cfg(not(windows))]
pub fn set_detached_window_outer_bounds(
    _title: &str,
    _bounds: WindowRect,
    _location_by_platform: bool,
) -> bool {
    true
}

#[cfg(windows)]
mod windows_screens {
    use super::WindowRect;
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };

    pub(super) fn enumerate() -> Vec<WindowRect> {
        unsafe extern "system" fn callback(
            monitor: HMONITOR,
            _dc: HDC,
            _rect: *mut RECT,
            data: LPARAM,
        ) -> i32 {
            let screens = unsafe { &mut *(data as *mut Vec<WindowRect>) };
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(monitor, &raw mut info) } == 0 {
                return 1;
            }
            screens.push(rect(info.rcMonitor));
            1
        }

        let mut screens = Vec::new();
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(callback),
                (&raw mut screens) as LPARAM,
            );
        }
        screens
    }

    fn rect(rect: RECT) -> WindowRect {
        WindowRect::new(
            rect.left as f32,
            rect.top as f32,
            (rect.right - rect.left) as f32,
            (rect.bottom - rect.top) as f32,
        )
    }
}

#[cfg(windows)]
mod windows_owned_window {
    use super::{DesktopPointerState, WindowRect};
    use std::sync::atomic::{AtomicI32, AtomicIsize, AtomicU32, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, RGN_DIFF, ScreenToClient,
        SetWindowRgn,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        EnableWindow, GetAsyncKeyState, IsWindowEnabled, VK_LBUTTON, VK_MBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GWLP_HWNDPARENT, GetCursorPos, GetParent,
        GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
        IsHungAppWindow, IsWindow, IsWindowVisible, SW_HIDE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetParent,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN,
        WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
        WS_POPUP, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
    };

    static MAIN_WINDOW: AtomicIsize = AtomicIsize::new(0);
    static EXTERNAL_WINDOW: AtomicIsize = AtomicIsize::new(0);
    static EXTERNAL_PROCESS: AtomicU32 = AtomicU32::new(0);
    /// Shape of the window region last applied to the embedded child, so it is
    /// only rebuilt when the viewport actually changes size.
    static REGION_WINDOW: AtomicIsize = AtomicIsize::new(0);
    static REGION_WIDTH: AtomicI32 = AtomicI32::new(-1);
    static REGION_HEIGHT: AtomicI32 = AtomicI32::new(-1);
    static REGION_RADIUS: AtomicI32 = AtomicI32::new(-1);
    static REGION_EXCLUSIONS: std::sync::Mutex<Vec<[i32; 4]>> = std::sync::Mutex::new(Vec::new());

    pub(super) fn desktop_pointer_state() -> Option<DesktopPointerState> {
        let mut position = POINT::default();
        if unsafe { GetCursorPos(&raw mut position) } == 0 {
            return None;
        }
        let primary = unsafe { GetAsyncKeyState(VK_LBUTTON as i32) };
        let middle = unsafe { GetAsyncKeyState(VK_MBUTTON as i32) };
        Some(DesktopPointerState {
            screen_x: position.x as f32,
            screen_y: position.y as f32,
            primary_down: primary < 0,
            primary_pressed_since_poll: primary & 1 != 0,
            middle_down: middle < 0,
        })
    }

    pub(super) fn register_main(bounds_points: WindowRect, scale_factor: f32) -> bool {
        let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let target = WindowRect::new(
            bounds_points.x * scale,
            bounds_points.y * scale,
            bounds_points.width * scale,
            bounds_points.height * scale,
        );
        let registered = MAIN_WINDOW.load(Ordering::Acquire) as HWND;
        if !registered.is_null()
            && unsafe { IsWindow(registered) } != 0
            && window_distance(registered, target) <= 16.0
        {
            return true;
        }
        struct Search {
            process_id: u32,
            windows: Vec<HWND>,
        }
        unsafe extern "system" fn callback(window: HWND, data: LPARAM) -> i32 {
            let search = unsafe { &mut *(data as *mut Search) };
            let mut process_id = 0;
            unsafe {
                GetWindowThreadProcessId(window, &raw mut process_id);
            }
            if process_id == search.process_id && unsafe { IsWindowVisible(window) } != 0 {
                search.windows.push(window);
            }
            1
        }
        let mut search = Search {
            process_id: std::process::id(),
            windows: Vec::new(),
        };
        unsafe {
            EnumWindows(Some(callback), (&raw mut search) as LPARAM);
        }
        let window = search.windows.into_iter().min_by(|left, right| {
            window_distance(*left, target).total_cmp(&window_distance(*right, target))
        });
        let Some(window) = window else {
            return false;
        };
        if window_distance(window, target) > 64.0 {
            return false;
        }
        MAIN_WINDOW.store(window as isize, Ordering::Release);
        true
    }

    fn window_distance(window: HWND, target: WindowRect) -> f32 {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(window, &raw mut rect) } == 0 {
            return f32::INFINITY;
        }
        (rect.left as f32 - target.x).abs()
            + (rect.top as f32 - target.y).abs()
            + ((rect.right - rect.left) as f32 - target.width).abs()
            + ((rect.bottom - rect.top) as f32 - target.height).abs()
    }

    fn detached_window(title: &str) -> Option<(HWND, HWND)> {
        struct Search {
            process_id: u32,
            title: String,
            windows: Vec<HWND>,
        }

        unsafe extern "system" fn callback(window: HWND, data: LPARAM) -> i32 {
            let search = unsafe { &mut *(data as *mut Search) };
            let mut process_id = 0;
            unsafe {
                GetWindowThreadProcessId(window, &raw mut process_id);
            }
            if process_id != search.process_id || unsafe { IsWindowVisible(window) } == 0 {
                return 1;
            }
            let mut buffer = [0u16; 1_024];
            let length =
                unsafe { GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
            if length > 0 && String::from_utf16_lossy(&buffer[..length as usize]) == search.title {
                search.windows.push(window);
            }
            1
        }

        let mut search = Search {
            process_id: std::process::id(),
            title: title.to_owned(),
            windows: Vec::new(),
        };
        unsafe {
            EnumWindows(Some(callback), (&raw mut search) as LPARAM);
        }
        let main = MAIN_WINDOW.load(Ordering::Acquire) as HWND;
        if main.is_null() || unsafe { IsWindow(main) } == 0 {
            return None;
        }
        let detached = search
            .windows
            .iter()
            .copied()
            .find(|window| *window != main)?;
        Some((main, detached))
    }

    pub(super) fn ensure_owner(title: &str) -> bool {
        let Some((main, detached)) = detached_window(title) else {
            return false;
        };
        if unsafe { GetWindow(detached, GW_OWNER) } != main {
            unsafe {
                SetWindowLongPtrW(detached, GWLP_HWNDPARENT, main as isize);
            }
        }
        (unsafe { GetWindow(detached, GW_OWNER) }) == main
    }

    pub(super) fn set_outer_bounds(
        title: &str,
        bounds: WindowRect,
        location_by_platform: bool,
    ) -> bool {
        let Some((_, detached)) = detached_window(title) else {
            return false;
        };
        let mut flags = SWP_NOZORDER | SWP_NOACTIVATE;
        if location_by_platform {
            flags |= SWP_NOMOVE;
        }
        (unsafe {
            SetWindowPos(
                detached,
                std::ptr::null_mut(),
                bounds.x.round() as i32,
                bounds.y.round() as i32,
                bounds.width.round() as i32,
                bounds.height.round() as i32,
                flags,
            )
        }) != 0
    }

    pub(super) fn embed_external(
        process_id: u32,
        bounds_points: WindowRect,
        scale_factor: f32,
        visible: bool,
        corner_radius_points: f32,
        exclusions: &[WindowRect],
    ) -> bool {
        if process_id == 0 || !bounds_points.is_valid() {
            return false;
        }

        let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let target = WindowRect::new(
            bounds_points.x * scale,
            bounds_points.y * scale,
            bounds_points.width * scale,
            bounds_points.height * scale,
        );
        let mut child = EXTERNAL_WINDOW.load(Ordering::Acquire) as HWND;
        if EXTERNAL_PROCESS.load(Ordering::Acquire) != process_id
            || child.is_null()
            || unsafe { IsWindow(child) } == 0
        {
            child = find_process_window(process_id).unwrap_or(std::ptr::null_mut());
            if child.is_null() {
                return false;
            }
            EXTERNAL_WINDOW.store(child as isize, Ordering::Release);
            EXTERNAL_PROCESS.store(process_id, Ordering::Release);
        }
        if !visible {
            unsafe {
                ShowWindow(child, SW_HIDE);
            }
            return unsafe { IsWindowVisible(child) } == 0;
        }
        if unsafe { IsWindowVisible(child) } == 0 {
            unsafe {
                ShowWindow(child, SW_SHOWNOACTIVATE);
            }
        }
        let Some(parent) = local_window_for_target(target) else {
            return false;
        };

        // The host and Unreal each present through their own GPU swap chain.
        // Without WS_CLIPCHILDREN on the host, the host surface may be
        // composited across the embedded child between Unreal presents. That
        // produces the alternating legacy / Unreal frames seen as flicker.
        // Install the clipping style once; repeatedly forcing a frame change
        // on either window is itself enough to tear a live D3D surface.
        let parent_style = unsafe { GetWindowLongPtrW(parent, GWL_STYLE) } as u32;
        if parent_style & WS_CLIPCHILDREN == 0 {
            unsafe {
                SetWindowLongPtrW(parent, GWL_STYLE, (parent_style | WS_CLIPCHILDREN) as isize);
                SetWindowPos(
                    parent,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }

        let style = unsafe { GetWindowLongPtrW(child, GWL_STYLE) } as u32;
        let chrome =
            WS_POPUP | WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU;
        let embedded_style =
            (style & !chrome) | WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN;
        let style_changed = style != embedded_style;

        // The embedded renderer only presents pixels; the host owns every 3D
        // pointer gesture (rotate, pan, zoom, navigation buttons, selection).
        // A plain child window wins hit-testing for the whole 3D panel, so the
        // host never sees WM_MOUSEMOVE / WM_*BUTTONDOWN there and only
        // WM_MOUSEWHEEL - which Windows routes to the focused window - still
        // reaches it. Disabling the child makes Windows forward its mouse
        // messages to the parent, which is what actually restores host input;
        // WS_EX_TRANSPARENT / WS_EX_NOACTIVATE additionally keep it out of
        // hit-test enumeration and stop it stealing activation.
        let ex_style = unsafe { GetWindowLongPtrW(child, GWL_EXSTYLE) } as u32;
        let embedded_ex_style = ex_style | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
        let ex_style_changed = ex_style != embedded_ex_style;
        if ex_style_changed {
            unsafe {
                SetWindowLongPtrW(child, GWL_EXSTYLE, embedded_ex_style as isize);
            }
        }
        if unsafe { IsWindowEnabled(child) } != 0 {
            unsafe {
                EnableWindow(child, 0);
            }
        }
        let parent_changed = unsafe { GetParent(child) } != parent;
        if style_changed {
            unsafe {
                // Windows doesn't update WS_CHILD / WS_POPUP itself. Change
                // those bits before SetParent, matching the Win32 contract.
                SetWindowLongPtrW(child, GWL_STYLE, embedded_style as isize);
            }
        }
        if parent_changed {
            unsafe {
                SetParent(child, parent);
            }
        }
        // SetParent returns the previous parent, which is legitimately NULL for
        // the top-level Unreal window on its first successful embed. Verify the
        // resulting parent instead of treating that return value as failure.
        if unsafe { GetParent(child) } != parent {
            unsafe {
                SetWindowLongPtrW(child, GWL_STYLE, style as isize);
            }
            return false;
        }
        let mut origin = POINT {
            x: target.x.round() as i32,
            y: target.y.round() as i32,
        };
        if unsafe { ScreenToClient(parent, &raw mut origin) } == 0 {
            return false;
        }
        let width = target.width.round().max(1.0) as i32;
        let height = target.height.round().max(1.0) as i32;
        // The card behind the child cannot clip it — the window manager
        // composites a native child above everything the host paints — so the
        // rounding is cut out of the child window itself.
        apply_rounded_region(
            child,
            width,
            height,
            (corner_radius_points * scale).round() as i32,
            &super::embedded_exclusion_rects(bounds_points, scale, exclusions),
        );
        let mut current_rect = RECT::default();
        let mut current_origin = POINT::default();
        let current_bounds_available = unsafe { GetWindowRect(child, &raw mut current_rect) } != 0;
        if current_bounds_available {
            current_origin.x = current_rect.left;
            current_origin.y = current_rect.top;
        }
        let current_origin_available = current_bounds_available
            && unsafe { ScreenToClient(parent, &raw mut current_origin) } != 0;
        let position_changed = !current_origin_available
            || current_origin.x != origin.x
            || current_origin.y != origin.y
            || current_rect.right - current_rect.left != width
            || current_rect.bottom - current_rect.top != height;

        // Reparenting, style mutation, and SWP_FRAMECHANGED must not happen on
        // every 100 ms bridge poll. Only touch the HWND when its actual state
        // changed; otherwise let both swap chains present undisturbed.
        if !style_changed && !ex_style_changed && !parent_changed && !position_changed {
            return true;
        }
        let mut flags = SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOZORDER;
        if style_changed || ex_style_changed || parent_changed {
            flags |= SWP_FRAMECHANGED;
        }
        (unsafe {
            SetWindowPos(
                child,
                std::ptr::null_mut(),
                origin.x,
                origin.y,
                width,
                height,
                flags,
            )
        }) != 0
    }

    /// Clips the embedded renderer's window to a rounded rectangle, so the 3D
    /// card's corners look like the other two cards'.
    ///
    /// Applying a window region forces a non-client repaint, so the last shape
    /// is remembered and re-applied only when it actually changes; the bridge
    /// polls this path several times a second while the viewport is live.
    fn apply_rounded_region(
        child: HWND,
        width: i32,
        height: i32,
        radius: i32,
        exclusions: &[[i32; 4]],
    ) -> bool {
        let mut previous = REGION_EXCLUSIONS
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let radius = super::rounded_region_radius(width, height, radius);
        if REGION_WINDOW.load(Ordering::Acquire) == child as isize
            && REGION_WIDTH.load(Ordering::Acquire) == width
            && REGION_HEIGHT.load(Ordering::Acquire) == height
            && REGION_RADIUS.load(Ordering::Acquire) == radius
            && previous.as_slice() == exclusions
        {
            return true;
        }
        let region = if radius > 0 {
            // The corner arcs are described by an ellipse twice the radius, and
            // the rectangle is exclusive of its right and bottom edges.
            unsafe { CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2) }
        } else if !exclusions.is_empty() {
            unsafe { CreateRectRgn(0, 0, width, height) }
        } else {
            std::ptr::null_mut()
        };
        if (radius > 0 || !exclusions.is_empty()) && region.is_null() {
            return false;
        }
        for &[left, top, right, bottom] in exclusions {
            let hole = unsafe { CreateRectRgn(left, top, right, bottom) };
            if hole.is_null() {
                unsafe {
                    DeleteObject(region as _);
                }
                return false;
            }
            let result = unsafe { CombineRgn(region, region, hole, RGN_DIFF) };
            unsafe {
                DeleteObject(hole as _);
            }
            if result == 0 {
                unsafe {
                    DeleteObject(region as _);
                }
                return false;
            }
        }
        // On success the system owns the region, so it must not be deleted
        // here; on failure this call still owns it.
        if unsafe { SetWindowRgn(child, region, 1) } == 0 {
            if !region.is_null() {
                unsafe {
                    DeleteObject(region as _);
                }
            }
            return false;
        }
        REGION_WINDOW.store(child as isize, Ordering::Release);
        REGION_WIDTH.store(width, Ordering::Release);
        REGION_HEIGHT.store(height, Ordering::Release);
        REGION_RADIUS.store(radius, Ordering::Release);
        *previous = exclusions.to_vec();
        true
    }

    pub(super) fn external_responsive(process_id: u32) -> bool {
        if EXTERNAL_PROCESS.load(Ordering::Acquire) != process_id {
            return false;
        }
        let window = EXTERNAL_WINDOW.load(Ordering::Acquire) as HWND;
        !window.is_null()
            && unsafe { IsWindow(window) } != 0
            && unsafe { IsHungAppWindow(window) } == 0
    }

    fn find_process_window(process_id: u32) -> Option<HWND> {
        struct Search {
            process_id: u32,
            windows: Vec<(HWND, i64)>,
        }
        unsafe extern "system" fn callback(window: HWND, data: LPARAM) -> i32 {
            let search = unsafe { &mut *(data as *mut Search) };
            let mut owner_process = 0;
            unsafe {
                GetWindowThreadProcessId(window, &raw mut owner_process);
            }
            if owner_process == search.process_id && unsafe { IsWindowVisible(window) } != 0 {
                let mut rect = RECT::default();
                if unsafe { GetWindowRect(window, &raw mut rect) } != 0 {
                    let area = i64::from((rect.right - rect.left).max(0))
                        * i64::from((rect.bottom - rect.top).max(0));
                    search.windows.push((window, area));
                }
            }
            1
        }
        let mut search = Search {
            process_id,
            windows: Vec::new(),
        };
        unsafe {
            EnumWindows(Some(callback), (&raw mut search) as LPARAM);
        }
        search
            .windows
            .into_iter()
            .max_by_key(|(_, area)| *area)
            .map(|(window, _)| window)
    }

    fn local_window_for_target(target: WindowRect) -> Option<HWND> {
        let registered = MAIN_WINDOW.load(Ordering::Acquire) as HWND;
        if !registered.is_null()
            && unsafe { IsWindow(registered) } != 0
            && window_contains_point(
                registered,
                target.x + target.width / 2.0,
                target.y + target.height / 2.0,
            )
        {
            return Some(registered);
        }
        struct Search {
            process_id: u32,
            windows: Vec<HWND>,
        }
        unsafe extern "system" fn callback(window: HWND, data: LPARAM) -> i32 {
            let search = unsafe { &mut *(data as *mut Search) };
            let mut owner_process = 0;
            unsafe {
                GetWindowThreadProcessId(window, &raw mut owner_process);
            }
            if owner_process == search.process_id && unsafe { IsWindowVisible(window) } != 0 {
                let mut title = [0u16; 2];
                if unsafe { GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32) } > 0 {
                    search.windows.push(window);
                }
            }
            1
        }
        let mut search = Search {
            process_id: std::process::id(),
            windows: Vec::new(),
        };
        unsafe {
            EnumWindows(Some(callback), (&raw mut search) as LPARAM);
        }
        let center_x = target.x + target.width / 2.0;
        let center_y = target.y + target.height / 2.0;
        search
            .windows
            .iter()
            .copied()
            .find(|window| window_contains_point(*window, center_x, center_y))
            .or_else(|| {
                search.windows.into_iter().min_by(|left, right| {
                    window_distance(*left, target).total_cmp(&window_distance(*right, target))
                })
            })
    }

    fn window_contains_point(window: HWND, x: f32, y: f32) -> bool {
        let mut rect = RECT::default();
        (unsafe { GetWindowRect(window, &raw mut rect) }) != 0
            && x >= rect.left as f32
            && x < rect.right as f32
            && y >= rect.top as f32
            && y < rect.bottom as f32
    }
}

/// Parses arguments passed to the application, excluding the executable name.
///
/// r9047 treats one non-`-open` argument as `-open <argument>` and otherwise
/// accepts only an exact two-argument `-open` request.
pub fn parse_launch_args<I, S>(arguments: I) -> LaunchRequest
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let arguments = arguments
        .into_iter()
        .map(Into::into)
        .collect::<Vec<OsString>>();
    let path = match arguments.as_slice() {
        [path] if path != OsStr::new("-open") && !path.is_empty() => Some(path),
        [option, path] if option == OsStr::new("-open") && !path.is_empty() => Some(path),
        _ => None,
    };
    match path {
        Some(path) => {
            let path = PathBuf::from(path);
            LaunchRequest::Open(OpenFileRequest {
                kind: classify_file(&path),
                path,
            })
        }
        None => LaunchRequest::ShowDefault,
    }
}

/// Parses a complete process argument vector, including the executable name.
pub fn parse_process_args<I, S>(arguments: I) -> LaunchRequest
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    parse_launch_args(arguments.into_iter().skip(1))
}

pub fn classify_file(path: &Path) -> DesktopFileKind {
    match path
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("sh3d" | "sh3x") => DesktopFileKind::Home,
        Some("sh3f") => DesktopFileKind::FurnitureLibrary,
        Some("sh3t") => DesktopFileKind::TexturesLibrary,
        Some("sh3l") => DesktopFileKind::LanguageLibrary,
        Some("sh3p") => DesktopFileKind::Plugin,
        _ => DesktopFileKind::Unknown,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivationLimits {
    pub max_arguments: usize,
    pub max_argument_bytes: usize,
    pub max_total_bytes: usize,
    pub connect_timeout: Duration,
    pub startup_wait: Duration,
}

impl Default for ActivationLimits {
    fn default() -> Self {
        Self {
            max_arguments: 32,
            max_argument_bytes: 32 * 1024,
            max_total_bytes: 256 * 1024,
            connect_timeout: Duration::from_millis(500),
            startup_wait: Duration::from_secs(2),
        }
    }
}

#[derive(Debug, Error)]
pub enum ActivationError {
    #[error("activation state path has no parent: {0}")]
    MissingStateParent(PathBuf),
    #[error("activation I/O failed during {operation} for {path}: {source}")]
    Io {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("activation state is malformed")]
    MalformedState,
    #[error("activation argument count {count} exceeds limit {limit}")]
    TooManyArguments { count: usize, limit: usize },
    #[error("activation argument has {size} bytes, limit is {limit}")]
    ArgumentTooLarge { size: usize, limit: usize },
    #[error("activation payload has {size} bytes, limit is {limit}")]
    PayloadTooLarge { size: usize, limit: usize },
    #[error("primary instance rejected the activation")]
    Rejected,
    #[error("primary instance didn't become reachable")]
    PrimaryUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activation {
    pub arguments: Vec<OsString>,
    pub request: LaunchRequest,
}

#[derive(Debug)]
pub enum SingleInstanceOutcome {
    Primary(ActivationServer),
    Forwarded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardStatus {
    NoPrimary,
    Forwarded,
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActivationState {
    port: u16,
    process_id: u32,
    token: String,
}

pub struct ActivationServer {
    state_path: PathBuf,
    token: String,
    receiver: mpsc::Receiver<Activation>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for ActivationServer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ActivationServer")
            .field("state_path", &self.state_path)
            .finish_non_exhaustive()
    }
}

impl ActivationServer {
    pub fn try_recv(&self) -> Result<Activation, mpsc::TryRecvError> {
        self.receiver.try_recv()
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<Activation, mpsc::RecvTimeoutError> {
        self.receiver.recv_timeout(timeout)
    }

    pub fn state_path(&self) -> &Path {
        &self.state_path
    }
}

impl Drop for ActivationServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if read_state(&self.state_path).is_ok_and(|state| state.token == self.token) {
            let _ = std::fs::remove_file(&self.state_path);
        }
    }
}

pub fn start_or_forward_single_instance<I, S>(
    state_path: impl AsRef<Path>,
    arguments: I,
    limits: ActivationLimits,
) -> Result<SingleInstanceOutcome, ActivationError>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let state_path = state_path.as_ref();
    let arguments = arguments
        .into_iter()
        .map(Into::into)
        .collect::<Vec<OsString>>();
    validate_arguments(&arguments, limits)?;
    if forward_to_primary(state_path, &arguments, limits)? == ForwardStatus::Forwarded {
        return Ok(SingleInstanceOutcome::Forwarded);
    }

    let parent = state_path
        .parent()
        .ok_or_else(|| ActivationError::MissingStateParent(state_path.to_owned()))?;
    std::fs::create_dir_all(parent).map_err(|source| ActivationError::Io {
        operation: "create state directory",
        path: parent.to_owned(),
        source,
    })?;

    let reservation = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(state_path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let deadline = std::time::Instant::now() + limits.startup_wait;
            while std::time::Instant::now() < deadline {
                if forward_to_primary(state_path, &arguments, limits)? == ForwardStatus::Forwarded {
                    return Ok(SingleInstanceOutcome::Forwarded);
                }
                thread::sleep(Duration::from_millis(25));
            }
            std::fs::remove_file(state_path).map_err(|source| ActivationError::Io {
                operation: "remove stale state",
                path: state_path.to_owned(),
                source,
            })?;
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(state_path)
                .map_err(|source| ActivationError::Io {
                    operation: "reserve state",
                    path: state_path.to_owned(),
                    source,
                })?
        }
        Err(source) => {
            return Err(ActivationError::Io {
                operation: "reserve state",
                path: state_path.to_owned(),
                source,
            });
        }
    };
    create_server(state_path, reservation, limits)
        .map(SingleInstanceOutcome::Primary)
        .inspect_err(|_| {
            let _ = std::fs::remove_file(state_path);
        })
}

pub fn forward_to_primary(
    state_path: impl AsRef<Path>,
    arguments: &[OsString],
    limits: ActivationLimits,
) -> Result<ForwardStatus, ActivationError> {
    validate_arguments(arguments, limits)?;
    let state_path = state_path.as_ref();
    let state = match read_state(state_path) {
        Ok(state) => state,
        Err(ActivationError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok(ForwardStatus::NoPrimary);
        }
        Err(ActivationError::MalformedState) => return Ok(ForwardStatus::Unreachable),
        Err(error) => return Err(error),
    };
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, state.port);
    let mut stream = match TcpStream::connect_timeout(&address.into(), limits.connect_timeout) {
        Ok(stream) => stream,
        Err(_) => return Ok(ForwardStatus::Unreachable),
    };
    stream
        .set_write_timeout(Some(limits.connect_timeout))
        .map_err(|source| ActivationError::Io {
            operation: "configure activation client",
            path: state_path.to_owned(),
            source,
        })?;
    stream
        .set_read_timeout(Some(limits.connect_timeout))
        .map_err(|source| ActivationError::Io {
            operation: "configure activation client",
            path: state_path.to_owned(),
            source,
        })?;
    write_message(&mut stream, &state.token, arguments, limits).map_err(|source| {
        ActivationError::Io {
            operation: "send activation",
            path: state_path.to_owned(),
            source,
        }
    })?;
    let mut acknowledgement = [0u8; 1];
    match stream.read_exact(&mut acknowledgement) {
        Ok(()) if acknowledgement[0] == ACK => Ok(ForwardStatus::Forwarded),
        Ok(()) => Err(ActivationError::Rejected),
        Err(_) => Ok(ForwardStatus::Unreachable),
    }
}

fn create_server(
    state_path: &Path,
    mut reservation: File,
    limits: ActivationLimits,
) -> Result<ActivationServer, ActivationError> {
    let listener =
        TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).map_err(|source| {
            ActivationError::Io {
                operation: "bind activation server",
                path: state_path.to_owned(),
                source,
            }
        })?;
    listener
        .set_nonblocking(true)
        .map_err(|source| ActivationError::Io {
            operation: "configure activation server",
            path: state_path.to_owned(),
            source,
        })?;
    let port = listener
        .local_addr()
        .map_err(|source| ActivationError::Io {
            operation: "read activation address",
            path: state_path.to_owned(),
            source,
        })?
        .port();
    let token = activation_token(port);
    let state = ActivationState {
        port,
        process_id: std::process::id(),
        token: token.clone(),
    };
    reservation
        .write_all(format_state(&state).as_bytes())
        .and_then(|()| reservation.sync_all())
        .map_err(|source| ActivationError::Io {
            operation: "publish activation state",
            path: state_path.to_owned(),
            source,
        })?;
    let (sender, receiver) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let worker_token = token.clone();
    let worker = thread::Builder::new()
        .name("sh3d-single-instance".to_owned())
        .spawn(move || {
            while !worker_stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
                        if let Ok(arguments) = read_message(&mut stream, &worker_token, limits) {
                            let request = parse_launch_args(arguments.iter().cloned());
                            if sender.send(Activation { arguments, request }).is_ok() {
                                let _ = stream.write_all(&[ACK]);
                            }
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(20)),
                }
            }
        })
        .map_err(|source| ActivationError::Io {
            operation: "start activation worker",
            path: state_path.to_owned(),
            source,
        })?;
    Ok(ActivationServer {
        state_path: state_path.to_owned(),
        token,
        receiver,
        stop,
        worker: Some(worker),
    })
}

fn validate_arguments(
    arguments: &[OsString],
    limits: ActivationLimits,
) -> Result<(), ActivationError> {
    if arguments.len() > limits.max_arguments {
        return Err(ActivationError::TooManyArguments {
            count: arguments.len(),
            limit: limits.max_arguments,
        });
    }
    let mut total = 0usize;
    for argument in arguments {
        let size = argument.to_string_lossy().len();
        if size > limits.max_argument_bytes {
            return Err(ActivationError::ArgumentTooLarge {
                size,
                limit: limits.max_argument_bytes,
            });
        }
        total = total.saturating_add(size);
    }
    if total > limits.max_total_bytes {
        return Err(ActivationError::PayloadTooLarge {
            size: total,
            limit: limits.max_total_bytes,
        });
    }
    Ok(())
}

fn write_message(
    stream: &mut impl Write,
    token: &str,
    arguments: &[OsString],
    limits: ActivationLimits,
) -> std::io::Result<()> {
    validate_arguments(arguments, limits).map_err(std::io::Error::other)?;
    stream.write_all(WIRE_MAGIC)?;
    write_bytes_u16(stream, token.as_bytes())?;
    stream.write_all(
        &u16::try_from(arguments.len())
            .map_err(std::io::Error::other)?
            .to_be_bytes(),
    )?;
    for argument in arguments {
        let argument = argument.to_string_lossy();
        let bytes = argument.as_bytes();
        stream.write_all(
            &u32::try_from(bytes.len())
                .map_err(std::io::Error::other)?
                .to_be_bytes(),
        )?;
        stream.write_all(bytes)?;
    }
    stream.flush()
}

fn read_message(
    stream: &mut impl Read,
    expected_token: &str,
    limits: ActivationLimits,
) -> std::io::Result<Vec<OsString>> {
    let mut magic = [0u8; WIRE_MAGIC.len()];
    stream.read_exact(&mut magic)?;
    if &magic != WIRE_MAGIC {
        return Err(std::io::Error::other("invalid activation magic"));
    }
    let token = read_bytes_u16(stream, 512)?;
    if token != expected_token.as_bytes() {
        return Err(std::io::Error::other("invalid activation token"));
    }
    let count = usize::from(read_u16(stream)?);
    if count > limits.max_arguments {
        return Err(std::io::Error::other("too many activation arguments"));
    }
    let mut arguments = Vec::with_capacity(count);
    let mut total = 0usize;
    for _ in 0..count {
        let size = usize::try_from(read_u32(stream)?)
            .map_err(|_| std::io::Error::other("invalid argument length"))?;
        if size > limits.max_argument_bytes {
            return Err(std::io::Error::other("activation argument too large"));
        }
        total = total.saturating_add(size);
        if total > limits.max_total_bytes {
            return Err(std::io::Error::other("activation payload too large"));
        }
        let mut bytes = vec![0; size];
        stream.read_exact(&mut bytes)?;
        let value = String::from_utf8(bytes)
            .map_err(|_| std::io::Error::other("activation argument isn't UTF-8"))?;
        arguments.push(OsString::from(value));
    }
    Ok(arguments)
}

fn write_bytes_u16(stream: &mut impl Write, bytes: &[u8]) -> std::io::Result<()> {
    stream.write_all(
        &u16::try_from(bytes.len())
            .map_err(std::io::Error::other)?
            .to_be_bytes(),
    )?;
    stream.write_all(bytes)
}

fn read_bytes_u16(stream: &mut impl Read, limit: usize) -> std::io::Result<Vec<u8>> {
    let size = usize::from(read_u16(stream)?);
    if size > limit {
        return Err(std::io::Error::other("length exceeds limit"));
    }
    let mut bytes = vec![0; size];
    stream.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn read_u16(stream: &mut impl Read) -> std::io::Result<u16> {
    let mut bytes = [0u8; 2];
    stream.read_exact(&mut bytes)?;
    Ok(u16::from_be_bytes(bytes))
}

fn read_u32(stream: &mut impl Read) -> std::io::Result<u32> {
    let mut bytes = [0u8; 4];
    stream.read_exact(&mut bytes)?;
    Ok(u32::from_be_bytes(bytes))
}

fn activation_token(port: u16) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{:x}-{:x}-{port:x}", std::process::id(), nanos)
}

fn format_state(state: &ActivationState) -> String {
    format!(
        "{STATE_MAGIC}\nport={}\npid={}\ntoken={}\n",
        state.port, state.process_id, state.token
    )
}

fn read_state(path: &Path) -> Result<ActivationState, ActivationError> {
    let file = File::open(path).map_err(|source| ActivationError::Io {
        operation: "read activation state",
        path: path.to_owned(),
        source,
    })?;
    let mut text = String::new();
    file.take(4_097)
        .read_to_string(&mut text)
        .map_err(|source| ActivationError::Io {
            operation: "decode activation state",
            path: path.to_owned(),
            source,
        })?;
    if text.len() > 4_096 {
        return Err(ActivationError::MalformedState);
    }
    let mut lines = text.lines();
    if lines.next() != Some(STATE_MAGIC) {
        return Err(ActivationError::MalformedState);
    }
    let mut port = None;
    let mut process_id = None;
    let mut token = None;
    for line in lines {
        if let Some(value) = line.strip_prefix("port=") {
            port = value.parse().ok();
        } else if let Some(value) = line.strip_prefix("pid=") {
            process_id = value.parse().ok();
        } else if let Some(value) = line.strip_prefix("token=") {
            token = Some(value.to_owned());
        }
    }
    match (port, process_id, token) {
        (Some(port), Some(process_id), Some(token))
            if port != 0 && !token.is_empty() && token.len() <= 512 =>
        {
            Ok(ActivationState {
                port,
                process_id,
                token,
            })
        }
        _ => Err(ActivationError::MalformedState),
    }
}

pub fn default_activation_state_path(application_id: &str) -> Option<PathBuf> {
    let file_name = format!("{application_id}.activation");
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
            .map(|path| path.join(application_id).join(file_name))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(PathBuf::from).map(|path| {
            path.join("Library")
                .join("Application Support")
                .join(application_id)
                .join(file_name)
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .map(|path| path.join(".local").join("state"))
            })
            .map(|path| path.join(application_id).join(file_name))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        let _ = file_name;
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsFileAssociation {
    pub extension: &'static str,
    pub prog_id: &'static str,
    pub description: &'static str,
    pub kind: DesktopFileKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsAssociationPlan {
    pub executable: PathBuf,
    pub associations: Vec<WindowsFileAssociation>,
}

impl WindowsAssociationPlan {
    pub fn command(&self) -> String {
        format!(
            "\"{}\" -open \"%1\"",
            self.executable.display().to_string().replace('"', "\\\"")
        )
    }

    /// Produces importable HKCU registry data without applying it.
    pub fn registry_file(&self) -> String {
        let mut output = "Windows Registry Editor Version 5.00\r\n\r\n".to_owned();
        let command = registry_escape(&self.command());
        let icon = registry_escape(&format!("\"{}\",0", self.executable.display()));
        for association in &self.associations {
            output.push_str(&format!(
                "[HKEY_CURRENT_USER\\Software\\Classes\\{}]\r\n@=\"{}\"\r\n\r\n",
                association.extension, association.prog_id
            ));
            output.push_str(&format!(
                "[HKEY_CURRENT_USER\\Software\\Classes\\{}]\r\n@=\"{}\"\r\n\r\n",
                association.prog_id,
                registry_escape(association.description)
            ));
            output.push_str(&format!(
                "[HKEY_CURRENT_USER\\Software\\Classes\\{}\\DefaultIcon]\r\n@=\"{}\"\r\n\r\n",
                association.prog_id, icon
            ));
            output.push_str(&format!(
                "[HKEY_CURRENT_USER\\Software\\Classes\\{}\\shell\\open\\command]\r\n@=\"{}\"\r\n\r\n",
                association.prog_id, command
            ));
        }
        output
    }
}

pub fn windows_association_plan(executable: impl Into<PathBuf>) -> WindowsAssociationPlan {
    WindowsAssociationPlan {
        executable: executable.into(),
        associations: vec![
            association(
                ".sh3d",
                "SweetHome3D.Home",
                "Sweet Home 3D home",
                DesktopFileKind::Home,
            ),
            association(
                ".sh3x",
                "SweetHome3D.HomeXml",
                "Sweet Home 3D XML home",
                DesktopFileKind::Home,
            ),
            association(
                ".sh3f",
                "SweetHome3D.FurnitureLibrary",
                "Sweet Home 3D furniture library",
                DesktopFileKind::FurnitureLibrary,
            ),
            association(
                ".sh3t",
                "SweetHome3D.TexturesLibrary",
                "Sweet Home 3D textures library",
                DesktopFileKind::TexturesLibrary,
            ),
            association(
                ".sh3l",
                "SweetHome3D.LanguageLibrary",
                "Sweet Home 3D language library",
                DesktopFileKind::LanguageLibrary,
            ),
            association(
                ".sh3p",
                "SweetHome3D.Plugin",
                "Sweet Home 3D plug-in",
                DesktopFileKind::Plugin,
            ),
        ],
    }
}

const fn association(
    extension: &'static str,
    prog_id: &'static str,
    description: &'static str,
    kind: DesktopFileKind,
) -> WindowsFileAssociation {
    WindowsFileAssociation {
        extension,
        prog_id,
        description,
        kind,
    }
}

fn registry_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_popup_regions_clip_to_viewport_and_round_outward_at_high_dpi() {
        let bounds = WindowRect::new(100.0, 200.0, 300.0, 150.0);
        assert_eq!(
            embedded_exclusion_rects(
                bounds,
                1.5,
                &[
                    WindowRect::new(90.0, 210.5, 40.0, 20.0),
                    WindowRect::new(390.0, 340.0, 30.0, 30.0),
                    WindowRect::new(0.0, 0.0, 10.0, 10.0),
                ]
            ),
            [[0, 15, 45, 46], [435, 210, 450, 225]]
        );
        assert!(embedded_exclusion_rects(bounds, 1.0, &[]).is_empty());
        assert!(embedded_exclusion_rects(bounds, f32::NAN, &[bounds]).is_empty());
    }

    #[test]
    fn a_window_region_never_rounds_past_a_lens() {
        // The 3D card's own radius on a comfortable viewport.
        assert_eq!(rounded_region_radius(800, 600, 7), 7);
        // A viewport thinner than twice the radius clamps to a stadium.
        assert_eq!(rounded_region_radius(800, 10, 7), 5);
        assert_eq!(rounded_region_radius(9, 600, 7), 4);
        // No rounding is a legitimate request, and so is a degenerate window.
        assert_eq!(rounded_region_radius(800, 600, 0), 0);
        assert_eq!(rounded_region_radius(800, 600, -3), 0);
        assert_eq!(rounded_region_radius(0, 0, 7), 0);
        assert_eq!(rounded_region_radius(-4, -4, 7), 0);
    }

    #[test]
    fn java_visibility_rule_uses_full_screen_bounds_and_exact_ten_percent() {
        let screens = [
            WindowRect::new(0.0, 0.0, 1_920.0, 1_080.0),
            WindowRect::new(-1_280.0, 0.0, 1_280.0, 1_024.0),
        ];
        assert!(rectangle_partially_visible(
            WindowRect::new(-10.0, 0.0, 100.0, 100.0),
            &screens
        ));
        assert!(!rectangle_partially_visible(
            WindowRect::new(1_910.01, 0.0, 100.0, 100.0),
            &screens
        ));
        assert!(rectangle_partially_visible(
            WindowRect::new(1_910.0, 0.0, 100.0, 100.0),
            &screens
        ));
        assert!(!rectangle_partially_visible(
            WindowRect::new(4_000.0, 4_000.0, 100.0, 100.0),
            &screens
        ));
        assert!(rectangle_partially_visible(
            WindowRect::new(100.0, 100.0, 0.0, 600.0),
            &screens
        ));
    }

    #[cfg(windows)]
    #[test]
    fn windows_screen_smoke_enumerates_full_graphics_bounds() {
        let screens = system_screen_bounds();
        assert!(!screens.is_empty());
        assert!(screens.iter().all(|screen| screen.is_valid()));
    }

    #[test]
    fn source_launch_contract_and_supported_extensions_are_preserved() {
        assert_eq!(
            parse_launch_args([OsString::from("house.sh3d")]),
            LaunchRequest::Open(OpenFileRequest {
                path: "house.sh3d".into(),
                kind: DesktopFileKind::Home,
            })
        );
        assert_eq!(
            parse_launch_args([OsString::from("-open"), OsString::from("tools.sh3p")]),
            LaunchRequest::Open(OpenFileRequest {
                path: "tools.sh3p".into(),
                kind: DesktopFileKind::Plugin,
            })
        );
        assert_eq!(
            parse_launch_args([OsString::from("-open")]),
            LaunchRequest::ShowDefault
        );
        assert_eq!(
            parse_launch_args([
                OsString::from("-open"),
                OsString::from("one.sh3d"),
                OsString::from("two.sh3d"),
            ]),
            LaunchRequest::ShowDefault
        );
        assert_eq!(
            classify_file(Path::new("LIBRARY.SH3F")),
            DesktopFileKind::FurnitureLibrary
        );
    }

    #[test]
    fn loopback_single_instance_forwards_unicode_and_spaced_open_path() {
        let directory = tempfile::tempdir().unwrap();
        let state = directory.path().join("activation.state");
        let server = match start_or_forward_single_instance(
            &state,
            Vec::<OsString>::new(),
            ActivationLimits::default(),
        )
        .unwrap()
        {
            SingleInstanceOutcome::Primary(server) => server,
            SingleInstanceOutcome::Forwarded => panic!("first process must be primary"),
        };
        let arguments = vec![
            OsString::from("-open"),
            OsString::from(r"C:\Homes\Maison été.sh3d"),
        ];
        assert!(matches!(
            start_or_forward_single_instance(
                &state,
                arguments.clone(),
                ActivationLimits::default()
            )
            .unwrap(),
            SingleInstanceOutcome::Forwarded
        ));
        let activation = server.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(activation.arguments, arguments);
        assert_eq!(
            activation.request,
            LaunchRequest::Open(OpenFileRequest {
                path: PathBuf::from(r"C:\Homes\Maison été.sh3d"),
                kind: DesktopFileKind::Home,
            })
        );
        drop(server);
        assert!(!state.exists());
    }

    #[test]
    fn stale_state_is_recovered_after_bounded_startup_wait() {
        let directory = tempfile::tempdir().unwrap();
        let state = directory.path().join("activation.state");
        std::fs::write(&state, "invalid").unwrap();
        let limits = ActivationLimits {
            startup_wait: Duration::from_millis(20),
            connect_timeout: Duration::from_millis(10),
            ..ActivationLimits::default()
        };
        let outcome =
            start_or_forward_single_instance(&state, Vec::<OsString>::new(), limits).unwrap();
        assert!(matches!(outcome, SingleInstanceOutcome::Primary(_)));
    }

    #[test]
    fn windows_association_plan_uses_original_open_contract_for_every_type() {
        let plan = windows_association_plan(PathBuf::from(
            r"C:\Program Files\Sweet Home 3D\SweetHome3D.exe",
        ));
        assert_eq!(plan.associations.len(), 6);
        assert_eq!(
            plan.command(),
            r#""C:\Program Files\Sweet Home 3D\SweetHome3D.exe" -open "%1""#
        );
        let registry = plan.registry_file();
        assert!(registry.contains("HKEY_CURRENT_USER\\Software\\Classes\\.sh3p"));
        assert!(registry.contains("-open \\\"%1\\\""));
        assert!(!registry.contains("HKEY_LOCAL_MACHINE"));
    }

    #[test]
    fn java_source_evidence_for_open_and_single_instance_is_pinned() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let source = std::fs::read_to_string(root.join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/SweetHome3D.java",
        ))
        .unwrap();
        for fragment in [
            "args = new String [] {\"-open\", args [0]}",
            "args.length == 2 && args [0].equals(\"-open\")",
            "ContentManager.ContentType.PLUGIN",
            "new ServerSocket(0, 0, InetAddress.getByName(\"127.0.0.1\"))",
            "StandaloneSingleInstanceService.callSingleInstanceServer(args, getClass())",
        ] {
            assert!(
                source.contains(fragment),
                "missing source fragment {fragment}"
            );
        }
        let rust_main =
            std::fs::read_to_string(root.join("rust/crates/sh3d-app/src/main.rs")).unwrap();
        assert!(rust_main.contains("sh3d_platform::parse_process_args(std::env::args_os())"));
        assert!(
            rust_main.contains("request.kind == sh3d_platform::DesktopFileKind::Home"),
            "the desktop entry point must not treat -open or library archives as home files"
        );
    }
}
