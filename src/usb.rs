//! Look for FTDI FT60x USB 3 bridges (used by nearly all PCILeech FPGA boards)
//! without going through LeechCore. Seeing the USB device — or not — splits
//! "cable/port/power problem" from "FPGA/firmware/PCIe problem".

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const FTDI_VID: u16 = 0x0403;
pub const FT600_PID: u16 = 0x601e;
pub const FT601_PID: u16 = 0x601f;

#[derive(Debug, Clone)]
pub struct UsbDevice {
    pub description: String,
    pub pid: u16,
    /// Negotiated link speed in Mbit/s, when the OS exposes it.
    pub speed_mbps: Option<u32>,
    /// Bound driver / service name, when known.
    pub driver: Option<String>,
    /// Human readable device problem, if the OS reports one.
    pub problem: Option<String>,
    /// Whether this process can open the device node (Linux permissions).
    pub accessible: Option<bool>,
}

pub fn chip_name(pid: u16) -> &'static str {
    match pid {
        FT600_PID => "FT600",
        FT601_PID => "FT601",
        _ => "FT60x",
    }
}

#[cfg(target_os = "linux")]
pub fn scan() -> Result<Vec<UsbDevice>, String> {
    use std::fs;
    let read = |p: &std::path::Path, f: &str| {
        fs::read_to_string(p.join(f))
            .ok()
            .map(|s| s.trim().to_string())
    };
    let mut out = Vec::new();
    let entries = fs::read_dir("/sys/bus/usb/devices")
        .map_err(|e| format!("cannot read /sys/bus/usb/devices: {e}"))?;
    for e in entries.flatten() {
        let p = e.path();
        let (Some(vid), Some(pid)) = (read(&p, "idVendor"), read(&p, "idProduct")) else {
            continue;
        };
        let (Ok(vid), Ok(pid)) = (u16::from_str_radix(&vid, 16), u16::from_str_radix(&pid, 16))
        else {
            continue;
        };
        if vid != FTDI_VID || (pid != FT600_PID && pid != FT601_PID) {
            continue;
        }
        let speed_mbps = read(&p, "speed")
            .and_then(|s| s.parse::<f64>().ok())
            .map(|f| f as u32);
        let accessible = match (read(&p, "busnum"), read(&p, "devnum")) {
            (Some(b), Some(d)) => {
                let node = format!("/dev/bus/usb/{:0>3}/{:0>3}", b, d);
                Some(
                    fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(node)
                        .is_ok(),
                )
            }
            _ => None,
        };
        let product = read(&p, "product").unwrap_or_else(|| chip_name(pid).to_string());
        let manufacturer = read(&p, "manufacturer").unwrap_or_default();
        out.push(UsbDevice {
            description: format!("{manufacturer} {product}").trim().to_string(),
            pid,
            speed_mbps,
            driver: None,
            problem: None,
            accessible,
        });
    }
    Ok(out)
}

#[cfg(windows)]
pub fn scan() -> Result<Vec<UsbDevice>, String> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn prop(set: HDEVINFO, data: &SP_DEVINFO_DATA, id: u32) -> Option<String> {
        let mut buf = [0u16; 1024];
        let mut ty = 0u32;
        // SAFETY: buffer size passed in bytes matches the allocation.
        let ok = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                set,
                data,
                id,
                &mut ty,
                buf.as_mut_ptr() as *mut u8,
                (buf.len() * 2) as u32,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        // REG_SZ / REG_MULTI_SZ: keep the first entry. Device descriptions may be
        // INF-indirect ("@oem.inf,%desc%;Readable Name"): keep the readable part.
        let s: String = String::from_utf16_lossy(&buf);
        let first = s.split('\0').next().unwrap_or("");
        let readable = first.rsplit(';').next().unwrap_or(first).trim();
        (!readable.is_empty()).then(|| readable.to_string())
    }

    let enumerator = wide("USB");
    // SAFETY: plain SetupAPI enumeration; the set is destroyed below.
    let set = unsafe {
        SetupDiGetClassDevsW(
            std::ptr::null(),
            enumerator.as_ptr(),
            std::ptr::null_mut(),
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        )
    };
    if set == INVALID_HANDLE_VALUE as HDEVINFO {
        return Err("SetupDiGetClassDevsW failed".into());
    }
    let mut out = Vec::new();
    let mut idx = 0u32;
    loop {
        let mut data: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        data.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
        // SAFETY: data is correctly sized.
        if unsafe { SetupDiEnumDeviceInfo(set, idx, &mut data) } == 0 {
            break;
        }
        idx += 1;
        let Some(hwid) = (unsafe { prop(set, &data, SPDRP_HARDWAREID) }) else {
            continue;
        };
        let upper = hwid.to_ascii_uppercase();
        let pid = if upper.contains("VID_0403&PID_601F") {
            FT601_PID
        } else if upper.contains("VID_0403&PID_601E") {
            FT600_PID
        } else {
            continue;
        };
        let description = unsafe { prop(set, &data, SPDRP_FRIENDLYNAME) }
            .or_else(|| unsafe { prop(set, &data, SPDRP_DEVICEDESC) })
            .unwrap_or_else(|| chip_name(pid).to_string());
        let driver = unsafe { prop(set, &data, SPDRP_SERVICE) };
        let mut status = 0u32;
        let mut problem_code = 0u32;
        // SAFETY: valid devinst from SetupAPI.
        let cr = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem_code, data.DevInst, 0) };
        let problem = if cr == CR_SUCCESS && (status & DN_HAS_PROBLEM) != 0 {
            Some(describe_cm_problem(problem_code))
        } else if driver.is_none() {
            Some("no driver bound to the device".to_string())
        } else {
            None
        };
        out.push(UsbDevice {
            description,
            pid,
            speed_mbps: None,
            driver,
            problem,
            accessible: None,
        });
    }
    // SAFETY: set came from SetupDiGetClassDevsW.
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    // Windows lists the chip twice: the USB composite parent (usbccgp) and the
    // FTDI interface below it. Hide a healthy parent when its interface is listed.
    let has_interface = |pid: u16| {
        out.iter().any(|d| {
            d.pid == pid
                && !d
                    .driver
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case("usbccgp"))
        })
    };
    let keep: Vec<bool> = out
        .iter()
        .map(|d| {
            let parent = d
                .driver
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("usbccgp"));
            !(parent && d.problem.is_none() && has_interface(d.pid))
        })
        .collect();
    let mut keep = keep.into_iter();
    out.retain(|_| keep.next().unwrap_or(true));
    Ok(out)
}

#[cfg(windows)]
fn describe_cm_problem(code: u32) -> String {
    let what = match code {
        1 => "not configured correctly",
        3 => "driver may be corrupted / low memory",
        10 => "device cannot start (often a flaky USB link or bad firmware)",
        18 => "drivers need to be reinstalled",
        22 => "device is disabled in Device Manager",
        24 => "device not present / not working properly",
        28 => "no driver installed — install the FTDI D3XX driver",
        31 => "driver could not be loaded",
        39 => "driver is corrupted or missing",
        43 => "device reported a failure (Code 43) — try another cable/port; may be bad firmware",
        45 => "device is not connected",
        52 => "driver signature could not be verified",
        _ => "unknown problem",
    };
    format!("Device Manager code {code}: {what}")
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn scan() -> Result<Vec<UsbDevice>, String> {
    Err("USB scanning is not implemented on this platform".into())
}
