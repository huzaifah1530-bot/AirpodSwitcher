//! Bluetooth audio control.
//!
//! Windows' own "Connect" button (Settings → Bluetooth, Win+K) works by
//! sending `KSPROPERTY_ONESHOT_RECONNECT` / `KSPROPERTY_ONESHOT_DISCONNECT`
//! from `KSPROPSETID_BtAudio` to the Bluetooth audio driver's kernel-streaming
//! filter. We reach that filter the same way: render endpoint → device
//! topology → connector → the part it's connected to → that part's device,
//! which is the KS filter (`{2}.\\?\bthenum…` for A2DP, `…bthhfenum…` for
//! hands-free). Endpoints are grouped by their PnP container, which is one
//! physical device.
//!
//! Reference: https://learn.microsoft.com/windows-hardware/drivers/audio/kspropsetid-btaudio

use std::collections::BTreeMap;

use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_ContainerId, PKEY_DeviceInterface_FriendlyName};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, ERole, IDeviceTopology, IMMDevice, IMMDeviceEnumerator, IPart,
    MMDeviceEnumerator, eConsole, eMultimedia, eRender,
};
use windows::Win32::Media::KernelStreaming::{
    IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0, KSPROPERTY_BTAUDIO, KSPROPERTY_ONESHOT_DISCONNECT,
    KSPROPERTY_ONESHOT_RECONNECT, KSPROPERTY_TYPE_GET, KSPROPSETID_BtAudio,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToBSTR, PropVariantToGUID};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, STGM_READ};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::{GUID, HRESULT, IUnknown, Interface, PCWSTR};

use crate::util::{take_pwstr, wide};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtAudioDevice {
    /// PnP container id, stable across reconnects and reboots.
    pub id: String,
    pub name: String,
    pub kind: &'static str,
    pub connected: bool,
    /// The stereo (A2DP) render endpoint, used to make the device the default output.
    pub stereo_endpoint: Option<String>,
}

impl BtAudioDevice {
    pub fn is_airpods(&self) -> bool {
        self.kind.starts_with("airpods")
    }
}

struct Endpoint {
    id: String,
    name: String,
    connected: bool,
    hands_free: bool,
    controls: Vec<IKsControl>,
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn read_prop(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<windows::Win32::System::Com::StructuredStorage::PROPVARIANT> {
    unsafe { store.GetValue(key).ok() }
}

fn prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    let mut value = read_prop(store, key)?;
    let out = unsafe { PropVariantToBSTR(&value) }.ok().and_then(|b| String::try_from(b).ok());
    unsafe { let _ = PropVariantClear(&mut value); }
    out.filter(|s| !s.is_empty())
}

fn prop_guid(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<GUID> {
    let mut value = read_prop(store, key)?;
    let out = unsafe { PropVariantToGUID(&value) }.ok();
    unsafe { let _ = PropVariantClear(&mut value); }
    out
}

/// KS filters behind a render endpoint that belong to the Bluetooth stack.
fn bluetooth_filters(en: &IMMDeviceEnumerator, device: &IMMDevice) -> (Vec<IKsControl>, bool) {
    let mut controls = Vec::new();
    let mut hands_free = false;
    let Ok(topology) = (unsafe { device.Activate::<IDeviceTopology>(CLSCTX_ALL, None) }) else {
        return (controls, false);
    };
    let count = unsafe { topology.GetConnectorCount() }.unwrap_or(0);
    for i in 0..count {
        let Ok(connector) = (unsafe { topology.GetConnector(i) }) else { continue };
        let Ok(other) = (unsafe { connector.GetConnectedTo() }) else { continue };
        let Ok(part) = other.cast::<IPart>() else { continue };
        let Ok(other_topology) = (unsafe { part.GetTopologyObject() }) else { continue };
        let Ok(filter_id) = (unsafe { other_topology.GetDeviceId() }) else { continue };
        let filter_id = take_pwstr(filter_id);
        let lower = filter_id.to_ascii_lowercase();
        // `{2}.\\?\bthenum#…` (A2DP) or `{2}.\\?\bthhfenum#…` (hands-free).
        if !lower.starts_with(r"{2}.\\?\bth") {
            continue;
        }
        hands_free |= lower.contains("bthhfenum");
        let id = wide(&filter_id);
        let Ok(filter) = (unsafe { en.GetDevice(PCWSTR(id.as_ptr())) }) else { continue };
        if let Ok(control) = unsafe { filter.Activate::<IKsControl>(CLSCTX_ALL, None) } {
            controls.push(control);
        }
    }
    (controls, hands_free)
}

fn endpoints_by_container(en: &IMMDeviceEnumerator) -> windows::core::Result<BTreeMap<String, Vec<Endpoint>>> {
    let all = DEVICE_STATE(windows::Win32::Media::Audio::DEVICE_STATEMASK_ALL);
    let collection = unsafe { en.EnumAudioEndpoints(eRender, all)? };
    let mut groups: BTreeMap<String, Vec<Endpoint>> = BTreeMap::new();
    for i in 0..unsafe { collection.GetCount()? } {
        let Ok(device) = (unsafe { collection.Item(i) }) else { continue };
        let state = unsafe { device.GetState() }.unwrap_or(DEVICE_STATE_DISABLED);
        if state == DEVICE_STATE_DISABLED {
            continue;
        }
        let (controls, hands_free) = bluetooth_filters(en, &device);
        if controls.is_empty() {
            continue;
        }
        let Ok(store) = (unsafe { device.OpenPropertyStore(STGM_READ) }) else { continue };
        let Some(container) = prop_guid(&store, &PKEY_Device_ContainerId) else { continue };
        let id = unsafe { device.GetId() }.map(take_pwstr).unwrap_or_default();
        let name = prop_string(&store, &PKEY_DeviceInterface_FriendlyName).unwrap_or_default();
        groups.entry(format!("{container:?}")).or_default().push(Endpoint {
            id,
            name,
            connected: state == DEVICE_STATE_ACTIVE,
            hands_free,
            controls,
        });
    }
    Ok(groups)
}

/// "AirPods Pro Hands-Free AG Audio" → "AirPods Pro".
fn clean_name(raw: &str) -> String {
    let mut name = raw.trim();
    // Order matters: "X Hands-Free AG Audio - Find My" loses " - Find My" first.
    for suffix in [" - Find My", " Hands-Free AG Audio", " Hands-Free AG", " Hands-Free", " Stereo", " Avrcp Transport"] {
        if let Some(stripped) = name.strip_suffix(suffix) {
            name = stripped.trim_end();
        }
    }
    name.to_string()
}

pub fn kind_for(name: &str) -> &'static str {
    let n = name.to_lowercase();
    if n.contains("airpods max") {
        "airpods-max"
    } else if n.contains("airpods pro") {
        "airpods-pro"
    } else if n.contains("airpods") {
        "airpods"
    } else if n.contains("beats") {
        "beats"
    } else {
        "headphones"
    }
}

fn summarize(id: String, endpoints: &[Endpoint]) -> BtAudioDevice {
    let stereo = endpoints.iter().find(|e| !e.hands_free);
    let raw_name = stereo.or(endpoints.first()).map(|e| e.name.as_str()).unwrap_or("Bluetooth audio");
    let name = clean_name(raw_name);
    BtAudioDevice {
        id,
        kind: kind_for(&name),
        name,
        connected: endpoints.iter().any(|e| e.connected),
        stereo_endpoint: stereo.map(|e| e.id.clone()),
    }
}

/// Every paired Bluetooth audio output, AirPods first. Needs COM on this thread.
pub fn devices() -> windows::core::Result<Vec<BtAudioDevice>> {
    let en = enumerator()?;
    let mut list: Vec<BtAudioDevice> = endpoints_by_container(&en)?
        .into_iter()
        .map(|(id, eps)| summarize(id, &eps))
        .collect();
    list.sort_by_key(|d| (!d.is_airpods(), d.name.to_lowercase()));
    Ok(list)
}

fn send_oneshot(device_id: &str, property: KSPROPERTY_BTAUDIO) -> Result<(), String> {
    let en = enumerator().map_err(|e| e.message())?;
    let groups = endpoints_by_container(&en).map_err(|e| e.message())?;
    let endpoints = groups.get(device_id).ok_or("That device is no longer paired with this PC.")?;
    let request = KSIDENTIFIER {
        Anonymous: KSIDENTIFIER_0 {
            Anonymous: KSIDENTIFIER_0_0 {
                Set: KSPROPSETID_BtAudio,
                Id: property.0 as u32,
                Flags: KSPROPERTY_TYPE_GET,
            },
        },
    };
    let mut accepted = 0;
    let mut last_error = None;
    for control in endpoints.iter().flat_map(|e| &e.controls) {
        let mut returned = 0u32;
        let result = unsafe {
            control.KsProperty(
                &request,
                std::mem::size_of::<KSIDENTIFIER>() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
            )
        };
        match result {
            Ok(()) => accepted += 1,
            Err(e) => last_error = Some(e),
        }
    }
    if accepted > 0 {
        Ok(())
    } else {
        Err(last_error.map(|e| e.message()).unwrap_or_else(|| "The Bluetooth driver refused the request.".into()))
    }
}

/// Asks Windows to connect the device. Returns once the request is accepted;
/// the link itself comes up a second or two later.
pub fn connect(device_id: &str) -> Result<(), String> {
    send_oneshot(device_id, KSPROPERTY_ONESHOT_RECONNECT)
}

pub fn disconnect(device_id: &str) -> Result<(), String> {
    send_oneshot(device_id, KSPROPERTY_ONESHOT_DISCONNECT)
}

// IPolicyConfig is the interface the Sound control panel uses to change the
// default device. It is undocumented but has been stable since Windows 7;
// EarTrumpet and SoundSwitch rely on it too. Only `SetDefaultEndpoint`
// (vtable slot 13) is used.
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
const SET_DEFAULT_ENDPOINT_SLOT: usize = 13;

type SetDefaultEndpointFn = unsafe extern "system" fn(*mut core::ffi::c_void, PCWSTR, ERole) -> HRESULT;

/// Makes `endpoint_id` the default playback device for apps and media.
pub fn set_default_output(endpoint_id: &str) -> Result<(), String> {
    unsafe {
        let unknown: IUnknown = CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL).map_err(|e| e.message())?;
        let mut raw = std::ptr::null_mut();
        unknown.query(&IID_IPOLICY_CONFIG, &mut raw).ok().map_err(|e| e.message())?;
        // Take ownership so the reference is released on every path.
        let policy = IUnknown::from_raw(raw);
        let vtable = *(policy.as_raw() as *const *const usize);
        let set_default: SetDefaultEndpointFn = std::mem::transmute(*vtable.add(SET_DEFAULT_ENDPOINT_SLOT));
        let id = wide(endpoint_id);
        for role in [eConsole, eMultimedia] {
            set_default(policy.as_raw(), PCWSTR(id.as_ptr()), role).ok().map_err(|e| e.message())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("AirPods Pro Hands-Free AG Audio"), "AirPods Pro");
        assert_eq!(clean_name("Huzaifah's AirPods Max"), "Huzaifah's AirPods Max");
        assert_eq!(clean_name("Huzaifah’s AirPods Pro - Find My"), "Huzaifah’s AirPods Pro");
        assert_eq!(kind_for("Huzaifah's AirPods Pro"), "airpods-pro");
        assert_eq!(kind_for("WH-1000XM5"), "headphones");
    }
}
