//! Global Win32 hotkeys for quick-connecting to computers 1..6 even when minimized to tray.

use std::sync::Mutex;

pub const HOTKEY_SLOT_COUNT: usize = 6;

pub fn normalize_hotkey_slots(raw: Vec<String>) -> Vec<String> {
    let mut out = vec![String::new(); HOTKEY_SLOT_COUNT];
    for (idx, item) in raw.into_iter().take(HOTKEY_SLOT_COUNT).enumerate() {
        out[idx] = item.trim().to_string();
    }
    out
}

#[cfg(windows)]
mod win32_impl {
    use super::{normalize_hotkey_slots, HOTKEY_SLOT_COUNT};
    use std::ffi::c_void;
    use std::sync::mpsc;

    const MOD_ALT: u32 = 0x0001;
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_SHIFT: u32 = 0x0004;
    const MOD_WIN: u32 = 0x0008;
    const MOD_NOREPEAT: u32 = 0x4000;

    const WM_HOTKEY: u32 = 0x0312;
    const WM_APP_RELOAD: u32 = 0x8001;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: Point,
        lprivate: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterHotKey(hwnd: *mut c_void, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut c_void, id: i32) -> i32;
        fn GetMessageW(msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32) -> i32;
        fn PeekMessageW(msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32, remove: u32) -> i32;
        fn PostThreadMessageW(thread_id: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    pub fn parse_hotkey(spec: &str) -> Result<(u32, u32), String> {
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            return Err("快捷键为空".to_string());
        }
        let mut mods: u32 = 0;
        let mut key_vk: Option<u32> = None;

        for part in trimmed.split('+') {
            let token = part.trim();
            if token.is_empty() {
                continue;
            }
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => mods |= MOD_CONTROL,
                "alt" | "option" => mods |= MOD_ALT,
                "shift" => mods |= MOD_SHIFT,
                "win" | "meta" | "super" | "cmd" | "command" => mods |= MOD_WIN,
                other => {
                    if key_vk.is_some() {
                        return Err(format!("快捷键「{trimmed}」包含多个主键"));
                    }
                    key_vk = Some(parse_vk(other).ok_or_else(|| format!("不支持的按键：{token}"))?);
                }
            }
        }

        let vk = key_vk.ok_or_else(|| format!("快捷键「{trimmed}」缺少主键"))?;
        let is_fn_key = (0x70..=0x7B).contains(&vk);
        if mods == 0 && !is_fn_key {
            return Err(format!(
                "快捷键「{trimmed}」需要配合 Ctrl / Alt / Shift / Win 修饰键（或单独使用 F1~F12）"
            ));
        }
        Ok((mods | MOD_NOREPEAT, vk))
    }

    fn parse_vk(key: &str) -> Option<u32> {
        if key.len() == 1 {
            let ch = key.as_bytes()[0];
            if ch.is_ascii_digit() {
                return Some(ch as u32);
            }
            if ch.is_ascii_alphabetic() {
                return Some(ch.to_ascii_uppercase() as u32);
            }
            return match ch as char {
                '-' => Some(0xBD),
                '=' => Some(0xBB),
                '[' => Some(0xDB),
                ']' => Some(0xDD),
                '\\' => Some(0xDC),
                ';' => Some(0xBA),
                '\'' => Some(0xDE),
                ',' => Some(0xBC),
                '.' => Some(0xBE),
                '/' => Some(0xBF),
                '`' => Some(0xC0),
                _ => None,
            };
        }
        if let Some(rest) = key.strip_prefix('f') {
            if let Ok(n) = rest.parse::<u32>() {
                if (1..=12).contains(&n) {
                    return Some(0x6F + n);
                }
            }
        }
        if let Some(rest) = key.strip_prefix("numpad").or_else(|| key.strip_prefix("num")) {
            if let Ok(n) = rest.parse::<u32>() {
                if n <= 9 {
                    return Some(0x60 + n);
                }
            }
        }
        match key {
            "space" => Some(0x20),
            "tab" => Some(0x09),
            "enter" | "return" => Some(0x0D),
            "backspace" => Some(0x08),
            "insert" | "ins" => Some(0x2D),
            "delete" | "del" => Some(0x2E),
            "home" => Some(0x24),
            "end" => Some(0x23),
            "pageup" | "pgup" => Some(0x21),
            "pagedown" | "pgdn" => Some(0x22),
            "up" | "arrowup" => Some(0x26),
            "down" | "arrowdown" => Some(0x28),
            "left" | "arrowleft" => Some(0x25),
            "right" | "arrowright" => Some(0x27),
            _ => None,
        }
    }

    pub struct ReloadCommand {
        pub slots: Vec<String>,
        pub reply: mpsc::Sender<Result<Vec<String>, String>>,
    }

    pub struct WinHotkeyHandle {
        thread_id: u32,
        cmd_tx: mpsc::Sender<ReloadCommand>,
    }

    impl WinHotkeyHandle {
        pub fn start(
            initial_slots: Vec<String>,
            on_trigger: impl Fn(usize) + Send + 'static,
        ) -> Self {
            let (tid_tx, tid_rx) = mpsc::channel::<u32>();
            let (cmd_tx, cmd_rx) = mpsc::channel::<ReloadCommand>();
            let init_norm = normalize_hotkey_slots(initial_slots);

            std::thread::spawn(move || unsafe {
                // Force creation of the thread message queue before reporting tid.
                let mut msg = std::mem::zeroed::<Msg>();
                let _ = PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, 0);
                let tid = GetCurrentThreadId();
                let _ = tid_tx.send(tid);

                let mut active_ids: Vec<i32> = Vec::new();

                // Best-effort initial registration on startup (ignore conflicts so startup never fails).
                for (idx, spec) in init_norm.iter().enumerate() {
                    if spec.is_empty() {
                        continue;
                    }
                    if let Ok((mods, vk)) = parse_hotkey(spec) {
                        let id = (idx + 1) as i32;
                        if RegisterHotKey(std::ptr::null_mut(), id, mods, vk) != 0 {
                            active_ids.push(id);
                        }
                    }
                }

                loop {
                    let ret = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                    if ret <= 0 {
                        break;
                    }
                    if msg.message == WM_HOTKEY {
                        let slot = msg.wparam;
                        if (1..=HOTKEY_SLOT_COUNT).contains(&slot) {
                            on_trigger(slot);
                        }
                    } else if msg.message == WM_APP_RELOAD {
                        while let Ok(cmd) = cmd_rx.try_recv() {
                            let normalized = normalize_hotkey_slots(cmd.slots);
                            // Validate syntax and duplicates first before touching existing registrations.
                            let mut parsed: Vec<(usize, u32, u32)> = Vec::new();
                            let mut validation_err: Option<String> = None;
                            for (idx, spec) in normalized.iter().enumerate() {
                                if spec.is_empty() {
                                    continue;
                                }
                                match parse_hotkey(spec) {
                                    Ok((mods, vk)) => {
                                        if parsed.iter().any(|(_, m, k)| *m == mods && *k == vk) {
                                            validation_err = Some(format!(
                                                "电脑 {} 的快捷键「{}」与其他槽位重复",
                                                idx + 1,
                                                spec
                                            ));
                                            break;
                                        }
                                        parsed.push((idx + 1, mods, vk));
                                    }
                                    Err(e) => {
                                        validation_err = Some(e);
                                        break;
                                    }
                                }
                            }
                            if let Some(err) = validation_err {
                                let _ = cmd.reply.send(Err(err));
                                continue;
                            }

                            for id in active_ids.drain(..) {
                                let _ = UnregisterHotKey(std::ptr::null_mut(), id);
                            }

                            let mut reg_err: Option<String> = None;
                            for (slot_id, mods, vk) in parsed {
                                let id = slot_id as i32;
                                if RegisterHotKey(std::ptr::null_mut(), id, mods, vk) != 0 {
                                    active_ids.push(id);
                                } else {
                                    reg_err = Some(format!(
                                        "电脑 {} 的快捷键「{}」已被系统或其他程序占用，请更换组合键",
                                        slot_id,
                                        normalized[slot_id - 1]
                                    ));
                                    break;
                                }
                            }

                            if let Some(err) = reg_err {
                                let _ = cmd.reply.send(Err(err));
                            } else {
                                let _ = cmd.reply.send(Ok(normalized));
                            }
                        }
                    }
                }

                for id in active_ids.drain(..) {
                    let _ = UnregisterHotKey(std::ptr::null_mut(), id);
                }
            });

            let thread_id = tid_rx.recv().unwrap_or(0);
            Self { thread_id, cmd_tx }
        }

        pub fn reload(&self, slots: Vec<String>) -> Result<Vec<String>, String> {
            let (tx, rx) = mpsc::channel();
            self.cmd_tx
                .send(ReloadCommand { slots, reply: tx })
                .map_err(|_| "全局快捷键服务未就绪".to_string())?;
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_APP_RELOAD, 0, 0);
            }
            rx.recv_timeout(std::time::Duration::from_secs(3))
                .map_err(|_| "更新全局快捷键超时".to_string())?
        }
    }
}

pub struct GlobalHotkeyManager {
    #[cfg(windows)]
    inner: Mutex<Option<win32_impl::WinHotkeyHandle>>,
    #[cfg(not(windows))]
    _dummy: Mutex<()>,
}

impl GlobalHotkeyManager {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            inner: Mutex::new(None),
            #[cfg(not(windows))]
            _dummy: Mutex::new(()),
        }
    }

    pub fn init(
        &self,
        initial_slots: Vec<String>,
        on_trigger: impl Fn(usize) + Send + 'static,
    ) {
        #[cfg(windows)]
        {
            let handle = win32_impl::WinHotkeyHandle::start(initial_slots, on_trigger);
            if let Ok(mut guard) = self.inner.lock() {
                *guard = Some(handle);
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (initial_slots, on_trigger);
        }
    }

    pub fn update_slots(&self, slots: Vec<String>) -> Result<Vec<String>, String> {
        #[cfg(windows)]
        {
            let guard = self
                .inner
                .lock()
                .map_err(|_| "快捷键锁异常".to_string())?;
            if let Some(ref handle) = *guard {
                return handle.reload(slots);
            }
            Ok(normalize_hotkey_slots(slots))
        }
        #[cfg(not(windows))]
        {
            Ok(normalize_hotkey_slots(slots))
        }
    }
}
