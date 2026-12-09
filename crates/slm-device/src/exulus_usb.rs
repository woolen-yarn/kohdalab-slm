//! Thorlabs EXULUS USB control (current SDK, `docs/thorlabs-usb-sdk-plan.md`):
//! phase stroke, panel flip and the built-in test pattern of HD2–HD4, and
//! panel flip of SE1. Separate from video output; only while disconnected.
//!
//! Every SDK call runs in a disposable helper process (`--exulus-usb-helper`)
//! with a 15 s limit, so a hung vendor DLL never holds the GUI or the output
//! worker. Writes are confirmed by reading every value back in the same
//! session; anything else is reported as unverified.

use serde::{Deserialize, Serialize};

/// Which SDK a model is controlled with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExulusUsbKind {
    /// `EXULUS_HD_Control.dll` (HD2 / HD2HP / HD3 / HD3HP / HD4).
    Hd,
    /// `EXULUS_SE_Control.dll` (SE1).
    Se,
}

impl ExulusUsbKind {
    pub fn sdk_dll(self) -> &'static str {
        match self {
            Self::Hd => "EXULUS_HD_Control.dll",
            Self::Se => "EXULUS_SE_Control.dll",
        }
    }

    /// The vendor DLL the SDK DLL loads from its own folder. From the
    /// V1.0.1 export/import tables: the HD DLL needs only Windows DLLs (HID,
    /// SETUPAPI); the SE DLL imports `SiUSBXp.dll`.
    pub fn dependency_dll(self) -> Option<&'static str> {
        match self {
            Self::Hd => None,
            Self::Se => Some("SiUSBXp.dll"),
        }
    }

    /// Every vendor DLL to copy beside the app, e.g. `"A.dll + B.dll"`.
    pub fn dll_list(self) -> String {
        match self.dependency_dll() {
            Some(dep) => format!("{} + {dep}", self.sdk_dll()),
            None => self.sdk_dll().to_string(),
        }
    }

    /// Phase stroke and the built-in test pattern exist on HDx only.
    pub fn has_phase_stroke(self) -> bool {
        self == Self::Hd
    }
}

/// Device phase stroke (HDx `get/set_phase_stroke_mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseStrokeMode {
    /// `0x00`: 2π.
    #[default]
    FullWave,
    /// `0x01`: π.
    HalfWave,
}

impl PhaseStrokeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::FullWave => "Full Wave (2π)",
            Self::HalfWave => "Half Wave (π)",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Self::FullWave => 0,
            Self::HalfWave => 1,
        }
    }

    pub fn from_code(code: u8) -> Result<Self, String> {
        match code {
            0 => Ok(Self::FullWave),
            1 => Ok(Self::HalfWave),
            other => Err(format!("Unexpected phase stroke value 0x{other:02X}")),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExulusDeviceInfo {
    pub serial: String,
    pub description: String,
}

/// One complete readback. `phase_stroke` and `test_pattern` are `None` on
/// SE1, which has no such API.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExulusUsbState {
    pub serial: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_stroke: Option<PhaseStrokeMode>,
    pub flip_h: bool,
    pub flip_v: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_pattern: Option<bool>,
}

impl ExulusUsbState {
    /// The HDx built-in test pattern is on: the SLM ignores HDMI input.
    pub fn test_pattern_on(&self) -> bool {
        self.test_pattern == Some(true)
    }

    /// Settings that differ from what the full-scale mapping and the
    /// confirmation hint assume (Full Wave, no flip, no test pattern).
    pub fn deviations(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.test_pattern_on() {
            out.push("test pattern ON (HDMI ignored)");
        }
        if self.phase_stroke == Some(PhaseStrokeMode::HalfWave) {
            out.push("Half Wave (π)");
        }
        if self.flip_h {
            out.push("H-flip on");
        }
        if self.flip_v {
            out.push("V-flip on");
        }
        out
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(p) = self.phase_stroke {
            parts.push(p.label().to_string());
        }
        parts.push(format!(
            "flip {}",
            match (self.flip_h, self.flip_v) {
                (false, false) => "off",
                (true, false) => "H",
                (false, true) => "V",
                (true, true) => "H+V",
            }
        ));
        match self.test_pattern {
            Some(true) => parts.push("test pattern ON".into()),
            Some(false) => parts.push("test pattern off".into()),
            None => {}
        }
        format!("{} · {}", self.serial, parts.join(" · "))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ExulusUsbAction {
    List,
    Read {
        serial: String,
    },
    /// Write, then read every value back. `phase_stroke`, `test_pattern_off`
    /// and `save_default` are HDx only. `save_default` stores the verified
    /// settings in the device flash and runs only after a matching readback.
    Write {
        serial: String,
        phase_stroke: Option<PhaseStrokeMode>,
        flip_h: bool,
        flip_v: bool,
        test_pattern_off: bool,
        save_default: bool,
    },
}

impl ExulusUsbAction {
    pub fn is_write(&self) -> bool {
        matches!(self, Self::Write { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExulusUsbResult {
    Devices(Vec<ExulusDeviceInfo>),
    State(ExulusUsbState),
}

/// What the helper process receives.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExulusUsbRequest {
    pub kind: ExulusUsbKind,
    #[serde(flatten)]
    pub action: ExulusUsbAction,
}

/// Serial numbers reach the vendor DLL as C strings: trimmed, 1–128 bytes of
/// printable ASCII (spaces allowed inside; no control characters or NUL).
pub fn validate_serial(serial: &str) -> Result<(), String> {
    if serial.trim().is_empty()
        || serial.trim() != serial
        || serial.len() > 128
        || !serial.bytes().all(|b| (0x20..=0x7E).contains(&b))
    {
        return Err("Choose a USB device from Scan USB (serial: 1–128 printable ASCII)".into());
    }
    Ok(())
}

/// Refuse a request the SDK of `kind` cannot carry out, before any call.
pub fn validate_request(request: &ExulusUsbRequest) -> Result<(), String> {
    match &request.action {
        ExulusUsbAction::List => Ok(()),
        ExulusUsbAction::Read { serial } => validate_serial(serial),
        ExulusUsbAction::Write {
            serial,
            phase_stroke,
            test_pattern_off,
            save_default,
            ..
        } => {
            validate_serial(serial)?;
            if request.kind == ExulusUsbKind::Se
                && (phase_stroke.is_some() || *test_pattern_off || *save_default)
            {
                return Err(
                    "EXULUS-SE1 has USB flip control only (no phase stroke, test pattern or saved default)"
                        .into(),
                );
            }
            Ok(())
        }
    }
}

/// Fail-closed check of a readback against the values just written.
pub fn check_readback(action: &ExulusUsbAction, state: &ExulusUsbState) -> Result<(), String> {
    let ExulusUsbAction::Write {
        serial,
        phase_stroke,
        flip_h,
        flip_v,
        test_pattern_off,
        ..
    } = action
    else {
        return Ok(());
    };
    let mut wrong = Vec::new();
    if &state.serial != serial {
        wrong.push(format!("serial {}", state.serial));
    }
    if phase_stroke.is_some() && state.phase_stroke != *phase_stroke {
        wrong.push(format!(
            "phase stroke {}",
            state.phase_stroke.map_or("unknown", |p| p.label())
        ));
    }
    if state.flip_h != *flip_h {
        wrong.push(format!("H-flip {}", on_off(state.flip_h)));
    }
    if state.flip_v != *flip_v {
        wrong.push(format!("V-flip {}", on_off(state.flip_v)));
    }
    if *test_pattern_off && state.test_pattern != Some(false) {
        wrong.push("test pattern not off".into());
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Write not confirmed; readback shows {}. Device state is unverified; Read USB before retrying.",
            wrong.join(", ")
        ))
    }
}

fn on_off(v: bool) -> &'static str {
    if v { "on" } else { "off" }
}

/// Parse the HDx `list()` string `"SN1,Desc1,SN2,Desc2"`. Blank entries and
/// whitespace are dropped; a serial without a description keeps an empty one.
pub fn parse_hd_device_list(raw: &str) -> Vec<ExulusDeviceInfo> {
    let fields: Vec<&str> = raw
        .trim_matches(char::from(0))
        .split(',')
        .map(str::trim)
        .collect();
    fields
        .chunks(2)
        .filter_map(|pair| {
            let serial = pair.first().copied().unwrap_or_default();
            (!serial.is_empty()).then(|| ExulusDeviceInfo {
                serial: serial.to_string(),
                description: pair.get(1).copied().unwrap_or_default().to_string(),
            })
        })
        .collect()
}

/// Run one request in the helper process (15 s, no retry).
#[cfg(windows)]
pub(crate) fn exulus_usb(request: &ExulusUsbRequest) -> Result<ExulusUsbResult, String> {
    use std::os::windows::process::CommandExt;
    validate_request(request)?;
    let json = serde_json::to_string(request).map_err(|e| e.to_string())?;
    let mut child = std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .args(["--exulus-usb-helper", &json])
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Start EXULUS USB helper: {e}"))?;
    crate::wavelength::wait_helper(&mut child, std::time::Duration::from_secs(15), "EXULUS USB")?;
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(
            "EXULUS USB helper failed; device state is unverified. Read USB before retrying."
                .into(),
        );
    }
    serde_json::from_slice::<Result<ExulusUsbResult, String>>(&output.stdout).map_err(|e| {
        format!("Invalid EXULUS USB helper response ({e}); device state is unverified")
    })?
}

#[cfg(not(windows))]
pub(crate) fn exulus_usb(_: &ExulusUsbRequest) -> Result<ExulusUsbResult, String> {
    Err("Thorlabs EXULUS USB control is available on Windows (use the Demo backend here)".into())
}

/// Helper-process side: load the SDK and run one request.
#[cfg(windows)]
pub fn exulus_usb_helper(request: &ExulusUsbRequest) -> Result<ExulusUsbResult, String> {
    validate_request(request)?;
    let library = sdk::Library::load(request.kind)?;
    match request.kind {
        ExulusUsbKind::Hd => sdk::hd(&library, &request.action),
        ExulusUsbKind::Se => sdk::se(&library, &request.action),
    }
}

#[cfg(windows)]
mod sdk {
    use super::*;
    use std::ffi::{CString, c_char, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        LoadLibraryExW,
    };

    /// Pause between a write and its readback.
    const SETTLE: std::time::Duration = std::time::Duration::from_millis(150);
    /// Pause after opening and after each HDx command. The vendor demo waits
    /// 500 ms after every call; 200 ms keeps a write near 2 s, well inside
    /// the helper's 15 s limit. To be confirmed on hardware.
    const HD_PAUSE: std::time::Duration = std::time::Duration::from_millis(200);
    const ACK: u8 = 0x06;

    pub(super) struct Library(HMODULE);

    impl Drop for Library {
        fn drop(&mut self) {
            // SAFETY: the handle owned by this guard.
            unsafe { FreeLibrary(self.0) };
        }
    }

    /// The app folder first, then the vendor install folders.
    fn candidates(kind: ExulusUsbKind) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
        {
            dirs.push(dir);
        }
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(root) = std::env::var_os(var) {
                for name in ["EXULUS", "Thorlabs EXULUS"] {
                    let root = PathBuf::from(&root).join("Thorlabs").join(name);
                    dirs.push(root.join("Bin"));
                    dirs.push(root);
                }
            }
        }
        dirs.into_iter().map(|d| d.join(kind.sdk_dll())).collect()
    }

    impl Library {
        pub(super) fn load(kind: ExulusUsbKind) -> Result<Self, String> {
            let Some(path) = candidates(kind).into_iter().find(|p| p.is_file()) else {
                return Err(format!(
                    "{} not found. Copy {} (64-bit, from the Thorlabs EXULUS software) beside the app.",
                    kind.sdk_dll(),
                    kind.dll_list()
                ));
            };
            let wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: absolute path, alive during the call. The DLL's own
            // folder is searched for its dependency DLL.
            let handle = unsafe {
                LoadLibraryExW(
                    wide.as_ptr(),
                    std::ptr::null_mut::<c_void>(),
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                )
            };
            if handle.is_null() {
                let error = std::io::Error::last_os_error();
                return Err(match kind.dependency_dll() {
                    Some(dep) => format!("Load {} ({error}; is {dep} beside it?)", path.display()),
                    None => format!("Load {} ({error})", path.display()),
                });
            }
            Ok(Self(handle))
        }

        /// # Safety
        /// `F` must be the exact `extern "C"` type of export `name`.
        unsafe fn get<F: Copy>(&self, name: &std::ffi::CStr) -> Result<F, String> {
            // SAFETY: valid module handle and NUL-terminated name.
            let symbol = unsafe { GetProcAddress(self.0, name.as_ptr().cast()) }
                .ok_or_else(|| format!("The EXULUS SDK DLL has no {}", name.to_string_lossy()))?;
            assert_eq!(std::mem::size_of::<F>(), std::mem::size_of_val(&symbol));
            // SAFETY: caller guarantees the signature; both are fn pointers.
            Ok(unsafe { std::mem::transmute_copy(&symbol) })
        }
    }

    fn c_serial(serial: &str) -> Result<CString, String> {
        CString::new(serial).map_err(|_| "Serial contains NUL".to_string())
    }

    fn c_text(buffer: &[u8]) -> String {
        let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
        String::from_utf8_lossy(&buffer[..end]).trim().to_string()
    }

    fn bool_code(name: &str, code: u8) -> Result<bool, String> {
        match code {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(format!("Unexpected {name} value 0x{other:02X}")),
        }
    }

    // ----- HDx: EXULUS_HD_Control.dll --------------------------------------

    type HdList = unsafe extern "C" fn(*mut c_char, i32) -> i32;
    type HdOpen = unsafe extern "C" fn(*const c_char, i32, i32) -> i32;
    type HdClose = unsafe extern "C" fn(i32) -> i32;
    type HdSetTimeout = unsafe extern "C" fn(i32, i32) -> i32;
    type HdGetU8 = unsafe extern "C" fn(i32, *mut u8) -> i32;
    type HdSetU8 = unsafe extern "C" fn(i32, u8) -> i32;
    type HdSave = unsafe extern "C" fn(i32) -> i32;

    fn hd_status(what: &str, code: i32) -> Result<(), String> {
        match code {
            0 => Ok(()),
            -1 => Err(format!("{what}: USB timeout")),
            -2 => Err(format!("{what}: invalid buffer")),
            other => Err(format!("{what}: SDK error {other}")),
        }
    }

    struct HdSession<'a> {
        lib: &'a Library,
        hdl: i32,
        close: HdClose,
    }

    impl Drop for HdSession<'_> {
        fn drop(&mut self) {
            // SAFETY: handle returned by `open`, closed once.
            unsafe { (self.close)(self.hdl) };
        }
    }

    impl HdSession<'_> {
        fn get(&self, name: &std::ffi::CStr) -> Result<u8, String> {
            // SAFETY: HDx getters are `int f(int hdl, unsigned char&)`.
            let f: HdGetU8 = unsafe { self.lib.get(name)? };
            let mut value = 0u8;
            // SAFETY: valid handle and out-pointer.
            hd_status(&name.to_string_lossy(), unsafe { f(self.hdl, &mut value) })?;
            Ok(value)
        }

        fn set(&self, name: &std::ffi::CStr, value: u8) -> Result<(), String> {
            // SAFETY: HDx setters are `int f(int hdl, unsigned char)`.
            let f: HdSetU8 = unsafe { self.lib.get(name)? };
            // SAFETY: valid handle.
            let result = hd_status(&name.to_string_lossy(), unsafe { f(self.hdl, value) });
            std::thread::sleep(HD_PAUSE);
            result
        }

        fn read(&self, serial: &str) -> Result<ExulusUsbState, String> {
            Ok(ExulusUsbState {
                serial: serial.to_string(),
                phase_stroke: Some(PhaseStrokeMode::from_code(
                    self.get(c"get_phase_stroke_mode")?,
                )?),
                flip_h: bool_code("H-flip", self.get(c"get_screen_horizontal_flip")?)?,
                flip_v: bool_code("V-flip", self.get(c"get_screen_vertical_flip")?)?,
                test_pattern: Some(bool_code(
                    "test pattern",
                    self.get(c"get_test_pattern_status")?,
                )?),
            })
        }
    }

    fn hd_open<'a>(lib: &'a Library, serial: &str) -> Result<HdSession<'a>, String> {
        // SAFETY: signatures from the vendor header (plan §2.1).
        let (open, close, set_timeout, check): (HdOpen, HdClose, HdSetTimeout, HdGetU8) = unsafe {
            (
                lib.get(c"open")?,
                lib.get(c"close")?,
                lib.get(c"set_timeout")?,
                lib.get(c"check_communication")?,
            )
        };
        let sn = c_serial(serial)?;
        // SAFETY: NUL-terminated serial; 38400 baud, 5 s as the vendor demo.
        let hdl = unsafe { open(sn.as_ptr(), 38400, 5) };
        if hdl < 0 {
            return Err(format!("Open EXULUS {serial}: SDK error {hdl}"));
        }
        let session = HdSession { lib, hdl, close };
        std::thread::sleep(HD_PAUSE);
        // SAFETY: valid handle.
        hd_status("set_timeout", unsafe { set_timeout(hdl, 5) })?;
        let mut ack = 0u8;
        // SAFETY: valid handle and out-pointer.
        hd_status("check_communication", unsafe { check(hdl, &mut ack) })?;
        std::thread::sleep(HD_PAUSE);
        match ack {
            ACK => Ok(session),
            0x09 => Err("EXULUS answered NACK".into()),
            0xBB => Err("EXULUS SPI busy; try again in a moment".into()),
            other => Err(format!("EXULUS communication check returned 0x{other:02X}")),
        }
    }

    pub(super) fn hd(lib: &Library, action: &ExulusUsbAction) -> Result<ExulusUsbResult, String> {
        match action {
            ExulusUsbAction::List => {
                // SAFETY: `int list(char*, int)`.
                let list: HdList = unsafe { lib.get(c"list")? };
                let mut buffer = vec![0u8; 4096];
                // SAFETY: buffer of the given length.
                let count = unsafe { list(buffer.as_mut_ptr().cast(), buffer.len() as i32) };
                if count < 0 {
                    return Err(format!("List EXULUS devices: SDK error {count}"));
                }
                Ok(ExulusUsbResult::Devices(parse_hd_device_list(&c_text(
                    &buffer,
                ))))
            }
            ExulusUsbAction::Read { serial } => {
                let session = hd_open(lib, serial)?;
                Ok(ExulusUsbResult::State(session.read(serial)?))
            }
            ExulusUsbAction::Write {
                serial,
                phase_stroke,
                flip_h,
                flip_v,
                test_pattern_off,
                save_default,
            } => {
                let session = hd_open(lib, serial)?;
                if *test_pattern_off {
                    session.set(c"set_test_pattern_status", 0)?;
                }
                if let Some(mode) = phase_stroke {
                    session.set(c"set_phase_stroke_mode", mode.code())?;
                }
                session.set(c"set_screen_horizontal_flip", u8::from(*flip_h))?;
                session.set(c"set_screen_vertical_flip", u8::from(*flip_v))?;
                std::thread::sleep(SETTLE);
                let state = session.read(serial)?;
                check_readback(action, &state)?;
                if *save_default {
                    // SAFETY: `int save_default_setting(int hdl)`.
                    let save: HdSave = unsafe { lib.get(c"save_default_setting")? };
                    // SAFETY: valid handle.
                    hd_status("save_default_setting", unsafe { save(session.hdl) })?;
                }
                Ok(ExulusUsbResult::State(state))
            }
        }
    }

    // ----- SEx: EXULUS_SE_Control.dll --------------------------------------

    type SeCount = unsafe extern "C" fn() -> i32;
    type SeSerial = unsafe extern "C" fn(i32, *mut c_char) -> i32;
    type SeProduct = unsafe extern "C" fn(i32, *mut c_char, *mut u8) -> i32;
    type SeOpen = unsafe extern "C" fn(*const c_char) -> i32;
    type SeClose = unsafe extern "C" fn(i32);
    type SeGetFlip = unsafe extern "C" fn(i32, *mut i32) -> i32;
    type SeSetFlip = unsafe extern "C" fn(i32, i32) -> i32;

    struct SeSession<'a> {
        lib: &'a Library,
        hdl: i32,
        close: SeClose,
    }

    impl Drop for SeSession<'_> {
        fn drop(&mut self) {
            // SAFETY: handle returned by `OpenDevice`, closed once.
            unsafe { (self.close)(self.hdl) };
        }
    }

    impl SeSession<'_> {
        fn get(&self, name: &std::ffi::CStr) -> Result<bool, String> {
            // SAFETY: `int f(int hdl, int* flip)`.
            let f: SeGetFlip = unsafe { self.lib.get(name)? };
            let mut value = 0i32;
            // SAFETY: valid handle and out-pointer.
            let code = unsafe { f(self.hdl, &mut value) };
            if code != 0 {
                return Err(format!("{}: SDK error {code}", name.to_string_lossy()));
            }
            match value {
                0 => Ok(false),
                1 => Ok(true),
                other => Err(format!(
                    "{}: unexpected value {other}",
                    name.to_string_lossy()
                )),
            }
        }

        fn set(&self, name: &std::ffi::CStr, value: bool) -> Result<(), String> {
            // SAFETY: `int f(int hdl, int flip)`.
            let f: SeSetFlip = unsafe { self.lib.get(name)? };
            // SAFETY: valid handle.
            let code = unsafe { f(self.hdl, i32::from(value)) };
            if code != 0 {
                return Err(format!("{}: SDK error {code}", name.to_string_lossy()));
            }
            Ok(())
        }

        fn read(&self, serial: &str) -> Result<ExulusUsbState, String> {
            Ok(ExulusUsbState {
                serial: serial.to_string(),
                phase_stroke: None,
                flip_h: self.get(c"GetHorizontalFlip")?,
                flip_v: self.get(c"GetVerticalFlip")?,
                test_pattern: None,
            })
        }
    }

    fn se_open<'a>(lib: &'a Library, serial: &str) -> Result<SeSession<'a>, String> {
        // SAFETY: signatures from the vendor header (plan §2.2).
        let (open, close): (SeOpen, SeClose) =
            unsafe { (lib.get(c"OpenDevice")?, lib.get(c"CloseDevice")?) };
        let sn = c_serial(serial)?;
        // SAFETY: NUL-terminated serial.
        let hdl = unsafe { open(sn.as_ptr()) };
        if hdl < 0 {
            return Err(format!("Open EXULUS {serial}: SDK error {hdl}"));
        }
        Ok(SeSession { lib, hdl, close })
    }

    pub(super) fn se(lib: &Library, action: &ExulusUsbAction) -> Result<ExulusUsbResult, String> {
        match action {
            ExulusUsbAction::List => {
                // SAFETY: signatures from the vendor header (plan §2.2).
                let (count, serial, product): (SeCount, SeSerial, SeProduct) = unsafe {
                    (
                        lib.get(c"GetDeviceCount")?,
                        lib.get(c"GetDeviceSerialNumber")?,
                        lib.get(c"GetDeviceProductString")?,
                    )
                };
                // SAFETY: no arguments.
                let n = unsafe { count() };
                if n < 0 {
                    return Err(format!("List EXULUS devices: SDK error {n}"));
                }
                let mut devices = Vec::new();
                for id in 0..n {
                    let mut sn = vec![0u8; 1024];
                    // SAFETY: 1024-byte buffer as the SDK requires.
                    if unsafe { serial(id, sn.as_mut_ptr().cast()) } != 0 {
                        continue;
                    }
                    let mut name = vec![0u8; 256];
                    let mut len = 255u8;
                    // SAFETY: 255-byte buffer; the SDK writes the returned
                    // length into `len`.
                    let ok = unsafe { product(id, name.as_mut_ptr().cast(), &mut len) } == 0;
                    let sn = c_text(&sn);
                    if !sn.is_empty() {
                        let returned = &name[..usize::from(len).min(name.len())];
                        devices.push(ExulusDeviceInfo {
                            serial: sn,
                            description: if ok { c_text(returned) } else { String::new() },
                        });
                    }
                }
                Ok(ExulusUsbResult::Devices(devices))
            }
            ExulusUsbAction::Read { serial } => {
                let session = se_open(lib, serial)?;
                Ok(ExulusUsbResult::State(session.read(serial)?))
            }
            ExulusUsbAction::Write {
                serial,
                flip_h,
                flip_v,
                ..
            } => {
                let session = se_open(lib, serial)?;
                session.set(c"SetHorizontalFlip", *flip_h)?;
                session.set(c"SetVerticalFlip", *flip_v)?;
                std::thread::sleep(SETTLE);
                let state = session.read(serial)?;
                check_readback(action, &state)?;
                Ok(ExulusUsbResult::State(state))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(serial: &str, description: &str) -> ExulusDeviceInfo {
        ExulusDeviceInfo {
            serial: serial.into(),
            description: description.into(),
        }
    }

    #[test]
    fn hd_device_list_parses_pairs() {
        assert!(parse_hd_device_list("").is_empty());
        assert!(parse_hd_device_list("\0\0").is_empty());
        assert!(parse_hd_device_list(" , ").is_empty());
        assert_eq!(
            parse_hd_device_list("M00123456,EXULUS-HD2"),
            vec![info("M00123456", "EXULUS-HD2")]
        );
        assert_eq!(
            parse_hd_device_list(" A1 , HD2 ,B2,HD4,"),
            vec![info("A1", "HD2"), info("B2", "HD4")]
        );
        // A trailing serial without its description is kept.
        assert_eq!(
            parse_hd_device_list("A1,HD2,B2"),
            vec![info("A1", "HD2"), info("B2", "")]
        );
    }

    fn write(kind: ExulusUsbKind) -> ExulusUsbRequest {
        ExulusUsbRequest {
            kind,
            action: ExulusUsbAction::Write {
                serial: "A1".into(),
                phase_stroke: Some(PhaseStrokeMode::FullWave),
                flip_h: true,
                flip_v: false,
                test_pattern_off: true,
                save_default: false,
            },
        }
    }

    #[test]
    fn requests_are_checked_before_any_sdk_call() {
        validate_request(&write(ExulusUsbKind::Hd)).unwrap();
        assert!(validate_request(&write(ExulusUsbKind::Se)).is_err());
        validate_serial("M00 123").unwrap();
        validate_serial(&"9".repeat(128)).unwrap();
        for bad in [
            "",
            "  ",
            " A1",
            "A1 ",
            "x\0y",
            "a\tb",
            &"9".repeat(129),
            "Ü",
        ] {
            assert!(
                validate_request(&ExulusUsbRequest {
                    kind: ExulusUsbKind::Hd,
                    action: ExulusUsbAction::Read { serial: bad.into() },
                })
                .is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn request_round_trips_through_the_helper_json() {
        let request = write(ExulusUsbKind::Hd);
        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"action\":\"write\""), "{json}");
        assert_eq!(
            serde_json::from_str::<ExulusUsbRequest>(&json).unwrap(),
            request
        );
        let result: Result<ExulusUsbResult, String> = Ok(ExulusUsbResult::Devices(vec![]));
        let json = serde_json::to_string(&result).unwrap();
        assert_eq!(
            serde_json::from_str::<Result<ExulusUsbResult, String>>(&json).unwrap(),
            result
        );
    }

    #[test]
    fn readback_must_match_every_written_value() {
        let request = write(ExulusUsbKind::Hd);
        let good = ExulusUsbState {
            serial: "A1".into(),
            phase_stroke: Some(PhaseStrokeMode::FullWave),
            flip_h: true,
            flip_v: false,
            test_pattern: Some(false),
        };
        check_readback(&request.action, &good).unwrap();
        let bad = [
            ExulusUsbState {
                phase_stroke: Some(PhaseStrokeMode::HalfWave),
                ..good.clone()
            },
            ExulusUsbState {
                flip_h: false,
                ..good.clone()
            },
            ExulusUsbState {
                flip_v: true,
                ..good.clone()
            },
            ExulusUsbState {
                test_pattern: Some(true),
                ..good.clone()
            },
            ExulusUsbState {
                test_pattern: None,
                ..good.clone()
            },
            ExulusUsbState {
                serial: "B2".into(),
                ..good.clone()
            },
        ];
        for state in bad {
            let e = check_readback(&request.action, &state).unwrap_err();
            assert!(e.contains("unverified"), "{e}");
        }
    }

    #[test]
    fn deviations_name_what_the_mapping_does_not_expect() {
        let mut state = ExulusUsbState {
            serial: "A1".into(),
            phase_stroke: Some(PhaseStrokeMode::FullWave),
            flip_h: false,
            flip_v: false,
            test_pattern: Some(false),
        };
        assert!(state.deviations().is_empty());
        assert_eq!(
            state.summary(),
            "A1 · Full Wave (2π) · flip off · test pattern off"
        );
        state.test_pattern = Some(true);
        state.flip_v = true;
        assert_eq!(
            state.deviations(),
            vec!["test pattern ON (HDMI ignored)", "V-flip on"]
        );
    }
}
