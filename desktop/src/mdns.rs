//! Bonjour advertising through Windows' built-in mDNS responder
//! (`DnsServiceRegister`, Windows 10+). No Bonjour install needed.

use std::net::Ipv4Addr;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::Dns::{
    DNS_QUERY_REQUEST_VERSION1, DNS_SERVICE_INSTANCE, DNS_SERVICE_REGISTER_REQUEST, DnsServiceConstructInstance,
    DnsServiceDeRegister, DnsServiceFreeInstance, DnsServiceRegister,
};
use windows::core::PCWSTR;

use crate::link::proto::{LINK_VERSION, SERVICE_TYPE};
use crate::util::wide;

const DNS_REQUEST_PENDING: u32 = 9506;

/// `ctx` is the instance we constructed. The API hands the callback its own
/// copy, which the caller owns; never free ours from here.
unsafe extern "system" fn on_registered(status: u32, ctx: *const core::ffi::c_void, instance: *const DNS_SERVICE_INSTANCE) {
    if status != 0 {
        crate::log!("mdns: registration callback status {status}");
    }
    if !instance.is_null() && instance as *const core::ffi::c_void != ctx {
        unsafe { DnsServiceFreeInstance(instance as *mut _) };
    }
}

/// A live registration. Dropping it withdraws the advertisement.
pub struct Advertisement {
    /// Leaked on purpose: the DNS API may still read it after deregistering.
    request: *mut DNS_SERVICE_REGISTER_REQUEST,
    pub ip: Ipv4Addr,
}

// The request only holds pointers owned by the DNS API; we touch it from one thread at a time.
unsafe impl Send for Advertisement {}

pub struct ServiceInfo<'a> {
    pub desk_id: &'a str,
    pub name: &'a str,
    pub port: u16,
    pub ip: Ipv4Addr,
}

pub fn advertise(info: &ServiceInfo) -> Result<Advertisement, String> {
    // Instance names must be unique on the network; the desk id suffix keeps
    // two PCs with the same name apart without "(2)" retries.
    let host = crate::util::computer_name();
    let instance_name = format!("Hop on {} ({}).{}.local", info.name, &info.desk_id[..4], SERVICE_TYPE);
    let host_name = format!("{host}.local");

    let keys = ["id", "n", "v", "h", "p"].map(wide);
    let values = [
        info.desk_id.to_string(),
        info.name.to_string(),
        LINK_VERSION.to_string(),
        info.ip.to_string(),
        info.port.to_string(),
    ]
    .map(|v| wide(&v));
    let key_ptrs: Vec<PCWSTR> = keys.iter().map(|k| PCWSTR(k.as_ptr())).collect();
    let value_ptrs: Vec<PCWSTR> = values.iter().map(|v| PCWSTR(v.as_ptr())).collect();
    // IP4_ADDRESS is in network byte order.
    let ip4 = u32::from_ne_bytes(info.ip.octets());

    let name_w = wide(&instance_name);
    let host_w = wide(&host_name);
    let instance = unsafe {
        DnsServiceConstructInstance(
            PCWSTR(name_w.as_ptr()),
            PCWSTR(host_w.as_ptr()),
            Some(&ip4),
            None,
            info.port,
            0,
            0,
            key_ptrs.len() as u32,
            key_ptrs.as_ptr(),
            value_ptrs.as_ptr(),
        )
    };
    if instance.is_null() {
        return Err("DnsServiceConstructInstance failed".into());
    }

    let request = Box::into_raw(Box::new(DNS_SERVICE_REGISTER_REQUEST {
        Version: DNS_QUERY_REQUEST_VERSION1.0,
        InterfaceIndex: 0,
        pServiceInstance: instance,
        pRegisterCompletionCallback: Some(on_registered),
        pQueryContext: instance as *mut core::ffi::c_void,
        hCredentials: HANDLE::default(),
        unicastEnabled: false.into(),
    }));
    let status = unsafe { DnsServiceRegister(request, None) };
    if status != DNS_REQUEST_PENDING {
        unsafe {
            DnsServiceFreeInstance(instance);
            drop(Box::from_raw(request));
        }
        return Err(format!("DnsServiceRegister returned {status}"));
    }
    crate::log!("mdns: advertising {instance_name} at {}:{}", info.ip, info.port);
    Ok(Advertisement { request, ip: info.ip })
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        // Deregistration is asynchronous and may still read our instance, so
        // it is deliberately leaked (a few hundred bytes, only on IP change or exit).
        unsafe {
            let _ = DnsServiceDeRegister(self.request, None);
        }
    }
}
