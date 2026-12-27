//! Native Windows Core Audio Output Device Enumerator, 1-Click Switcher (`IPolicyConfig`),
//! and Master Volume Controller (`IAudioEndpointVolume`).

use windows::core::{GUID, HRESULT, HSTRING, PCWSTR};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    REG_VALUE_TYPE,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub icon_svg: &'static str,
    pub is_default: bool,
}

pub fn classify_audio_icon(name: &str) -> &'static str {
    let l = name.to_lowercase();
    if l.contains("bluetooth") || l.contains("ear") || l.contains("buds") || l.contains("airpods") || l.contains("tws") {
        "bluetooth"
    } else if l.contains("headset") || l.contains("headphone") || l.contains("hyperx") || l.contains("razer") || l.contains("steelseries") || l.contains("logitech") || l.contains("corsair") {
        "headphones"
    } else if l.contains("hdmi") || l.contains("displayport") || l.contains("nvidia") || l.contains("monitor") || l.contains("amd high definition") {
        "monitor_audio"
    } else {
        "speaker"
    }
}

fn shorten_device_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.chars().count() <= 18 {
        trimmed.to_uppercase()
    } else {
        let s: String = trimmed.chars().take(16).collect();
        format!("{}…", s.trim().to_uppercase())
    }
}

fn read_mmdevice_reg_string(endpoint_guid: &str, value_name: &str) -> Option<String> {
    let subkey = format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\{endpoint_guid}\Properties"
    );
    let sk = HSTRING::from(subkey);
    let vn = HSTRING::from(value_name);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, &sk, 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut rtype = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        let ok = RegQueryValueExW(hkey, &vn, None, Some(&mut rtype), None, Some(&mut size)).is_ok();
        let out = if ok && size >= 2 && size < 4096 {
            let mut buf = vec![0u8; size as usize];
            if RegQueryValueExW(hkey, &vn, None, Some(&mut rtype), Some(buf.as_mut_ptr()), Some(&mut size)).is_ok() {
                let u16s: Vec<u16> = buf
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&w| w != 0)
                    .collect();
                let s = String::from_utf16_lossy(&u16s).trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            } else {
                None
            }
        } else {
            None
        };
        let _ = RegCloseKey(hkey);
        out
    }
}

fn friendly_name_from_endpoint_id(id: &str) -> String {
    let guid_part = id.rsplit('.').next().unwrap_or(id);
    if let Some(full) = read_mmdevice_reg_string(guid_part, "{a45c254e-df1c-4efd-8020-67d146a850e0},14") {
        return full;
    }
    let desc = read_mmdevice_reg_string(guid_part, "{a45c254e-df1c-4efd-8020-67d146a850e0},2");
    let dev = read_mmdevice_reg_string(guid_part, "{b3f8fa53-0004-438e-9003-51a46e139bfc},6");
    match (desc, dev) {
        (Some(d), Some(v)) => format!("{d} ({v})"),
        (Some(d), None) => d,
        (None, Some(v)) => v,
        (None, None) => "Audio Output".into(),
    }
}

pub fn list_output_devices() -> Vec<AudioDevice> {
    let mut out = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(enm): windows::core::Result<IMMDeviceEnumerator> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return out;
        };
        let default_id = enm
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|d| d.GetId().ok())
            .map(|pw| {
                let s = pw.to_string().unwrap_or_default();
                CoTaskMemFree(Some(pw.0.cast()));
                s
            })
            .unwrap_or_default();

        let Ok(coll) = enm.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return out;
        };
        let count = coll.GetCount().unwrap_or(0);
        for i in 0..count {
            if let Ok(dev) = coll.Item(i) {
                if let Ok(pw) = dev.GetId() {
                    let id = pw.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(pw.0.cast()));
                    if !id.is_empty() {
                        let name = friendly_name_from_endpoint_id(&id);
                        let icon_svg = classify_audio_icon(&name);
                        let short_name = shorten_device_name(&name);
                        let is_default = id.eq_ignore_ascii_case(&default_id);
                        out.push(AudioDevice {
                            id,
                            name,
                            short_name,
                            icon_svg,
                            is_default,
                        });
                    }
                }
            }
        }
    }
    // Put active default device first for fast glanceability
    out.sort_by_key(|d| !d.is_default);
    out
}

pub fn set_default_output_device(device_id: &str) -> bool {
    const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

    #[link(name = "ole32")]
    extern "system" {
        fn CoCreateInstance(
            rclsid: *const GUID,
            punk_outer: *mut std::ffi::c_void,
            dw_cls_context: u32,
            riid: *const GUID,
            ppv: *mut *mut std::ffi::c_void,
        ) -> HRESULT;
    }

    let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut raw_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_POLICY_CONFIG_CLIENT,
            std::ptr::null_mut(),
            CLSCTX_ALL.0,
            &IID_IPOLICY_CONFIG,
            &mut raw_ptr,
        );
        if hr.is_err() || raw_ptr.is_null() {
            return false;
        }
        let vtbl = *(raw_ptr as *const *const *const std::ffi::c_void);
        type SetDefaultEndpointFn =
            unsafe extern "system" fn(*mut std::ffi::c_void, PCWSTR, u32) -> HRESULT;
        type ReleaseFn = unsafe extern "system" fn(*mut std::ffi::c_void) -> u32;

        let set_default: SetDefaultEndpointFn = std::mem::transmute(*vtbl.add(13));
        let release: ReleaseFn = std::mem::transmute(*vtbl.add(2));

        let id_pcw = PCWSTR(wide.as_ptr());
        let ok0 = set_default(raw_ptr, id_pcw, 0).is_ok();
        let _ = set_default(raw_ptr, id_pcw, 1);
        let _ = set_default(raw_ptr, id_pcw, 2);
        release(raw_ptr);
        ok0
    }
}

pub fn get_master_volume_and_mute() -> Option<(u8, bool)> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enm: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = enm.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let ep: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None).ok()?;
        let scalar = ep.GetMasterVolumeLevelScalar().ok()?;
        let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        let pct = (scalar.clamp(0.0, 1.0) * 100.0).round() as u8;
        Some((pct, muted))
    }
}

pub fn get_master_volume_pct() -> u8 {
    get_master_volume_and_mute().map(|(p, _)| p).unwrap_or(75)
}

pub fn set_master_volume_pct(pct: u8) -> bool {
    let clamped = pct.min(100);
    let scalar = (clamped as f32) / 100.0;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(enm): windows::core::Result<IMMDeviceEnumerator> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return false;
        };
        let Ok(dev) = enm.GetDefaultAudioEndpoint(eRender, eConsole) else {
            return false;
        };
        let Ok(ep): windows::core::Result<IAudioEndpointVolume> = dev.Activate(CLSCTX_ALL, None) else {
            return false;
        };
        let _ = ep.SetMute(clamped == 0, std::ptr::null());
        ep.SetMasterVolumeLevelScalar(scalar, std::ptr::null()).is_ok()
    }
}

pub fn step_master_volume(delta: i8) -> (u8, bool) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if let Ok(enm) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) {
            if let Ok(dev) = enm.GetDefaultAudioEndpoint(eRender, eConsole) {
                if let Ok(ep) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                    let cur = (ep.GetMasterVolumeLevelScalar().unwrap_or(0.75).clamp(0.0, 1.0) * 100.0).round() as i16;
                    let next = (cur + delta as i16).clamp(0, 100) as u8;
                    let muted = next == 0;
                    let _ = ep.SetMute(muted, std::ptr::null());
                    let _ = ep.SetMasterVolumeLevelScalar(next as f32 / 100.0, std::ptr::null());
                    return (next, muted);
                }
            }
        }
    }
    ((75i16 + delta as i16).clamp(0, 100) as u8, false)
}

pub fn toggle_master_mute() -> (u8, bool) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if let Ok(enm) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) {
            if let Ok(dev) = enm.GetDefaultAudioEndpoint(eRender, eConsole) {
                if let Ok(ep) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                    let cur_pct = (ep.GetMasterVolumeLevelScalar().unwrap_or(0.75).clamp(0.0, 1.0) * 100.0).round() as u8;
                    let was_muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                    let next_muted = !was_muted;
                    let _ = ep.SetMute(next_muted, std::ptr::null());
                    return (cur_pct, next_muted);
                }
            }
        }
    }
    (75, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_audio_device_icons_accurately() {
        assert_eq!(classify_audio_icon("Headset (HyperX Cloud Wireless)"), "headphones");
        assert_eq!(classify_audio_icon("Nothing Ear (a) Bluetooth"), "bluetooth");
        assert_eq!(classify_audio_icon("NVIDIA High Definition HDMI"), "monitor_audio");
        assert_eq!(classify_audio_icon("Speakers (Realtek Audio)"), "speaker");
    }
}
