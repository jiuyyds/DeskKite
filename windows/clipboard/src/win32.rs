use std::cell::RefCell;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{copy_nonoverlapping, null, null_mut};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tracing::{debug, warn};
use windows_sys::Win32::Foundation::{
    GlobalFree, BOOL, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, RemoveClipboardFormatListener, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
};
use windows_sys::Win32::UI::Shell::{DragQueryFileW, DROPFILES, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, PostMessageW,
    PostQuitMessage, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WM_CLIPBOARDUPDATE,
    WM_CLOSE, WM_DESTROY, WNDCLASSW,
};

use crate::image_codec::{dib_to_png, png_dimensions};
use crate::{sha256_tagged, LocalClipboardItem, MAX_IMAGE_PNG_BYTES, MAX_TEXT_BYTES};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const DROPEFFECT_COPY: u32 = 1;

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn cf_png() -> u32 {
    static FMT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *FMT.get_or_init(|| {
        let name = to_wide_null("PNG");
        unsafe { RegisterClipboardFormatW(name.as_ptr()) }
    })
}

fn cf_preferred_drop_effect() -> u32 {
    static FMT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *FMT.get_or_init(|| {
        let name = to_wide_null("Preferred DropEffect");
        unsafe { RegisterClipboardFormatW(name.as_ptr()) }
    })
}

/// Prevents echo loops when our sync engine writes remote clipboard content locally.
#[derive(Debug, Default)]
pub struct EchoSuppressor {
    inner: Mutex<SuppressState>,
}

#[derive(Debug, Default)]
struct SuppressState {
    last_written_seq: Option<u32>,
    last_written_hash: Option<String>,
    last_written_at: Option<Instant>,
}

impl EchoSuppressor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_local_write(&self, seq: u32, hash: String) {
        if let Ok(mut g) = self.inner.lock() {
            g.last_written_seq = Some(seq);
            g.last_written_hash = Some(hash);
            g.last_written_at = Some(Instant::now());
        }
    }

    pub fn should_ignore_seq(&self, seq: u32) -> bool {
        if let Ok(g) = self.inner.lock() {
            if g.last_written_seq == Some(seq) {
                return true;
            }
        }
        false
    }

    pub fn should_ignore_hash(&self, hash: &str) -> bool {
        if let Ok(g) = self.inner.lock() {
            if g.last_written_hash.as_deref() == Some(hash) {
                if let Some(at) = g.last_written_at {
                    if at.elapsed() < Duration::from_secs(5) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn open_clipboard_retry() -> Result<ClipboardGuard, String> {
    for attempt in 0..8 {
        if unsafe { OpenClipboard(null_mut()) } != 0 {
            return Ok(ClipboardGuard);
        }
        if attempt < 7 {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    Err("OpenClipboard failed after retries (clipboard busy)".to_string())
}

pub fn clipboard_sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

unsafe fn read_hglobal_bytes(handle: HANDLE) -> Option<Vec<u8>> {
    if handle.is_null() {
        return None;
    }
    let hglobal = handle as HGLOBAL;
    let size = GlobalSize(hglobal);
    if size == 0 {
        return None;
    }
    let ptr = GlobalLock(hglobal) as *const u8;
    if ptr.is_null() {
        return None;
    }
    let slice = std::slice::from_raw_parts(ptr, size);
    let out = slice.to_vec();
    let _ = GlobalUnlock(hglobal);
    Some(out)
}

unsafe fn alloc_hglobal_bytes(data: &[u8]) -> Result<HGLOBAL, String> {
    let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, data.len());
    if hmem.is_null() {
        return Err("GlobalAlloc failed".to_string());
    }
    let dst = GlobalLock(hmem) as *mut u8;
    if dst.is_null() {
        let _ = GlobalFree(hmem);
        return Err("GlobalLock failed".to_string());
    }
    copy_nonoverlapping(data.as_ptr(), dst, data.len());
    let _ = GlobalUnlock(hmem);
    Ok(hmem)
}

fn is_path_inside(path: &Path, root: &Path) -> bool {
    let p_str = path.to_string_lossy().to_ascii_lowercase();
    let r_str = root.to_string_lossy().to_ascii_lowercase();
    !r_str.is_empty() && p_str.starts_with(&r_str)
}

/// Reads the current Windows clipboard snapshot using smart format precedence:
/// 1. `CF_HDROP` (without `CF_DIB`): Explorer files & folders.
/// 2. `CF_UNICODETEXT`: Plain text (including Excel cells which also publish a preview DIB).
/// 3. `"PNG"` or `CF_DIB`: Screenshots & images (including WeChat `CF_HDROP` + `CF_DIB` copies).
pub fn read_clipboard_snapshot(staging_root: &Path) -> Result<Option<LocalClipboardItem>, String> {
    let _guard = open_clipboard_retry()?;

    let has_hdrop = unsafe { IsClipboardFormatAvailable(CF_HDROP) } != 0;
    let has_text = unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } != 0;
    let has_dib = unsafe { IsClipboardFormatAvailable(CF_DIB) } != 0;
    let png_fmt = cf_png();
    let has_png = png_fmt != 0 && unsafe { IsClipboardFormatAvailable(png_fmt) } != 0;

    // 1. Files & Folders (Explorer copy: CF_HDROP without CF_DIB)
    if has_hdrop && !has_dib {
        let handle = unsafe { GetClipboardData(CF_HDROP) };
        if !handle.is_null() {
            let hdrop = handle as HDROP;
            let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, null_mut(), 0) };
            if count > 0 {
                let mut paths = Vec::with_capacity(count as usize);
                for idx in 0..count {
                    let len = unsafe { DragQueryFileW(hdrop, idx, null_mut(), 0) };
                    if len == 0 {
                        continue;
                    }
                    let mut buf = vec![0u16; len as usize + 1];
                    let written = unsafe { DragQueryFileW(hdrop, idx, buf.as_mut_ptr(), len + 1) };
                    if written > 0 {
                        let os = OsString::from_wide(&buf[..written as usize]);
                        let p = PathBuf::from(os);
                        if is_path_inside(&p, staging_root) {
                            // Own staged incoming file -> do not echo back!
                            return Ok(None);
                        }
                        if p.exists() {
                            paths.push(p);
                        }
                    }
                }
                if !paths.is_empty() {
                    let mut sig = String::new();
                    for p in &paths {
                        sig.push_str(&p.to_string_lossy());
                        sig.push('\n');
                    }
                    let hash = sha256_tagged("hdrop", sig.as_bytes());
                    return Ok(Some(LocalClipboardItem::Files { hash, paths }));
                }
            }
        }
    }

    // 2. Unicode Text (prioritized over DIB so Excel/Word cell copies stay text)
    if has_text {
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
        if let Some(raw) = unsafe { read_hglobal_bytes(handle) } {
            let u16_len = raw.len() / 2;
            let mut units = Vec::with_capacity(u16_len);
            for chunk in raw.chunks_exact(2) {
                let u = u16::from_le_bytes([chunk[0], chunk[1]]);
                if u == 0 {
                    break;
                }
                units.push(u);
            }
            if !units.is_empty() {
                let text = String::from_utf16_lossy(&units);
                if !text.is_empty() && text.len() <= MAX_TEXT_BYTES {
                    let hash = sha256_tagged("text", text.as_bytes());
                    return Ok(Some(LocalClipboardItem::Text { hash, text }));
                }
            }
        }
    }

    // 3. Images: prefer native "PNG" format directly (0 ms encode), fallback to CF_DIB -> PNG
    if has_png {
        let handle = unsafe { GetClipboardData(png_fmt) };
        if let Some(png_bytes) = unsafe { read_hglobal_bytes(handle) } {
            if !png_bytes.is_empty() && png_bytes.len() <= MAX_IMAGE_PNG_BYTES {
                if let Some((w, h)) = png_dimensions(&png_bytes) {
                    let hash = sha256_tagged("img", &png_bytes);
                    return Ok(Some(LocalClipboardItem::ImagePng {
                        hash,
                        png_bytes,
                        width: w,
                        height: h,
                    }));
                }
            }
        }
    }

    if has_dib {
        let handle = unsafe { GetClipboardData(CF_DIB) };
        if let Some(dib_bytes) = unsafe { read_hglobal_bytes(handle) } {
            // Drop clipboard lock BEFORE CPU-bound PNG compression!
            drop(_guard);
            let (png_bytes, width, height) = dib_to_png(&dib_bytes)?;
            if !png_bytes.is_empty() && png_bytes.len() <= MAX_IMAGE_PNG_BYTES {
                let hash = sha256_tagged("img", &png_bytes);
                return Ok(Some(LocalClipboardItem::ImagePng {
                    hash,
                    png_bytes,
                    width,
                    height,
                }));
            }
        }
    }

    Ok(None)
}

/// Writes UTF-8 text as Windows `CF_UNICODETEXT` and returns the resulting clipboard sequence number.
pub fn write_text_to_clipboard(text: &str) -> Result<u32, String> {
    let wide = to_wide_null(text);
    let byte_slice =
        unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
    let _guard = open_clipboard_retry()?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err("EmptyClipboard failed".to_string());
    }
    let hmem = unsafe { alloc_hglobal_bytes(byte_slice)? };
    let placed = unsafe { SetClipboardData(CF_UNICODETEXT, hmem as HANDLE) };
    if placed.is_null() {
        unsafe {
            let _ = GlobalFree(hmem);
        }
        return Err("SetClipboardData(CF_UNICODETEXT) failed".to_string());
    }
    Ok(clipboard_sequence_number())
}

/// Writes BOTH `CF_DIB` and registered `"PNG"` formats atomically so legacy Win32 apps
/// (Paint, Word) and modern apps with alpha transparency (WeChat, QQ, Chrome, Photoshop) all paste cleanly.
pub fn write_image_to_clipboard(png_bytes: &[u8], dib_bytes: &[u8]) -> Result<u32, String> {
    let _guard = open_clipboard_retry()?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err("EmptyClipboard failed".to_string());
    }

    let h_dib = unsafe { alloc_hglobal_bytes(dib_bytes)? };
    if unsafe { SetClipboardData(CF_DIB, h_dib as HANDLE) }.is_null() {
        unsafe {
            let _ = GlobalFree(h_dib);
        }
        return Err("SetClipboardData(CF_DIB) failed".to_string());
    }

    let png_fmt = cf_png();
    if png_fmt != 0 {
        if let Ok(h_png) = unsafe { alloc_hglobal_bytes(png_bytes) } {
            if unsafe { SetClipboardData(png_fmt, h_png as HANDLE) }.is_null() {
                unsafe {
                    let _ = GlobalFree(h_png);
                }
            }
        }
    }

    Ok(clipboard_sequence_number())
}

/// Writes staged physical file/folder paths as native Windows `CF_HDROP` plus
/// `Preferred DropEffect = DROPEFFECT_COPY` so Explorer/WeChat/QQ/Chrome paste cleanly.
pub fn write_files_to_clipboard(paths: &[PathBuf]) -> Result<u32, String> {
    if paths.is_empty() {
        return Err("cannot write empty file list to clipboard".to_string());
    }

    let mut wide_paths: Vec<u16> = Vec::new();
    for p in paths {
        wide_paths.extend(p.as_os_str().encode_wide());
        wide_paths.push(0);
    }
    wide_paths.push(0); // Double-null terminator required by DROPFILES

    let header_size = std::mem::size_of::<DROPFILES>();
    let total_bytes = header_size + wide_paths.len() * 2;
    let mut raw = vec![0u8; total_bytes];

    let drop_header = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: 0,
        fWide: 1,
    };
    unsafe {
        copy_nonoverlapping(
            &drop_header as *const DROPFILES as *const u8,
            raw.as_mut_ptr(),
            header_size,
        );
        copy_nonoverlapping(
            wide_paths.as_ptr() as *const u8,
            raw.as_mut_ptr().add(header_size),
            wide_paths.len() * 2,
        );
    }

    let _guard = open_clipboard_retry()?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err("EmptyClipboard failed".to_string());
    }

    let h_drop = unsafe { alloc_hglobal_bytes(&raw)? };
    if unsafe { SetClipboardData(CF_HDROP, h_drop as HANDLE) }.is_null() {
        unsafe {
            let _ = GlobalFree(h_drop);
        }
        return Err("SetClipboardData(CF_HDROP) failed".to_string());
    }

    // Explicitly mark DROPEFFECT_COPY so Explorer never tries to delete staging files
    let effect_fmt = cf_preferred_drop_effect();
    if effect_fmt != 0 {
        let effect_bytes = DROPEFFECT_COPY.to_le_bytes();
        if let Ok(h_eff) = unsafe { alloc_hglobal_bytes(&effect_bytes) } {
            if unsafe { SetClipboardData(effect_fmt, h_eff as HANDLE) }.is_null() {
                unsafe {
                    let _ = GlobalFree(h_eff);
                }
            }
        }
    }

    Ok(clipboard_sequence_number())
}

// --- Event-driven Win32 Clipboard Listener (HWND_MESSAGE + AddClipboardFormatListener) ---

thread_local! {
    static WATCHER_TX: RefCell<Option<(mpsc::UnboundedSender<u32>, Arc<EchoSuppressor>)>> =
        const { RefCell::new(None) };
}

unsafe extern "system" fn clipboard_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLIPBOARDUPDATE => {
            let seq = GetClipboardSequenceNumber();
            WATCHER_TX.with(|cell| {
                if let Some((ref tx, ref suppress)) = *cell.borrow() {
                    if !suppress.should_ignore_seq(seq) {
                        let _ = tx.send(seq);
                    }
                }
            });
            0
        }
        WM_CLOSE => {
            let _ = RemoveClipboardFormatListener(hwnd);
            let _ = DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub struct ClipboardWatcherHandle {
    hwnd_raw: usize,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for ClipboardWatcherHandle {
    fn drop(&mut self) {
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = PostMessageW(self.hwnd_raw as HWND, WM_CLOSE, 0, 0);
            }
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

static REGISTER_CLASS_ONCE: Once = Once::new();
const LISTENER_CLASS_NAME: &str = "SteedDeskClipboardListenerV1";

/// Spawns a zero-polling event-driven Win32 clipboard listener using `AddClipboardFormatListener`.
/// Emits raw clipboard sequence numbers on `seq_tx` whenever an external app changes the clipboard.
pub fn spawn_clipboard_watcher(
    suppress: Arc<EchoSuppressor>,
) -> Result<(ClipboardWatcherHandle, mpsc::UnboundedReceiver<u32>), String> {
    let (seq_tx, seq_rx) = mpsc::unbounded_channel::<u32>();
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<usize, String>>(1);

    let thread = std::thread::Builder::new()
        .name("steeddesk-clip-watch".to_string())
        .spawn(move || {
            let class_wide = to_wide_null(LISTENER_CLASS_NAME);
            let hinstance = unsafe { GetModuleHandleW(null()) };

            REGISTER_CLASS_ONCE.call_once(|| {
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(clipboard_wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinstance,
                    hIcon: null_mut(),
                    hCursor: null_mut(),
                    hbrBackground: null_mut(),
                    lpszMenuName: null(),
                    lpszClassName: class_wide.as_ptr(),
                };
                unsafe {
                    RegisterClassW(&wc);
                }
            });

            WATCHER_TX.with(|cell| {
                *cell.borrow_mut() = Some((seq_tx, suppress));
            });

            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class_wide.as_ptr(),
                    class_wide.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    null_mut(),
                    hinstance,
                    null(),
                )
            };
            if hwnd.is_null() {
                let _ = ready_tx.send(Err("CreateWindowExW(HWND_MESSAGE) failed".to_string()));
                WATCHER_TX.with(|cell| *cell.borrow_mut() = None);
                return;
            }

            let added: BOOL = unsafe { AddClipboardFormatListener(hwnd) };
            if added == 0 {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                let _ = ready_tx.send(Err("AddClipboardFormatListener failed".to_string()));
                WATCHER_TX.with(|cell| *cell.borrow_mut() = None);
                return;
            }

            let _ = ready_tx.send(Ok(hwnd as usize));
            debug!("Win32 clipboard listener active (hwnd={:?})", hwnd);

            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            WATCHER_TX.with(|cell| {
                *cell.borrow_mut() = None;
            });
            debug!("Win32 clipboard listener stopped cleanly");
        })
        .map_err(|e| format!("failed to spawn clipboard listener thread: {e}"))?;

    match ready_rx.recv_timeout(Duration::from_secs(3)) {
        Ok(Ok(hwnd_raw)) => Ok((
            ClipboardWatcherHandle {
                hwnd_raw,
                thread: Some(thread),
            },
            seq_rx,
        )),
        Ok(Err(e)) => {
            warn!("Clipboard watcher init failed: {e}");
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            let _ = thread.join();
            Err("clipboard watcher timed out during startup".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_codec::png_to_dib;

    #[test]
    fn echo_suppressor_filters_own_seq_and_recent_hash() {
        let sup = EchoSuppressor::new();
        sup.record_local_write(42, "abc123".to_string());
        assert!(sup.should_ignore_seq(42));
        assert!(!sup.should_ignore_seq(43));
        assert!(sup.should_ignore_hash("abc123"));
        assert!(!sup.should_ignore_hash("other"));
    }

    #[test]
    fn builds_valid_png_and_dib_for_clipboard_write() {
        // Pure data validation test (doesn't touch user's live desktop clipboard during unit tests)
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
            ])
            .unwrap();
        }
        let (dib, w, h) = png_to_dib(&png_bytes).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(dib.len(), 40 + 2 * 2 * 4);
    }

    #[test]
    #[ignore]
    fn live_win32_clipboard_roundtrip() {
        let staging = std::env::temp_dir().join(format!("steeddesk_live_staging_{}", std::process::id()));
        let sample_dir = std::env::temp_dir().join(format!("steeddesk_live_sample_{}", std::process::id()));
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::create_dir_all(&sample_dir).unwrap();
        let sample_file = sample_dir.join("hello_steeddesk.txt");
        std::fs::write(&sample_file, "live clipboard file test").unwrap();

        let suppress = Arc::new(EchoSuppressor::new());
        let (_watcher, mut seq_rx) = spawn_clipboard_watcher(Arc::clone(&suppress))
            .expect("spawn AddClipboardFormatListener watcher");

        // 1. Text roundtrip + watcher trigger
        let seq1 = write_text_to_clipboard("SteedDesk 剪贴板实测 🚀").expect("write text");
        let got_seq = std::time::Instant::now();
        let mut notified = false;
        while got_seq.elapsed() < Duration::from_secs(2) {
            if let Ok(s) = seq_rx.try_recv() {
                if s >= seq1 {
                    notified = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(notified, "WM_CLIPBOARDUPDATE should fire on write");
        match read_clipboard_snapshot(&staging).expect("read text") {
            Some(LocalClipboardItem::Text { text, .. }) => {
                assert_eq!(text, "SteedDesk 剪贴板实测 🚀");
            }
            other => panic!("expected Text, got {other:?}"),
        }

        // 2. Image (CF_DIB + PNG) roundtrip
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 8, 6);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            let mut px = Vec::with_capacity(8 * 6 * 4);
            for i in 0..(8 * 6) {
                px.extend_from_slice(&[(i * 5) as u8, 128, 220, 255]);
            }
            w.write_image_data(&px).unwrap();
        }
        let (dib, _, _) = png_to_dib(&png_bytes).unwrap();
        let _seq2 = write_image_to_clipboard(&png_bytes, &dib).expect("write image");
        match read_clipboard_snapshot(&staging).expect("read image") {
            Some(LocalClipboardItem::ImagePng { width, height, png_bytes: got_png, .. }) => {
                assert_eq!((width, height), (8, 6));
                assert_eq!(got_png, png_bytes);
            }
            other => panic!("expected ImagePng, got {other:?}"),
        }

        // 3. Files (CF_HDROP + DROPEFFECT_COPY) roundtrip + staging echo filter check
        let _seq3 = write_files_to_clipboard(&[sample_file.clone()]).expect("write CF_HDROP");
        match read_clipboard_snapshot(&staging).expect("read CF_HDROP") {
            Some(LocalClipboardItem::Files { paths, .. }) => {
                assert_eq!(paths, vec![sample_file.clone()]);
            }
            other => panic!("expected Files, got {other:?}"),
        }

        // 4. Staged file inside staging_root MUST be ignored by read_clipboard_snapshot (zero echo!)
        let staged_file = staging.join("from_remote.txt");
        std::fs::write(&staged_file, "remote").unwrap();
        let _seq4 = write_files_to_clipboard(&[staged_file]).expect("write staged CF_HDROP");
        assert!(
            read_clipboard_snapshot(&staging).expect("read staged").is_none(),
            "files inside staging_root must be suppressed to prevent echo loops"
        );

        let _ = std::fs::remove_dir_all(&staging);
        let _ = std::fs::remove_dir_all(&sample_dir);
        eprintln!("LIVE WIN32 CLIPBOARD ROUNDTRIP (Text + Image DIB/PNG + CF_HDROP + WM_CLIPBOARDUPDATE + Echo Filter): ALL PASSED!");
    }
}
