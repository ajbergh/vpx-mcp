//! Minimal Win32 entry points for the CLI-only player tooling (R1–R3 of the
//! conversion workflow).
//!
//! The crate has no `winapi`/`windows` dependency, so the handful of kernel32,
//! user32 and gdi32 functions the log reader, the window capture and the player
//! session need are declared here, guarded by `#[cfg(windows)]` and stubbed
//! elsewhere. Nothing in this module is reachable from the MCP server: only
//! `--player-log`, `--window-capture` and `--player-session` call it, and the
//! server never launches the player.
#![allow(non_snake_case, clippy::upper_case_acronyms)]

/// True while a process with this id is running.
pub fn process_alive(pid: u32) -> bool {
    imp::process_alive(pid)
}

/// A visible top-level window owned by a process.
#[derive(Debug, Clone)]
pub struct WindowInfo {
    /// Window handle.
    pub handle: isize,
    /// Window rectangle `[left, top, right, bottom]` in screen pixels.
    pub rect: [i64; 4],
    /// Window title.
    pub title: String,
}

/// Primary screen rectangle `[left, top, right, bottom]`.
pub fn desktop_rect() -> [i64; 4] {
    imp::desktop_rect()
}

/// Largest visible top-level window of a process, resolved by pid.
pub fn find_window(pid: u32) -> Option<WindowInfo> {
    imp::find_window(pid)
}

/// Finds the player's largest top-level window, preferring a visible window
/// and falling back to a hidden one. Used by post-hide background steps
/// (`wait_window`, window capture, WM_CLOSE) where the window was intentionally
/// hidden by this process.
pub fn find_window_any(pid: u32) -> Option<WindowInfo> {
    find_window(pid).or_else(|| find_window_including_hidden(pid))
}

/// Finds the player's largest top-level window including hidden windows.
pub fn find_window_including_hidden(pid: u32) -> Option<WindowInfo> {
    imp::find_window_including_hidden(pid)
}

/// Lists top-level windows of a process, optionally including hidden ones.
pub fn find_windows(pid: u32, include_hidden: bool) -> Vec<WindowInfo> {
    imp::find_windows(pid, include_hidden)
}

/// Brings a window to the foreground.
pub fn focus_window(handle: isize) -> bool {
    imp::focus_window(handle)
}

/// Hides a top-level window without activating or focusing it.
pub fn hide_window(handle: isize) -> bool {
    imp::hide_window(handle)
}

/// Sends one keyboard scancode press or release through `SendInput`.
pub fn send_scancode(scancode: u16, key_up: bool) -> anyhow::Result<()> {
    imp::send_scancode(scancode, key_up)
}

/// Posts one keyboard scancode press or release to a window with
/// `PostMessage` (`WM_KEYDOWN` / `WM_KEYUP`). The window does not need to be
/// foreground, and this does not activate it; delivery is not guaranteed.
pub fn post_key_scancode(handle: isize, scancode: u16, key_up: bool) -> anyhow::Result<()> {
    imp::post_key_scancode(handle, scancode, key_up)
}

/// Posts `WM_CLOSE` to a window so the player can shut down gracefully and
/// commit NVRAM.
pub fn close_window(handle: isize) -> anyhow::Result<()> {
    imp::close_window(handle)
}

/// A region of the screen captured as RGBA pixels, top-down.
#[derive(Debug, Clone)]
pub struct CapturedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Copies a screen rectangle into a buffer with `BitBlt` + `GetDIBits`.
pub fn capture_rect(rect: [i64; 4]) -> anyhow::Result<CapturedImage> {
    imp::capture_rect(rect)
}

/// Atomically replaces `target` with `source` on the same filesystem.
pub fn replace_file(source: &std::path::Path, target: &std::path::Path) -> anyhow::Result<()> {
    imp::replace_file(source, target)
}

#[cfg(windows)]
mod imp {
    use anyhow::{Context, Result, bail};
    use std::ffi::c_void;

    type Handle = *mut c_void;

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const SM_CXSCREEN: i32 = 0;
    const SM_CYSCREEN: i32 = 1;
    const SRCCOPY: u32 = 0x00CC_0020;
    const BI_RGB: u32 = 0;
    const DIB_RGB_COLORS: u32 = 0;
    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const KEYEVENTF_SCANCODE: u32 = 0x0008;
    const WM_CLOSE: u32 = 0x0010;
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_KEYUP: u32 = 0x0101;
    const MAPVK_VSC_TO_VK_EX: u32 = 3;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeybdInput {
        wVk: u16,
        wScan: u16,
        dwFlags: u32,
        time: u32,
        dwExtraInfo: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MouseInput {
        dx: i32,
        dy: i32,
        mouseData: u32,
        dwFlags: u32,
        time: u32,
        dwExtraInfo: usize,
    }

    #[repr(C)]
    union InputUnion {
        ki: KeybdInput,
        mi: MouseInput,
    }

    #[repr(C)]
    struct Input {
        r#type: u32,
        u: InputUnion,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        biSize: u32,
        biWidth: i32,
        biHeight: i32,
        biPlanes: u16,
        biBitCount: u16,
        biCompression: u32,
        biSizeImage: u32,
        biXPelsPerMeter: i32,
        biYPelsPerMeter: i32,
        biClrUsed: u32,
        biClrImportant: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [u32; 1],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn GetExitCodeProcess(process: Handle, code: *mut u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
        fn EnumWindows(
            callback: unsafe extern "system" fn(isize, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn IsWindowVisible(window: isize) -> i32;
        fn GetWindowThreadProcessId(window: isize, pid: *mut u32) -> u32;
        fn GetWindowRect(window: isize, rect: *mut Rect) -> i32;
        fn GetWindowTextW(window: isize, text: *mut u16, count: i32) -> i32;
        fn SetForegroundWindow(window: isize) -> i32;
        fn ShowWindow(window: isize, command: i32) -> i32;
        fn GetDC(window: isize) -> isize;
        fn ReleaseDC(window: isize, dc: isize) -> i32;
        fn SendInput(count: u32, inputs: *mut Input, size: i32) -> u32;
        fn PostMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> i32;
        fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(dc: isize) -> isize;
        fn CreateCompatibleBitmap(dc: isize, width: i32, height: i32) -> isize;
        fn SelectObject(dc: isize, object: isize) -> isize;
        fn BitBlt(
            target: isize,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            source: isize,
            source_x: i32,
            source_y: i32,
            operation: u32,
        ) -> i32;
        fn GetDIBits(
            dc: isize,
            bitmap: isize,
            start: u32,
            lines: u32,
            bits: *mut c_void,
            info: *mut c_void,
            usage: u32,
        ) -> i32;
        fn DeleteObject(object: isize) -> i32;
        fn DeleteDC(dc: isize) -> i32;
    }

    pub fn process_alive(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        // SAFETY: the handle is only used for the two calls below and closed.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == STILL_ACTIVE
        }
    }

    pub fn desktop_rect() -> [i64; 4] {
        // SAFETY: two constant-index queries, no pointers.
        unsafe {
            [
                0,
                0,
                i64::from(GetSystemMetrics(SM_CXSCREEN)),
                i64::from(GetSystemMetrics(SM_CYSCREEN)),
            ]
        }
    }

    struct EnumState {
        pid: u32,
        include_hidden: bool,
        windows: Vec<super::WindowInfo>,
    }

    unsafe extern "system" fn collect(window: isize, lparam: isize) -> i32 {
        // SAFETY: `lparam` is the `EnumState` pointer passed by `find_window`
        // and lives for the duration of `EnumWindows`; every other call takes
        // the window handle `EnumWindows` supplied.
        unsafe {
            let state = &mut *(lparam as *mut EnumState);
            if !state.include_hidden && IsWindowVisible(window) == 0 {
                return 1;
            }
            let mut owner = 0u32;
            GetWindowThreadProcessId(window, &mut owner);
            if owner != state.pid {
                return 1;
            }
            let mut rect = Rect::default();
            if GetWindowRect(window, &mut rect) == 0 {
                return 1;
            }
            if rect.right - rect.left < 64 || rect.bottom - rect.top < 64 {
                return 1;
            }
            let mut buffer = [0u16; 256];
            let length = GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32);
            let title = String::from_utf16_lossy(&buffer[..length.max(0) as usize]);
            state.windows.push(super::WindowInfo {
                handle: window,
                rect: [
                    i64::from(rect.left),
                    i64::from(rect.top),
                    i64::from(rect.right),
                    i64::from(rect.bottom),
                ],
                title,
            });
        }
        1
    }

    pub fn find_windows(pid: u32, include_hidden: bool) -> Vec<super::WindowInfo> {
        if pid == 0 {
            return Vec::new();
        }
        let mut state = EnumState {
            pid,
            include_hidden,
            windows: Vec::new(),
        };
        // SAFETY: the state pointer stays valid until `EnumWindows` returns and
        // the callback only writes into it.
        unsafe { EnumWindows(collect, &mut state as *mut EnumState as isize) };
        state.windows
    }

    fn find_window_filtered(pid: u32, include_hidden: bool) -> Option<super::WindowInfo> {
        find_windows(pid, include_hidden)
            .into_iter()
            .max_by_key(|window| {
                (window.rect[2] - window.rect[0]) * (window.rect[3] - window.rect[1])
            })
    }

    pub fn find_window(pid: u32) -> Option<super::WindowInfo> {
        find_window_filtered(pid, false)
    }

    pub fn find_window_including_hidden(pid: u32) -> Option<super::WindowInfo> {
        find_window_filtered(pid, true)
    }

    pub fn focus_window(handle: isize) -> bool {
        // SAFETY: the handle comes from `find_window`; it is not owned here.
        unsafe { ShowWindow(handle, 5) != 0 && SetForegroundWindow(handle) != 0 }
    }

    pub fn hide_window(handle: isize) -> bool {
        // SAFETY: the handle comes from `find_window`; it is not owned here.
        unsafe {
            ShowWindow(handle, 0);
            IsWindowVisible(handle) == 0
        }
    }

    pub fn replace_file(source: &std::path::Path, target: &std::path::Path) -> Result<()> {
        use std::os::windows::ffi::OsStrExt;
        let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
        let target: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
        let result = unsafe {
            MoveFileExW(
                source.as_ptr(),
                target.as_ptr(),
                0x0000_0001 | 0x0000_0008,
            )
        };
        if result == 0 {
            return Err(std::io::Error::last_os_error())
                .context("MoveFileExW failed to replace the target file");
        }
        Ok(())
    }

    pub fn send_scancode(scancode: u16, key_up: bool) -> Result<()> {
        let mut flags = KEYEVENTF_SCANCODE;
        if key_up {
            flags |= KEYEVENTF_KEYUP;
        }
        let mut input = Input {
            r#type: INPUT_KEYBOARD,
            u: InputUnion {
                ki: KeybdInput {
                    wVk: 0,
                    wScan: scancode,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        // SAFETY: one well-formed INPUT struct whose size is passed explicitly.
        let sent = unsafe { SendInput(1, &mut input, std::mem::size_of::<Input>() as i32) };
        if sent != 1 {
            bail!("SendInput did not accept scancode {scancode}");
        }
        Ok(())
    }

    /// LPARAM for `WM_KEYDOWN` / `WM_KEYUP`: scan code in bits 16-23 and the
    /// previous/transition bits set on release.
    fn key_lparam(scancode: u16, key_up: bool) -> isize {
        let mut lparam = 1isize | (((scancode & 0xFF) as isize) << 16);
        if key_up {
            lparam |= (1isize << 30) | (1isize << 31);
        }
        lparam
    }

    fn virtual_key_for_scancode(scancode: u16) -> Result<u32> {
        // SAFETY: `MapVirtualKeyW` reads the keyboard layout and has no
        // pointer arguments.
        let virtual_key = unsafe { MapVirtualKeyW(u32::from(scancode), MAPVK_VSC_TO_VK_EX) };
        if virtual_key == 0 {
            bail!("no virtual-key mapping for scancode {scancode:#04x}");
        }
        Ok(virtual_key)
    }

    pub fn post_key_scancode(handle: isize, scancode: u16, key_up: bool) -> Result<()> {
        if handle == 0 {
            bail!("PostMessage key delivery needs a player window handle");
        }
        let virtual_key = virtual_key_for_scancode(scancode)?;
        let message = if key_up { WM_KEYUP } else { WM_KEYDOWN };
        let lparam = key_lparam(scancode, key_up);
        // SAFETY: `PostMessageW` copies the message parameters into the target
        // thread queue; the handle is not owned here.
        let sent = unsafe { PostMessageW(handle, message, virtual_key as usize, lparam) };
        if sent == 0 {
            bail!("PostMessageW did not accept scancode {scancode:#04x} for the player window");
        }
        Ok(())
    }

    pub fn close_window(handle: isize) -> Result<()> {
        if handle == 0 {
            bail!("cannot send WM_CLOSE: no player window handle");
        }
        // SAFETY: `PostMessageW` only queues the close request to the window;
        // the handle is not owned here.
        let sent = unsafe { PostMessageW(handle, WM_CLOSE, 0, 0) };
        if sent == 0 {
            bail!("PostMessageW(WM_CLOSE) was refused for the player window");
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn key_lparam_carries_the_scancode_and_release_bits() {
            assert_eq!(key_lparam(0x04, false), 0x0004_0001);
            assert_eq!(
                key_lparam(0x04, true),
                0x0004_0001 | (1isize << 30) | (1isize << 31)
            );
            assert_eq!(
                key_lparam(0x01E, false),
                0x001E_0001,
                "bits above the scan code byte must not leak into lParam"
            );
        }

        #[test]
        fn postmessage_maps_scancodes_to_virtual_keys() {
            assert_eq!(MAPVK_VSC_TO_VK_EX, 3, "MAPVK_VSC_TO_VK_EX is mode 3");
            assert_eq!(virtual_key_for_scancode(0x1E).unwrap(), 0x41, "scancode A");
            assert_eq!(virtual_key_for_scancode(0x02).unwrap(), 0x31, "scancode 1");
        }
    }

    pub fn capture_rect(rect: [i64; 4]) -> Result<super::CapturedImage> {
        let width = rect[2] - rect[0];
        let height = rect[3] - rect[1];
        if width <= 0 || height <= 0 {
            bail!("the capture region is empty");
        }
        if width > 16_384 || height > 16_384 {
            bail!("the capture region is larger than 16384 pixels");
        }
        let width_i32 = width as i32;
        let height_i32 = height as i32;
        // SAFETY: every handle taken here is released before returning and the
        // pixel buffer is sized from the validated region.
        unsafe {
            let screen = GetDC(0);
            if screen == 0 {
                bail!("GetDC failed: no screen device context");
            }
            let memory = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, width_i32, height_i32);
            let previous = SelectObject(memory, bitmap);
            let copied = BitBlt(
                memory,
                0,
                0,
                width_i32,
                height_i32,
                screen,
                rect[0] as i32,
                rect[1] as i32,
                SRCCOPY,
            );
            let mut info = BitmapInfo {
                header: BitmapInfoHeader {
                    biSize: std::mem::size_of::<BitmapInfoHeader>() as u32,
                    biWidth: width_i32,
                    // A negative height asks for top-down rows.
                    biHeight: -height_i32,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                colors: [0],
            };
            let mut pixels = vec![0u8; width as usize * height as usize * 4];
            let lines = GetDIBits(
                memory,
                bitmap,
                0,
                height as u32,
                pixels.as_mut_ptr() as *mut c_void,
                &mut info as *mut BitmapInfo as *mut c_void,
                DIB_RGB_COLORS,
            );
            SelectObject(memory, previous);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(0, screen);
            if copied == 0 {
                bail!("BitBlt failed: the screen region could not be copied");
            }
            if lines == 0 {
                bail!("GetDIBits failed: the captured bitmap could not be read");
            }
            // GDI stores 32-bit pixels as BGRA; the PNG encoder wants RGBA.
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            Ok(super::CapturedImage {
                width: width as u32,
                height: height as u32,
                rgba: pixels,
            })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use anyhow::{Context, Result, bail};

    /// Elsewhere the process check is not made; a follow loop then runs to its
    /// timeout instead of stopping on process exit.
    pub fn process_alive(_pid: u32) -> bool {
        true
    }

    pub fn desktop_rect() -> [i64; 4] {
        [0, 0, 0, 0]
    }

    pub fn find_window(_pid: u32) -> Option<super::WindowInfo> {
        None
    }

    pub fn find_window_including_hidden(_pid: u32) -> Option<super::WindowInfo> {
        None
    }

    pub fn find_windows(_pid: u32, _include_hidden: bool) -> Vec<super::WindowInfo> {
        Vec::new()
    }

    pub fn focus_window(_handle: isize) -> bool {
        false
    }

    pub fn hide_window(_handle: isize) -> bool {
        false
    }

    pub fn send_scancode(_scancode: u16, _key_up: bool) -> Result<()> {
        bail!("key injection is only implemented on Windows")
    }

    pub fn post_key_scancode(_handle: isize, _scancode: u16, _key_up: bool) -> Result<()> {
        bail!("PostMessage key delivery is only implemented on Windows")
    }

    pub fn close_window(_handle: isize) -> Result<()> {
        bail!("window close is only implemented on Windows")
    }

    pub fn capture_rect(_rect: [i64; 4]) -> Result<super::CapturedImage> {
        bail!("screen capture is only implemented on Windows")
    }

    pub fn replace_file(source: &std::path::Path, target: &std::path::Path) -> Result<()> {
        std::fs::rename(source, target)
            .with_context(|| format!("Cannot replace {}", target.display()))
    }
}
