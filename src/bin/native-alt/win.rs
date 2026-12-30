//! Windows-only synthetic Rich Edit diagnostic. Not a replacement GUI.
//!
//! All Win32 handles belong to the single UI thread. The window holds a
//! non-owning pointer to a Box<State> whose owner lives until after DestroyWindow.
//! Callbacks use shared State + Cell/RefCell (no exclusive Rust reference held
//! across synchronous Win32 messages). No data files or networking are used.
use super::contract::{self, Action, Editors, Operations, Shortcut};
use std::cell::{Cell, RefCell};
use std::ffi::{c_void, OsStr};
use std::mem::{size_of, zeroed};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{FreeLibrary, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Controls::{
    DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, ODT_BUTTON,
};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::Ime::{ImmGetContext, ImmGetOpenStatus, ImmReleaseContext};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetFocus, GetKeyState, IsWindowEnabled, SetFocus, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// windows-sys 0.61.2 does not expose these Rich Edit messages/structs.
// Exact documented field order/constants read from Windows SDK 10.0.26100.0
// um/Richedit.h (same declarations in installed 10.0.28000.0). The header explicitly uses pshpack4.h / packing 4.
// No hand-declared function or COM vtable. All messages go through
// windows-sys SendMessageW; stack structs live for the synchronous call.
const EM_EXLIMITTEXT: u32 = WM_USER + 53;
const EM_SETBKGNDCOLOR: u32 = WM_USER + 67;
const EM_SETCHARFORMAT: u32 = WM_USER + 68;
const EM_SETTEXTMODE: u32 = WM_USER + 89;
const EM_GETTEXTMODE: u32 = WM_USER + 90;
const EM_GETTEXTEX: u32 = WM_USER + 94;
const EM_GETTEXTLENGTHEX: u32 = WM_USER + 95;
const TM_PLAINTEXT: usize = 1;
const TM_MULTILEVELUNDO: usize = 8;
const TM_MULTICODEPAGE: usize = 32;
const GT_RAWTEXT: u32 = 4;
const GTL_PRECISE: u32 = 2;
const GTL_NUMBYTES: u32 = 16;
const CFM_COLOR: u32 = 0x40000000;
const CFM_FACE: u32 = 0x20000000;
const CFM_SIZE: u32 = 0x80000000;
const ES_NOOLEDRAGDROP: u32 = 8;
const UTF16_CODEPAGE: u32 = 1200;

#[repr(C, packed(4))]
struct CharFormatW {
    size: u32,
    mask: u32,
    effects: u32,
    height: i32,
    offset: i32,
    text_color: u32,
    charset: u8,
    pitch_and_family: u8,
    face: [u16; 32],
}
#[repr(C, packed(4))]
struct GetTextLengthEx {
    flags: u32,
    codepage: u32,
}
#[repr(C, packed(4))]
struct GetTextEx {
    bytes: u32,
    flags: u32,
    codepage: u32,
    default_char: *const u8,
    used_default: *mut i32,
}
// SDK x64 C layout, source-level guard only until compiled.
#[cfg(target_pointer_width = "64")]
const _: [(); 92] = [(); size_of::<CharFormatW>()];
#[cfg(target_pointer_width = "64")]
const _: [(); 28] = [(); size_of::<GetTextEx>()];
#[cfg(target_pointer_width = "64")]
const _: [(); 12] = [(); std::mem::offset_of!(GetTextEx, default_char)];
#[cfg(target_pointer_width = "64")]
const _: [(); 20] = [(); std::mem::offset_of!(GetTextEx, used_default)];
const _: [(); 8] = [(); size_of::<GetTextLengthEx>()];

const APP: i32 = 101;
const OFFLINE: i32 = 102;
const BROWSER: i32 = 103;
const SEARCH: i32 = 104;
const HISTORY: i32 = 105;
const CATEGORY: i32 = 106;
const FORMAT: i32 = 107;
const MINIFY: i32 = 108;
const VALIDATE: i32 = 109;
const CSV: i32 = 110;
const MORE: i32 = 111;
const TAB: i32 = 112;
const CLOSE_TAB: i32 = 113;
const NEW_TAB: i32 = 114;
const SNIPPETS: i32 = 115;
const HEADING: i32 = 116;
const FAVORITE: i32 = 117;
const DESCRIPTION: i32 = 118;
const INPUT_LABEL: i32 = 119;
const INPUT: i32 = 120;
const OUTPUT_LABEL: i32 = 121;
const OUTPUT: i32 = 122;
const RUN: i32 = 123;
const COPY: i32 = 124;
const OUTPUT_INPUT: i32 = 125;
const UNDO: i32 = 126;
const REDO: i32 = 127;
const CLEAR: i32 = 128;
const FILES: i32 = 129;
const AUTORUN: i32 = 130;
const STATUS: i32 = 131;
const TITLE: &str = "DevTextTools - every text & dev tool, offline";
const WINDOW_CLASS: &str = "DevTextToolsNativeAltDiagnostic";
const WINDOW_STYLE: u32 = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
const MIN_CLIENT: (i32, i32) = (880, 500);
const DEFAULT_CLIENT: (i32, i32) = (1180, 760);

#[derive(Clone, Copy)]
enum Kind {
    Label,
    Editor,
    Button,
    Search,
    Check,
}
#[derive(Clone, Copy)]
struct Def {
    id: i32,
    label: &'static str,
    kind: Kind,
    enabled: bool,
}
const fn def(id: i32, label: &'static str, kind: Kind, enabled: bool) -> Def {
    Def {
        id,
        label,
        kind,
        enabled,
    }
}
// Creation order places each real accessible label immediately before its
// editor HWND; UIA Name/TextPattern association must still be observed.
const DEFS: &[Def] = &[
    def(APP, "DevTextTools", Kind::Label, true),
    def(OFFLINE, "OFFLINE", Kind::Label, true),
    def(BROWSER, "Tool browser", Kind::Button, false),
    def(SEARCH, "Search tools...   Ctrl+K", Kind::Search, false),
    def(HISTORY, "History (0)", Kind::Button, false),
    def(CATEGORY, "Developer / Format", Kind::Label, true),
    def(FORMAT, "JSON Format / Beautify", Kind::Button, false),
    def(MINIFY, "JSON Minify", Kind::Button, false),
    def(VALIDATE, "JSON Validate + Stats", Kind::Button, false),
    def(CSV, "JSON Array → CSV", Kind::Button, false),
    def(MORE, "More tools...", Kind::Button, false),
    def(TAB, "JSON Format / Beautify", Kind::Button, false),
    def(CLOSE_TAB, "×", Kind::Button, false),
    def(NEW_TAB, "+ New tab", Kind::Button, false),
    def(SNIPPETS, "Snippets...", Kind::Button, false),
    def(HEADING, "JSON Format / Beautify", Kind::Label, true),
    def(FAVORITE, "Add favorite", Kind::Button, false),
    def(
        DESCRIPTION,
        "Pretty-print JSON with 2-space indent. Also validates it.",
        Kind::Label,
        true,
    ),
    def(INPUT_LABEL, "&Input", Kind::Label, true),
    def(INPUT, "", Kind::Editor, true),
    def(OUTPUT_LABEL, "&Output", Kind::Label, true),
    def(OUTPUT, "", Kind::Editor, true),
    def(RUN, "Run  Ctrl+Enter", Kind::Button, true),
    def(COPY, "Copy output", Kind::Button, true),
    def(OUTPUT_INPUT, "Output → Input", Kind::Button, true),
    def(UNDO, "Undo", Kind::Button, true),
    def(REDO, "Redo", Kind::Button, true),
    def(CLEAR, "Clear", Kind::Button, true),
    def(FILES, "Files / PDF...", Kind::Button, false),
    def(AUTORUN, "Auto-run on paste", Kind::Check, false),
    def(STATUS, "Ready · local workspace", Kind::Label, true),
];

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
}

#[derive(Clone, Copy)]
struct Palette {
    canvas: u32,
    control: u32,
    editor: u32,
    text: u32,
    muted: u32,
    green: u32,
    green_dim: u32,
    edge: u32,
    focus: u32,
    high: bool,
}
impl Palette {
    // SAFETY: SystemParametersInfoW is given a live SDK-sized structure.
    // GetSysColor returns value colors, no ownership of system brushes.
    unsafe fn read() -> Result<Self, &'static str> {
        let mut high = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            dwFlags: 0,
            lpszDefaultScheme: null_mut(),
        };
        if SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            high.cbSize,
            (&mut high as *mut HIGHCONTRASTW).cast(),
            0,
        ) == 0
        {
            return Err("Cannot verify system contrast.");
        }
        if high.dwFlags & HCF_HIGHCONTRASTON != 0 {
            Ok(Self {
                canvas: GetSysColor(COLOR_WINDOW),
                control: GetSysColor(COLOR_BTNFACE),
                editor: GetSysColor(COLOR_WINDOW),
                text: GetSysColor(COLOR_WINDOWTEXT),
                muted: GetSysColor(COLOR_WINDOWTEXT),
                green: GetSysColor(COLOR_HIGHLIGHT),
                green_dim: GetSysColor(COLOR_HIGHLIGHT),
                edge: GetSysColor(COLOR_WINDOWTEXT),
                focus: GetSysColor(COLOR_HIGHLIGHT),
                high: true,
            })
        } else {
            Ok(Self {
                canvas: rgb(0, 0, 0),
                control: rgb(24, 28, 31),
                editor: rgb(8, 10, 12),
                text: rgb(243, 245, 246),
                muted: rgb(174, 184, 191),
                green: rgb(98, 231, 156),
                green_dim: rgb(18, 51, 33),
                edge: rgb(102, 114, 122),
                focus: rgb(182, 246, 208),
                high: false,
            })
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
fn px(logical: i32, dpi: u32) -> i32 {
    logical.saturating_mul(dpi as i32) / 96
}
fn plain(path: &Path, directory: bool) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| {
        m.file_attributes() & 0x400 == 0 && if directory { m.is_dir() } else { m.is_file() }
    })
}

// Only the fixed synthetic guest fixture and explicit mode. Never call the
// production path/data resolver; no personal files or persistence.
fn fixture_admitted() -> bool {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 1
        || args[0] != OsStr::new("--native-alt-diagnostic")
        || std::env::var_os("USERNAME").as_deref() != Some(OsStr::new("QualificationQA"))
        || std::env::var_os("DEVTEXTTOOLS_DATA_DIR").is_some()
    {
        return false;
    }
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return false;
    };
    let local = std::path::PathBuf::from(local);
    let temp = local.join("Temp");
    let fixture = temp.join("DTTNativeAltQualification");
    let expected = fixture.join("DevTextTools-NativeAlt-Diagnostic.exe");
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Ok(cwd) = std::env::current_dir() else {
        return false;
    };
    let Ok(canonical_temp) = temp.canonicalize() else {
        return false;
    };
    let Ok(canonical_fixture) = fixture.canonicalize() else {
        return false;
    };
    let Ok(canonical_expected) = expected.canonicalize() else {
        return false;
    };
    if !plain(&temp, true)
        || !plain(&fixture, true)
        || !plain(&expected, false)
        || std::env::temp_dir().canonicalize().ok().as_ref() != Some(&canonical_temp)
        || exe.canonicalize().ok().as_ref() != Some(&canonical_expected)
        || cwd.canonicalize().ok().as_ref() != Some(&canonical_fixture)
        || local.join("DevTextTools").try_exists().ok() != Some(false)
        || local
            .join("Programs")
            .join("DevTextTools")
            .try_exists()
            .ok()
            != Some(false)
    {
        return false;
    }
    let Ok(mut entries) = std::fs::read_dir(&fixture) else {
        return false;
    };
    matches!(entries.next(), Some(Ok(e)) if e.file_name() == OsStr::new("DevTextTools-NativeAlt-Diagnostic.exe"))
        && entries.next().is_none()
}

// SAFETY: hwnd belongs to this thread's Rich Edit control. The byte count
// uses the documented Unicode precise-length message; buffer is allocated
// before synchronous SendMessageW. Returned length and NUL terminator are
// checked before slicing, never decode a partial response.
unsafe fn get_text(hwnd: HWND) -> Result<String, &'static str> {
    let length = GetTextLengthEx {
        flags: GTL_PRECISE | GTL_NUMBYTES,
        codepage: UTF16_CODEPAGE,
    };
    let bytes = SendMessageW(
        hwnd,
        EM_GETTEXTLENGTHEX,
        (&length as *const GetTextLengthEx) as usize,
        0,
    );
    if bytes < 0 || bytes % 2 != 0 {
        return Err("Invalid native text length.");
    }
    let units = (bytes as usize / 2)
        .checked_add(1)
        .ok_or("Text is too large.")?;
    let buffer_bytes = units
        .checked_mul(2)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or("Text is too large.")?;
    let mut buffer = Vec::<u16>::new();
    buffer
        .try_reserve_exact(units)
        .map_err(|_| "Not enough memory for text.")?;
    buffer.resize(units, 0);
    let get = GetTextEx {
        bytes: buffer_bytes,
        flags: GT_RAWTEXT,
        codepage: UTF16_CODEPAGE,
        default_char: null(),
        used_default: null_mut(),
    };
    let got = SendMessageW(
        hwnd,
        EM_GETTEXTEX,
        (&get as *const GetTextEx) as usize,
        buffer.as_mut_ptr() as isize,
    );
    let count = usize::try_from(got).map_err(|_| "Could not read native text.")?;
    if count != units - 1 || count >= buffer.len() || buffer[count] != 0 {
        return Err("Native text length did not match; no operation performed.");
    }
    contract::decode_native(&buffer[..count])
}

unsafe fn put_text(hwnd: HWND, value: &str) -> Result<(), &'static str> {
    let units = contract::encode_native(value)?;
    if SetWindowTextW(hwnd, units.as_ptr()) == 0 || get_text(hwnd)?.as_str() != value {
        return Err("Native text did not round-trip.");
    }
    Ok(())
}

struct State {
    hwnd: Cell<HWND>,
    last_focus: Cell<HWND>,
    children: RefCell<Vec<(i32, HWND)>>,
    palette: Cell<Palette>,
    background: Cell<HBRUSH>,
    proportional: Cell<HFONT>,
    heading: Cell<HFONT>,
    dpi: Cell<u32>,
    history: RefCell<Operations>,
    boundary_failed: Cell<bool>,
}
impl State {
    fn new(palette: Palette, background: HBRUSH) -> Self {
        Self {
            hwnd: Cell::new(null_mut()),
            last_focus: Cell::new(null_mut()),
            children: RefCell::new(Vec::new()),
            palette: Cell::new(palette),
            background: Cell::new(background),
            proportional: Cell::new(null_mut()),
            heading: Cell::new(null_mut()),
            dpi: Cell::new(0),
            history: RefCell::new(Operations::default()),
            boundary_failed: Cell::new(false),
        }
    }
    fn child(&self, id: i32) -> HWND {
        self.children
            .try_borrow()
            .ok()
            .and_then(|c| c.iter().find(|(n, _)| *n == id).map(|(_, h)| *h))
            .unwrap_or(null_mut())
    }
    unsafe fn owned_focus(&self, child: HWND) -> bool {
        !child.is_null()
            && IsChild(self.hwnd.get(), child) != 0
            && self.children.try_borrow().ok().is_some_and(|children| {
                children.iter().any(|(_, h)| *h == child)
            })
            && IsWindowVisible(child) != 0
            && IsWindowEnabled(child) != 0
    }
    unsafe fn active(&self) -> bool {
        !self.hwnd.get().is_null()
            && GetActiveWindow() == self.hwnd.get()
            && GetForegroundWindow() == self.hwnd.get()
    }
    unsafe fn restore_focus(&self) {
        if !self.active() || GetFocus() != self.hwnd.get() {
            return;
        }
        let previous = self.last_focus.get();
        let target = if self.owned_focus(previous) {
            previous
        } else {
            self.child(INPUT)
        };
        if self.owned_focus(target) {
            SetFocus(target);
        }
    }
    // Conservatively leave editor shortcuts to the IME whenever it is open.
    // No claim of composition-state detection or IME qualification yet.
    unsafe fn ime_open(&self, focused: HWND) -> bool {
        if focused != self.child(INPUT) && focused != self.child(OUTPUT) {
            return false;
        }
        let ime = ImmGetContext(focused);
        if ime.is_null() {
            return false;
        }
        let open = ImmGetOpenStatus(ime) != 0;
        ImmReleaseContext(focused, ime);
        open
    }
    fn status(&self, message: &str) {
        let hwnd = self.child(STATUS);
        if !hwnd.is_null() {
            unsafe {
                SetWindowTextW(hwnd, wide(message).as_ptr());
            }
        }
    }
    // No reference into the RefCell crosses any Win32 message.
    unsafe fn create_children(&self, instance: *mut c_void) -> Result<(), &'static str> {
        for d in DEFS {
            let (class, style, ex) = match d.kind {
                Kind::Label => (
                    "STATIC",
                    if d.id == INPUT_LABEL || d.id == OUTPUT_LABEL {
                        0
                    } else {
                        0x80
                    },
                    0,
                ),
                Kind::Editor => (
                    "RICHEDIT50W",
                    WS_TABSTOP
                        | WS_VSCROLL
                        | ES_MULTILINE as u32
                        | ES_AUTOVSCROLL as u32
                        | ES_WANTRETURN as u32
                        | ES_NOOLEDRAGDROP,
                    WS_EX_CLIENTEDGE,
                ),
                Kind::Button => ("BUTTON", BS_OWNERDRAW as u32, 0),
                Kind::Search => ("EDIT", ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE),
                Kind::Check => ("BUTTON", BS_AUTOCHECKBOX as u32, 0),
            };
            let flags = WS_CHILD
                | WS_VISIBLE
                | style
                | if d.enabled {
                    if matches!(d.kind, Kind::Button) {
                        WS_TABSTOP
                    } else {
                        0
                    }
                } else {
                    WS_DISABLED
                };
            let child = CreateWindowExW(
                ex,
                wide(class).as_ptr(),
                wide(d.label).as_ptr(),
                flags,
                0,
                0,
                1,
                1,
                self.hwnd.get(),
                d.id as usize as HMENU,
                instance,
                null(),
            );
            if child.is_null() {
                return Err("Cannot create native control.");
            }
            self.children.borrow_mut().push((d.id, child));
            if matches!(d.kind, Kind::Editor) {
                let mode = TM_PLAINTEXT | TM_MULTILEVELUNDO | TM_MULTICODEPAGE;
                if SendMessageW(child, EM_SETTEXTMODE, mode, 0) != 0
                    || SendMessageW(child, EM_GETTEXTMODE, 0, 0) as usize & mode != mode
                {
                    return Err("Cannot set Unicode plain-text editor mode.");
                }
                // Do not rely on the legacy default 32/64 KiB edit limit.
                SendMessageW(child, EM_EXLIMITTEXT, 0, i32::MAX as isize);
                if get_text(child)?.as_str() != "" {
                    return Err("Native editor was not empty.");
                }
            }
        }
        Ok(())
    }

    unsafe fn set_fonts_and_colors(&self, force: bool) -> Result<(), &'static str> {
        let dpi = GetDpiForWindow(self.hwnd.get());
        if dpi == 0 {
            return Err("Cannot verify window DPI.");
        }
        if self.dpi.get() == dpi && !force {
            return Ok(());
        }
        let font = CreateFontW(
            -px(14, dpi),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            0,
            0,
            wide("Segoe UI").as_ptr(),
        );
        let heading = CreateFontW(
            -px(20, dpi),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            0,
            0,
            wide("Segoe UI").as_ptr(),
        );
        if font.is_null() || heading.is_null() {
            if !font.is_null() {
                DeleteObject(font.cast());
            }
            if !heading.is_null() {
                DeleteObject(heading.cast());
            }
            return Err("Cannot create native UI font.");
        }
        let old_font = self.proportional.replace(font);
        let old_heading = self.heading.replace(heading);
        self.dpi.set(dpi);
        let palette = self.palette.get();
        for d in DEFS {
            let child = self.child(d.id);
            if child.is_null() {
                continue;
            }
            if matches!(d.kind, Kind::Editor) {
                // CHARFORMATW default plain-text style, not custom text rasterization.
                // 14 logical pixels = 10.5pt = 210 twips; Rich Edit scales on DPI.
                let mut format = CharFormatW {
                    size: size_of::<CharFormatW>() as u32,
                    mask: CFM_COLOR | CFM_FACE | CFM_SIZE,
                    effects: 0,
                    height: 210,
                    offset: 0,
                    text_color: palette.text,
                    charset: DEFAULT_CHARSET,
                    pitch_and_family: 0,
                    face: [0; 32],
                };
                for (slot, letter) in format.face.iter_mut().zip("Consolas".encode_utf16()) {
                    *slot = letter;
                }
                SendMessageW(child, EM_SETBKGNDCOLOR, 0, palette.editor as isize);
                if SendMessageW(
                    child,
                    EM_SETCHARFORMAT,
                    0,
                    (&format as *const CharFormatW) as isize,
                ) == 0
                {
                    self.boundary_failed.set(true);
                    self.status("Native editor style could not be verified. Diagnostic stopped.");
                }
            } else {
                let selected = if d.id == APP || d.id == HEADING {
                    heading
                } else {
                    font
                };
                SendMessageW(child, WM_SETFONT, selected as usize, 1);
            }
        }
        // Children have all been switched away before prior GDI fonts released.
        if !old_font.is_null() {
            DeleteObject(old_font.cast());
        }
        if !old_heading.is_null() {
            DeleteObject(old_heading.cast());
        }
        if self.boundary_failed.get() {
            return Err("Native editor style unavailable.");
        }
        Ok(())
    }

    unsafe fn layout(&self) {
        let dpi = GetDpiForWindow(self.hwnd.get());
        if dpi == 0 || self.child(INPUT).is_null() {
            return;
        }
        let mut rc = RECT::default();
        if GetClientRect(self.hwnd.get(), &mut rc) == 0 {
            return;
        }
        let w = rc.right.saturating_mul(96) / (dpi as i32);
        let h = rc.bottom.saturating_mul(96) / (dpi as i32);
        let pos = |id, x, y, cw: i32, ch: i32| {
            let hwnd = self.child(id);
            if !hwnd.is_null() {
                MoveWindow(
                    hwnd,
                    px(x, dpi),
                    px(y, dpi),
                    px(cw.max(1), dpi),
                    px(ch.max(1), dpi),
                    1,
                );
            }
        };
        pos(APP, 10, 10, 120, 30);
        pos(OFFLINE, 132, 16, 50, 20);
        pos(BROWSER, 184, 9, 98, 31);
        pos(SEARCH, 290, 12, (w - 460).max(100), 25);
        pos(HISTORY, w - 162, 9, 86, 31);
        pos(CATEGORY, 8, 58, 128, 29);
        pos(FORMAT, 136, 59, 164, 31);
        pos(MINIFY, 308, 59, 88, 31);
        pos(VALIDATE, 404, 59, 160, 31);
        pos(CSV, 572, 59, 134, 31);
        pos(MORE, 714, 59, 96, 31);
        pos(TAB, 8, 108, 164, 31);
        pos(CLOSE_TAB, 180, 113, 29, 22);
        pos(NEW_TAB, 217, 108, 86, 31);
        pos(SNIPPETS, 311, 108, 87, 31);
        pos(HEADING, 8, 158, 210, 29);
        pos(FAVORITE, 222, 157, 96, 31);
        pos(DESCRIPTION, 8, 196, (w - 16).max(1), 22);
        let editor_top = 252;
        let editor_height = (h - 397).max(90);
        let half = (w - 24) / 2;
        pos(INPUT_LABEL, 8, 225, half, 25);
        pos(INPUT, 8, editor_top, half, editor_height);
        pos(OUTPUT_LABEL, 16 + half, 225, half, 25);
        pos(OUTPUT, 16 + half, editor_top, half, editor_height);
        let bottom = h - 88;
        pos(RUN, 10, bottom, 116, 31);
        pos(COPY, 134, bottom, 97, 31);
        pos(OUTPUT_INPUT, 239, bottom, 115, 31);
        pos(UNDO, 362, bottom, 54, 31);
        pos(REDO, 424, bottom, 54, 31);
        pos(CLEAR, 486, bottom, 50, 31);
        pos(FILES, 544, bottom, 94, 31);
        pos(AUTORUN, 10, h - 38, 140, 26);
        pos(STATUS, 150, h - 38, (w - 158).max(1), 26);
        InvalidateRect(self.hwnd.get(), null(), 1);
    }

    unsafe fn command(&self, id: i32) {
        if self.boundary_failed.get() {
            self.status("Native text boundary failed. Close the diagnostic.");
            return;
        }
        if id == COPY {
            let output = self.child(OUTPUT);
            let Ok(text) = get_text(output) else {
                self.status("Cannot read output; not copied.");
                return;
            };
            if text.is_empty() {
                self.status("No output to copy.");
                return;
            }
            if contract::validate_model(&text).is_err() {
                self.status("Unsupported output; not copied.");
                return;
            }
            // Use the same locked Unicode clipboard writer as the ordinary GUI,
            // rather than Rich Edit WM_COPY (which repacks LF as CRLF).
            // No selection mutation or native typing undo change.
            if clipboard_win::set_clipboard(clipboard_win::formats::Unicode, text.as_str()).is_err() {
                self.status("Could not write clipboard.");
                return;
            }
            let copied: Result<String, _> =
                clipboard_win::get_clipboard(clipboard_win::formats::Unicode);
            self.status(match copied {
                Ok(value) if value.as_bytes() == text.as_bytes() => "Copied exact LF output.",
                _ => "Clipboard exact text not confirmed.",
            });
            return;
        }
        let action = match id {
            RUN => Action::Run,
            OUTPUT_INPUT => Action::OutputToInput,
            CLEAR => Action::Clear,
            UNDO => Action::Undo,
            REDO => Action::Redo,
            _ => return,
        };
        let input = self.child(INPUT);
        let output = self.child(OUTPUT);
        let (Ok(i), Ok(o)) = (get_text(input), get_text(output)) else {
            self.status("Native text is unsupported; operation refused.");
            return;
        };
        let current = Editors {
            input: i,
            output: o,
        };
        // Keep the application snapshot history once; do not clone all past
        // large text buffers on each action. Drop the RefCell borrow before
        // any synchronous native message can reenter the window procedure.
        let result = {
            let Ok(mut history) = self.history.try_borrow_mut() else {
                return;
            };
            history.apply(action, &current)
        };
        let (next, status) = match result {
            Ok(result) => result,
            Err(error) => {
                self.status(&error);
                return;
            }
        };
        // Preserve native typing caret/undo when an editor's value did not change.
        let apply = (next.input == current.input || put_text(input, &next.input).is_ok())
            && (next.output == current.output || put_text(output, &next.output).is_ok());
        if !apply {
            // Restore exact prior model where representable; refuse subsequent
            // operations on any mismatch. No production data is involved.
            let _ = put_text(input, &current.input);
            let _ = put_text(output, &current.output);
            self.boundary_failed.set(true);
            self.status("Native text round-trip failed. Diagnostic stopped.");
            return;
        }
        // Native round-trip succeeded; the previously recorded action is valid.
        self.status(&status);
    }

    unsafe fn draw_button(&self, d: &DRAWITEMSTRUCT) -> bool {
        if d.CtlType != ODT_BUTTON {
            return false;
        }
        let Some(info) = DEFS
            .iter()
            .find(|x| x.id == d.CtlID as i32 && matches!(x.kind, Kind::Button))
        else {
            return false;
        };
        let p = self.palette.get();
        let selected = info.id == FORMAT || info.id == TAB || d.itemState & ODS_SELECTED != 0;
        let disabled = d.itemState & ODS_DISABLED != 0;
        let focus = d.itemState & ODS_FOCUS != 0;
        let bg = if info.id == RUN {
            p.green
        } else if selected {
            p.green_dim
        } else {
            p.control
        };
        let fg = if p.high {
            if info.id == RUN || selected {
                GetSysColor(COLOR_HIGHLIGHTTEXT)
            } else {
                GetSysColor(COLOR_BTNTEXT)
            }
        } else if info.id == RUN {
            rgb(0, 0, 0)
        } else if disabled && !selected {
            p.muted
        } else {
            p.text
        };
        let background = CreateSolidBrush(bg);
        let edge = CreateSolidBrush(if focus { p.focus } else { p.edge });
        if background.is_null() || edge.is_null() {
            if !background.is_null() {
                DeleteObject(background.cast());
            }
            if !edge.is_null() {
                DeleteObject(edge.cast());
            }
            return false;
        }
        FillRect(d.hDC, &d.rcItem, background);
        FrameRect(d.hDC, &d.rcItem, edge);
        DeleteObject(background.cast());
        DeleteObject(edge.cast());
        let font = self.proportional.get();
        let old = if font.is_null() {
            null_mut()
        } else {
            SelectObject(d.hDC, font.cast())
        };
        SetBkMode(d.hDC, TRANSPARENT as i32);
        SetTextColor(d.hDC, fg);
        let mut rect = d.rcItem;
        rect.left += 3;
        rect.right -= 3;
        DrawTextW(
            d.hDC,
            wide(info.label).as_ptr(),
            -1,
            &mut rect,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
        if !old.is_null() {
            SelectObject(d.hDC, old);
        }
        if focus {
            let mut r = d.rcItem;
            r.left += 3;
            r.right -= 3;
            r.top += 3;
            r.bottom -= 3;
            DrawFocusRect(d.hDC, &r);
        }
        true
    }
}

// SAFETY: called only by the registered class with documented message
// contracts. State is live until after the message loop and window destruction.
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        if l == 0 {
            return 0;
        }
        let create = &*(l as *const CREATESTRUCTW);
        let ptr = create.lpCreateParams as *const State;
        if ptr.is_null() {
            return 0;
        }
        (*ptr).hwnd.set(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != ptr as isize {
            (*ptr).hwnd.set(null_mut());
            return 0;
        }
        let result = DefWindowProcW(hwnd, msg, w, l);
        if result == 0 {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            (*ptr).hwnd.set(null_mut());
        }
        return result;
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let state = &*ptr;
    match msg {
        WM_ACTIVATE => {
            if (w & 0xffff) == WA_INACTIVE as usize {
                let focus = GetFocus();
                if state.owned_focus(focus) {
                    state.last_focus.set(focus);
                }
            }
            let result = DefWindowProcW(hwnd, msg, w, l);
            if (w & 0xffff) != WA_INACTIVE as usize {
                state.restore_focus();
            }
            result
        }
        WM_SETFOCUS => {
            let result = DefWindowProcW(hwnd, msg, w, l);
            state.restore_focus();
            result
        }
        WM_SIZE => {
            state.layout();
            0
        }
        WM_GETMINMAXINFO if l != 0 => {
            let dpi = GetDpiForWindow(hwnd);
            if dpi > 0 {
                let mut rect = RECT {
                    left: 0,
                    top: 0,
                    right: px(MIN_CLIENT.0, dpi),
                    bottom: px(MIN_CLIENT.1, dpi),
                };
                if AdjustWindowRectExForDpi(&mut rect, WINDOW_STYLE, 0, 0, dpi) != 0 {
                    let info = &mut *(l as *mut MINMAXINFO);
                    info.ptMinTrackSize.x = rect.right - rect.left;
                    info.ptMinTrackSize.y = rect.bottom - rect.top;
                }
            }
            0
        }
        WM_DPICHANGED if l != 0 => {
            let r = &*(l as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            if state.set_fonts_and_colors(false).is_err() {
                state.boundary_failed.set(true);
                state.status("Native DPI update unavailable.");
            }
            state.layout();
            0
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            if let Ok(p) = Palette::read() {
                let brush = CreateSolidBrush(p.canvas);
                if !brush.is_null() {
                    let old = state.background.replace(brush);
                    state.palette.set(p);
                    if !old.is_null() {
                        DeleteObject(old.cast());
                    }
                    if state.set_fonts_and_colors(true).is_err() {
                        state.boundary_failed.set(true);
                        state.status("Native contrast update unavailable.");
                    }
                    InvalidateRect(hwnd, null(), 1);
                } else {
                    state.boundary_failed.set(true);
                    state.status("Native contrast brush unavailable.");
                }
            } else {
                state.boundary_failed.set(true);
                state.status("Native contrast could not be verified.");
            }
            0
        }
        WM_ERASEBKGND => {
            let mut r = RECT::default();
            if GetClientRect(hwnd, &mut r) != 0 && !state.background.get().is_null() {
                FillRect(w as HDC, &r, state.background.get());
                1
            } else {
                0
            }
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORBTN => {
            let p = state.palette.get();
            let id = GetDlgCtrlID(l as HWND);
            SetTextColor(
                w as HDC,
                if !p.high && (id == OFFLINE || id == CATEGORY) {
                    p.green
                } else {
                    p.text
                },
            );
            SetBkColor(w as HDC, p.canvas);
            state.background.get() as LRESULT
        }
        WM_DRAWITEM if l != 0 => {
            if state.draw_button(&*(l as *const DRAWITEMSTRUCT)) {
                1
            } else {
                0
            }
        }
        WM_COMMAND => {
            let id = (w & 0xffff) as i32;
            let notification = ((w >> 16) & 0xffff) as u32;
            if notification == BN_CLICKED && l != 0 && state.child(id) == l as HWND {
                state.command(id);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        WM_NCDESTROY => {
            state.hwnd.set(null_mut());
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, w, l)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

pub fn run() -> Result<(), &'static str> {
    if !fixture_admitted() {
        return Err("Native diagnostic requires the fresh synthetic fixture.");
    }
    let _instance = devtexttools::win32::acquire_single_instance()
        .ok_or("Another DevTextTools window is active.")?;
    // SAFETY: single UI thread, system DLL search only; all child windows
    // destroyed before GDI fonts/brushes and Rich Edit module are released.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        ) == 0
        {
            return Err("Per-monitor V2 DPI unavailable.");
        }
        let rich = LoadLibraryExW(
            wide("Msftedit.dll").as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if rich.is_null() {
            return Err("System Rich Edit unavailable.");
        }
        let result = run_window();
        FreeLibrary(rich);
        result
    }
}

unsafe fn run_window() -> Result<(), &'static str> {
    let palette = Palette::read()?;
    let brush = CreateSolidBrush(palette.canvas);
    if brush.is_null() {
        return Err("Cannot allocate window brush.");
    }
    let state = Box::new(State::new(palette, brush));
    let result = window_loop(&state);
    // Destroyed by normal close, or explicit cleanup of owned HWND on error.
    let hwnd = state.hwnd.get();
    if !hwnd.is_null() && IsWindow(hwnd) != 0 {
        DestroyWindow(hwnd);
    }
    for font in [state.proportional.get(), state.heading.get()] {
        if !font.is_null() {
            DeleteObject(font.cast());
        }
    }
    let brush = state.background.get();
    if !brush.is_null() {
        DeleteObject(brush.cast());
    }
    result
}

unsafe fn window_loop(state: &State) -> Result<(), &'static str> {
    let instance = GetModuleHandleW(null());
    if instance.is_null() {
        return Err("Cannot obtain module instance.");
    }
    let class = wide(WINDOW_CLASS);
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hIcon: LoadIconW(instance, 1usize as *const u16),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: class.as_ptr(),
        ..zeroed()
    };
    if RegisterClassW(&wc) == 0 {
        return Err("Cannot register diagnostic class.");
    }
    let dpi = GetDpiForSystem();
    if dpi == 0 {
        return Err("Cannot determine initial DPI.");
    }
    let mut work = RECT::default();
    if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) == 0 {
        return Err("Cannot determine work area.");
    }
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: px(DEFAULT_CLIENT.0, dpi),
        bottom: px(DEFAULT_CLIENT.1, dpi),
    };
    if AdjustWindowRectExForDpi(&mut rect, WINDOW_STYLE, 0, 0, dpi) == 0 {
        return Err("Cannot size diagnostic window.");
    }
    let width = (rect.right - rect.left).min(work.right - work.left);
    let height = (rect.bottom - rect.top).min(work.bottom - work.top);
    if width <= 0 || height <= 0 {
        return Err("Invalid work area.");
    }
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        wide(TITLE).as_ptr(),
        WINDOW_STYLE,
        work.left,
        work.top,
        width,
        height,
        null_mut(),
        null_mut(),
        instance,
        (state as *const State).cast(),
    );
    if hwnd.is_null() {
        return Err("Cannot create native diagnostic window.");
    }
    if AreDpiAwarenessContextsEqual(
        GetWindowDpiAwarenessContext(hwnd),
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    ) == 0
    {
        return Err("Native window DPI mode mismatch.");
    }
    let title = wide(TITLE);
    let mut observed = vec![0u16; title.len()];
    if SetWindowTextW(hwnd, title.as_ptr()) == 0
        || GetWindowTextW(hwnd, observed.as_mut_ptr(), observed.len() as i32)
            != (title.len() - 1) as i32
        || observed != title
    {
        return Err("Native diagnostic title did not round-trip.");
    }
    state.create_children(instance)?;
    state.set_fonts_and_colors(true)?;
    state.layout();
    // Explicit boundary notice available in status before any text interaction.
    state.status(contract::BOUNDARY_NOTICE);
    ShowWindow(hwnd, SW_SHOW);
    UpdateWindow(hwnd);
    let mut msg = MSG::default();
    loop {
        let result = GetMessageW(&mut msg, null_mut(), 0, 0);
        if result == -1 {
            return Err("Native message loop failed.");
        }
        if result == 0 {
            break;
        }
        // Only this foreground top-level window and its own children.
        // Capture last valid focus from ordinary messages, not other windows.
        let focus = GetFocus();
        if state.active() && state.owned_focus(focus) {
            state.last_focus.set(focus);
        }
        if state.active()
            && (msg.hwnd == hwnd || state.owned_focus(msg.hwnd))
            && (focus == hwnd || state.owned_focus(focus))
            && (msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN)
        {
            let alt_context = (msg.lParam & (1isize << 29)) != 0;
            let repeated = (msg.lParam & (1isize << 30)) != 0;
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            let shift = GetKeyState(VK_SHIFT as i32) < 0;
            let alt = GetKeyState(VK_MENU as i32) < 0;
            // AltGr and ordinary system chords remain with Windows.
            let chord = if alt == alt_context {
                contract::shortcut(
                    msg.wParam as u32, msg.message == WM_SYSKEYDOWN,
                    alt_context, ctrl, shift, repeated,
                )
            } else {
                None
            };
            let editor = if focus == hwnd { state.last_focus.get() } else { focus };
            if let Some(chord) = chord.filter(|_| !state.ime_open(editor)) {
                match chord {
                    Shortcut::Input | Shortcut::Output => {
                        let target = state.child(if chord == Shortcut::Input { INPUT } else { OUTPUT });
                        if state.owned_focus(target) {
                            SetFocus(target);
                            if GetFocus() == target {
                                state.last_focus.set(target);
                            } else {
                                state.status("Could not focus editor.");
                            }
                        }
                    }
                    Shortcut::Run => state.command(RUN),
                    Shortcut::ConsumeRepeat => {}
                }
                continue;
            }
        }
        if IsDialogMessageW(hwnd, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if state.boundary_failed.get() {
        Err("Native diagnostic boundary failed.")
    } else {
        Ok(())
    }
}
