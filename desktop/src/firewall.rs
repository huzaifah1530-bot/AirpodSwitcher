//! Windows Firewall. The iPhone connects in over TCP, so the listener needs an
//! inbound allow rule. Windows normally asks on first launch, but dismissing
//! that prompt silently creates *block* rules, after which the phone can find
//! the PC (mDNS goes through the system's own responder) yet every connection
//! times out. This module detects that and repairs it.
//!
//! Reading rules needs no privileges. Changing them does, so the fix runs this
//! same executable elevated with `--allow-firewall` (one UAC prompt).

use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE, WAIT_OBJECT_0};
use windows::Win32::NetworkManagement::WindowsFirewall::{
    INetFwPolicy2, INetFwRule, NET_FW_ACTION_ALLOW, NET_FW_ACTION_BLOCK, NET_FW_IP_PROTOCOL_TCP, NET_FW_PROFILE2_DOMAIN,
    NET_FW_PROFILE2_PRIVATE, NET_FW_PROFILE2_PUBLIC, NET_FW_RULE_DIR_IN, NetFwPolicy2, NetFwRule,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDispatch};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{BSTR, Interface, PCWSTR, w};

use crate::util::wide;

const RULE_NAME: &str = "Hop (iPhone link)";
/// File names any Hop has shipped under.
const EXE_NAMES: [&str; 3] = ["hop.exe", "hopportable.exe", "hop-listener.exe"];

fn is_hop_exe(path: &str) -> bool {
    let name = std::path::Path::new(path.trim_matches('"')).file_name().map(|n| n.to_string_lossy().to_ascii_lowercase());
    name.is_some_and(|n| EXE_NAMES.contains(&n.as_str()))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Allowed,
    /// A block rule exists (usually from a dismissed prompt), or no allow rule does.
    Blocked,
    /// Couldn't read the firewall configuration; assume it's fine.
    Unknown,
}

struct RuleInfo {
    rule: INetFwRule,
    name: String,
    app: String,
    inbound: bool,
    allow: bool,
    block: bool,
    enabled: bool,
    profiles: i32,
}

fn policy() -> windows::core::Result<INetFwPolicy2> {
    unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER) }
}

fn rules(policy: &INetFwPolicy2) -> windows::core::Result<Vec<RuleInfo>> {
    let mut out = Vec::new();
    unsafe {
        let enumerator: IEnumVARIANT = policy.Rules()?._NewEnum()?.cast()?;
        loop {
            let mut item = [VARIANT::default()];
            let mut fetched = 0u32;
            if enumerator.Next(&mut item, &mut fetched).is_err() || fetched == 0 {
                break;
            }
            let Ok(dispatch) = IDispatch::try_from(&item[0]) else { continue };
            let Ok(rule) = dispatch.cast::<INetFwRule>() else { continue };
            let Ok(app) = rule.ApplicationName() else { continue };
            let action = rule.Action().unwrap_or(NET_FW_ACTION_BLOCK);
            out.push(RuleInfo {
                rule: rule.clone(),
                name: rule.Name().ok().and_then(|b| String::try_from(b).ok()).unwrap_or_default(),
                app: String::try_from(app).unwrap_or_default(),
                inbound: rule.Direction().map(|d| d == NET_FW_RULE_DIR_IN).unwrap_or(false),
                allow: action == NET_FW_ACTION_ALLOW,
                block: action == NET_FW_ACTION_BLOCK,
                enabled: rule.Enabled().map(|e| e.as_bool()).unwrap_or(false),
                profiles: rule.Profiles().unwrap_or(0),
            });
        }
    }
    Ok(out)
}

/// "Hop (iPhone link)" for the installed copy; other copies add their folder.
fn rule_name(exe: &str) -> String {
    let path = std::path::Path::new(exe);
    let installed = path.parent().is_some_and(|dir| same_path(&dir.to_string_lossy(), &crate::install::install_dir().to_string_lossy()));
    if installed {
        RULE_NAME.to_string()
    } else {
        format!("{RULE_NAME} – {}", path.parent().map(|d| d.display().to_string()).unwrap_or_default())
    }
}

fn same_path(a: &str, b: &str) -> bool {
    a.trim_matches('"').eq_ignore_ascii_case(b.trim_matches('"'))
}

fn current_exe() -> Option<String> {
    std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned())
}

/// Whether the phone can connect in on a private network.
pub fn status() -> Status {
    let Some(exe) = current_exe() else { return Status::Unknown };
    let Ok(policy) = policy() else { return Status::Unknown };
    let Ok(rules) = rules(&policy) else { return Status::Unknown };
    let private = NET_FW_PROFILE2_PRIVATE.0;
    let applies = |r: &&RuleInfo| r.inbound && r.enabled && same_path(&r.app, &exe) && r.profiles & private != 0;
    // Block rules win over allow rules in Windows Firewall.
    if rules.iter().filter(applies).any(|r| r.block) {
        return Status::Blocked;
    }
    if rules.iter().filter(applies).any(|r| r.allow) { Status::Allowed } else { Status::Blocked }
}

/// True when the only active network is marked Public, where our rule doesn't apply.
pub fn on_public_network_only() -> bool {
    policy()
        .and_then(|p| unsafe { p.CurrentProfileTypes() })
        .map(|t| t & NET_FW_PROFILE2_PUBLIC.0 != 0 && t & (NET_FW_PROFILE2_PRIVATE.0 | NET_FW_PROFILE2_DOMAIN.0) == 0)
        .unwrap_or(false)
}

/// Runs elevated (`--allow-firewall`). Turns off every inbound block rule
/// for any `hop-listener.exe` (dismissed prompts, old download paths),
/// replaces our own allow rule, and checks the result.
///
/// Block rules are disabled through the rule object rather than removed by
/// name: prompt-created rules have generated names, and `Remove` by name
/// silently misses them.
pub fn apply_allow_rule() -> windows::core::Result<()> {
    let exe = current_exe().unwrap_or_default();
    let policy = policy()?;
    unsafe {
        for r in rules(&policy)?.iter().filter(|r| r.inbound && r.block && r.enabled && is_hop_exe(&r.app)) {
            r.rule.SetEnabled(VARIANT_FALSE)?;
            crate::log!("firewall: disabled block rule {:?} for {}", r.name, r.app);
        }
        // Replace only this copy's rule, so a dev build or a portable copy
        // never takes the installed one's rule away.
        let name = rule_name(&exe);
        let set = policy.Rules()?;
        let ours = BSTR::from(name.as_str());
        while rules(&policy)?.iter().any(|r| r.name == name) {
            set.Remove(&ours)?;
        }

        let rule: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
        rule.SetName(&ours)?;
        rule.SetDescription(&BSTR::from("Lets Hop on your iPhone connect to this PC to switch your AirPods."))?;
        rule.SetApplicationName(&BSTR::from(exe.as_str()))?;
        rule.SetProtocol(NET_FW_IP_PROTOCOL_TCP.0)?;
        rule.SetDirection(NET_FW_RULE_DIR_IN)?;
        rule.SetAction(NET_FW_ACTION_ALLOW)?;
        rule.SetProfiles(NET_FW_PROFILE2_PRIVATE.0 | NET_FW_PROFILE2_DOMAIN.0)?;
        rule.SetEnabled(VARIANT_TRUE)?;
        set.Add(&rule)?;
    }
    match status() {
        Status::Blocked => Err(windows::core::Error::new(
            windows::Win32::Foundation::E_FAIL,
            "an inbound block rule still applies after the fix",
        )),
        _ => Ok(()),
    }
}

/// Asks for elevation and fixes the rules. Blocks until the elevated helper
/// exits; call from a worker thread. `Err` when the user declined UAC.
pub fn request_fix() -> Result<(), String> {
    let exe = current_exe().ok_or("Can't find Hop's own path.")?;
    let file = wide(&exe);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: w!("--allow-firewall"),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|_| "Windows didn't allow the change.".to_string())?;
        if info.hProcess.is_invalid() {
            return Err("The firewall helper didn't start.".into());
        }
        let mut code = 1u32;
        if WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0 {
            let _ = GetExitCodeProcess(info.hProcess, &mut code);
        }
        let _ = windows::Win32::Foundation::CloseHandle(info.hProcess);
        if code == 0 { Ok(()) } else { Err(format!("The firewall helper failed (code {code}).")) }
    }
}
