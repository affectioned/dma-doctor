//! Minimal direct LeechCore bindings used for hardware-level diagnostics.
//!
//! The `memprocfs` crate's own LeechCore wrapper only reports "LcCreate: fail"
//! on error. For diagnosing a bad card we want more: the extended error info
//! from `LcCreateEx`, FPGA identification options, and raw physical reads that
//! do not depend on the target OS. These bindings mirror `leechcore.h`.

use libloading::Library;
use std::ffi::{c_char, c_void};
use std::path::Path;

const MAX_PATH: usize = 260;
const LC_CONFIG_VERSION: u32 = 0xc0fd_0002;

pub const LC_CONFIG_PRINTF_ENABLED: u32 = 0x01;
pub const LC_CONFIG_PRINTF_V: u32 = 0x02;
pub const LC_CONFIG_PRINTF_VV: u32 = 0x04;
pub const LC_CONFIG_PRINTF_VVV: u32 = 0x08;

pub const LC_OPT_CORE_VERSION_MAJOR: u64 = 0x4000_0005_0000_0000;
pub const LC_OPT_CORE_VERSION_MINOR: u64 = 0x4000_0006_0000_0000;
pub const LC_OPT_CORE_VERSION_REVISION: u64 = 0x4000_0007_0000_0000;
pub const LC_OPT_CORE_ADDR_MAX: u64 = 0x1000_0008_0000_0000;
pub const LC_OPT_FPGA_DEVICE_ID: u64 = 0x0300_0080_0000_0000;
pub const LC_OPT_FPGA_FPGA_ID: u64 = 0x0300_0081_0000_0000;
pub const LC_OPT_FPGA_VERSION_MAJOR: u64 = 0x0300_0082_0000_0000;
pub const LC_OPT_FPGA_VERSION_MINOR: u64 = 0x0300_0083_0000_0000;
pub const LC_OPT_FPGA_ALGO_TINY: u64 = 0x0300_0084_0000_0000;

#[repr(C)]
struct LcConfig {
    dw_version: u32,
    dw_printf_verbosity: u32,
    sz_device: [c_char; MAX_PATH],
    sz_remote: [c_char; MAX_PATH],
    pfn_printf_opt: usize,
    pa_max: u64,
    f_volatile: i32,
    f_writable: i32,
    f_remote: i32,
    f_remote_disable_compress: i32,
    sz_device_name: [c_char; MAX_PATH],
}

/// Header of `LC_CONFIG_ERRORINFO`; a variable-length wide string follows.
#[repr(C)]
struct LcErrorInfo {
    dw_version: u32,
    cb_struct: u32,
    _future_use: [u32; 16],
    f_user_input_request: i32,
    cwsz_user_text: u32,
    // WCHAR wszUserText[] follows
}

type FnCreateEx = unsafe extern "C" fn(*mut LcConfig, *mut *mut LcErrorInfo) -> usize;
type FnClose = unsafe extern "C" fn(usize);
type FnMemFree = unsafe extern "C" fn(*mut c_void);
type FnGetOption = unsafe extern "C" fn(usize, u64, *mut u64) -> i32;
type FnRead = unsafe extern "C" fn(usize, u64, u32, *mut u8) -> i32;

/// A loaded LeechCore library.
pub struct LcLib {
    create_ex: FnCreateEx,
    close: FnClose,
    mem_free: FnMemFree,
    get_option: FnGetOption,
    read: FnRead,
    // Must outlive the function pointers above; dropped last.
    _lib: Library,
}

/// Why opening a device failed.
pub struct OpenError {
    /// Text LeechCore passed back through `LC_CONFIG_ERRORINFO`, if any.
    pub user_text: Option<String>,
}

/// An open LeechCore device handle.
pub struct LcDevice<'a> {
    lib: &'a LcLib,
    h: usize,
    /// Device type as resolved by LeechCore, e.g. "fpga".
    pub device_name: String,
}

impl LcLib {
    pub fn load(path: &Path) -> Result<Self, libloading::Error> {
        // SAFETY: loading LeechCore runs no unsafe global initialisers beyond its
        // own DllMain/constructors, and the symbol types match leechcore.h.
        unsafe {
            let lib = Library::new(path)?;
            Ok(Self {
                create_ex: *lib.get::<FnCreateEx>(b"LcCreateEx\0")?,
                close: *lib.get::<FnClose>(b"LcClose\0")?,
                mem_free: *lib.get::<FnMemFree>(b"LcMemFree\0")?,
                get_option: *lib.get::<FnGetOption>(b"LcGetOption\0")?,
                read: *lib.get::<FnRead>(b"LcRead\0")?,
                _lib: lib,
            })
        }
    }

    /// Open a device such as `fpga` or `fpga://algo=0`. `verbosity` is a mask of
    /// `LC_CONFIG_PRINTF_*`; LeechCore prints its own diagnostics to stdout.
    pub fn open(&self, device: &str, verbosity: u32) -> Result<LcDevice<'_>, OpenError> {
        let mut cfg = LcConfig {
            dw_version: LC_CONFIG_VERSION,
            dw_printf_verbosity: verbosity,
            sz_device: [0; MAX_PATH],
            sz_remote: [0; MAX_PATH],
            pfn_printf_opt: 0,
            pa_max: 0,
            f_volatile: 0,
            f_writable: 0,
            f_remote: 0,
            f_remote_disable_compress: 0,
            sz_device_name: [0; MAX_PATH],
        };
        for (dst, src) in cfg
            .sz_device
            .iter_mut()
            .zip(device.bytes().take(MAX_PATH - 1))
        {
            *dst = src as c_char;
        }
        let mut err: *mut LcErrorInfo = std::ptr::null_mut();
        crate::ui::flush();
        // SAFETY: cfg is a valid, fully initialised LC_CONFIG; err receives an
        // allocation owned by LeechCore which we release with LcMemFree.
        let h = unsafe { (self.create_ex)(&mut cfg, &mut err) };
        let user_text = unsafe { self.take_error_text(err) };
        if h == 0 {
            return Err(OpenError { user_text });
        }
        let name_bytes: Vec<u8> = cfg
            .sz_device_name
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        Ok(LcDevice {
            lib: self,
            h,
            device_name: String::from_utf8_lossy(&name_bytes).into_owned(),
        })
    }

    /// Extract and free the wide-string error text from LcCreateEx.
    unsafe fn take_error_text(&self, err: *mut LcErrorInfo) -> Option<String> {
        if err.is_null() {
            return None;
        }
        // SAFETY: LeechCore returned a valid, cb_struct-sized allocation.
        let text = unsafe {
            let hdr = &*err;
            let n = hdr.cwsz_user_text as usize;
            let hdr_size = std::mem::size_of::<LcErrorInfo>();
            let text_bytes = (hdr.cb_struct as usize).saturating_sub(hdr_size);
            let base = (err as *const u8).add(hdr_size);
            // WCHAR is 2 bytes on Windows, wchar_t may be 4 bytes elsewhere.
            let s = if n == 0 {
                String::new()
            } else if cfg!(windows) || text_bytes < n * 4 {
                let n = n.min(text_bytes / 2);
                String::from_utf16_lossy(std::slice::from_raw_parts(base as *const u16, n))
            } else {
                std::slice::from_raw_parts(base as *const u32, n)
                    .iter()
                    .filter_map(|&c| char::from_u32(c))
                    .collect()
            };
            (self.mem_free)(err as *mut c_void);
            s
        };
        let text = text.trim_matches(char::from(0)).trim().to_string();
        (!text.is_empty()).then_some(text)
    }
}

impl LcDevice<'_> {
    pub fn option(&self, id: u64) -> Option<u64> {
        let mut v = 0u64;
        // SAFETY: valid handle and out pointer.
        let ok = unsafe { (self.lib.get_option)(self.h, id, &mut v) };
        (ok != 0).then_some(v)
    }

    /// Read physical memory; returns `true` on success.
    pub fn read(&self, pa: u64, buf: &mut [u8]) -> bool {
        // SAFETY: buf is valid for buf.len() bytes.
        unsafe { (self.lib.read)(self.h, pa, buf.len() as u32, buf.as_mut_ptr()) != 0 }
    }
}

impl Drop for LcDevice<'_> {
    fn drop(&mut self) {
        // SAFETY: handle came from LcCreateEx and is closed exactly once.
        unsafe { (self.lib.close)(self.h) }
    }
}

/// FPGA board names, indexed by `LC_OPT_FPGA_FPGA_ID` (from LeechCore's
/// device_fpga.c performance profile table).
pub fn fpga_board_name(id: u64) -> &'static str {
    const NAMES: &[&str] = &[
        "SP605 / FT601",
        "PCIeScreamer R1",
        "AC701 / FT601",
        "PCIeScreamer R2",
        "ScreamerM2",
        "NeTV2 RawUDP",
        "Unsupported (#6)",
        "Unsupported (#7)",
        "FT2232H #1",
        "Enigma X1",
        "Enigma X1 (FutureUse)",
        "ScreamerM2x4",
        "PCIeSquirrel",
        "Device #13N",
        "Device #14T",
        "Device #15N",
        "Device #16T",
    ];
    match id {
        0x12..=0x18 => "Driver-supplied profile",
        _ => NAMES.get(id as usize).copied().unwrap_or("Unknown board"),
    }
}

/// Format a PCIe requester ID (bus/device/function) like `lspci` does.
pub fn fmt_bdf(id: u64) -> String {
    format!(
        "{:02x}:{:02x}.{}",
        (id >> 8) & 0xff,
        (id >> 3) & 0x1f,
        id & 0x7
    )
}
