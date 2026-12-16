//! Cautious defaults for Radeon cards, after iceboerg00/larp-amd (GPL-3.0-or-later).
//!
//! 1. Mesh programs at whose `DispatchMesh` an RX 9000 card lost the device
//!    are left out ([`left_out`], `LARP_AMD_LEAVE_OUT`).
//! 2. An RX 9000 card under Wine (RADV through vkd3d-proton) starts with
//!    [`DEFAULTS`] ([`apply_defaults`], `LARP_RADEON_SAFE`): the features
//!    measured on NVIDIA under Windows only are off there until asked for.
//!
//! The defaults are put in the environment, each only where its switch is not
//! set, before anything reads them. So every switch keeps its meaning, the
//! translation cache and warm manifest key them as they key a switch the user
//! set, and the translator's sources (which key every user's cache) stay as
//! they are.

use std::sync::OnceLock;

/// Mesh program at whose dispatch RX 9000 cards lost the device (page fault,
/// `0x887A0006`; larp-amd #65).
const MESH_RX_9000: &str = "06a8af4c912176a2";

/// What `LARP_RADEON_SAFE` sets where it is not set. The second mesh program
/// of `LARP_AMD_LEAVE_OUT` is the one other such crash records stopped at
/// (larp-amd #68, RX 9070 XT).
const DEFAULTS: &[(&str, &str)] = &[
    ("LARP_AMD_LEAVE_OUT", "default,4cc64e0e379e2541"),
    ("LARP_KILLS_GO_ON", "rdna-exclusions"),
    ("LARP_AMD_FAST_FP", "0"),
    ("LARP_PROMOTE_BINDINGS", "0"),
    ("LARP_ASYNC_COMPUTE", "0"),
    ("LARP_DEFER_LISTS", "0"),
    ("LARP_SEND_AS_PREPARED", "0"),
    ("LARP_SUBRENDER_LPT", "0"),
    ("LARP_LIGHTING_SPLIT", "0"),
    ("LARP_LIGHTING_BOOST", "0"),
    ("LARP_P11_SPLIT", "0"),
    ("LARP_RT_PHASE_BOOST", "0"),
];

/// Navi 48 and Navi 44, as `larp_shader::emit::set_host_rx_9000` tells them.
fn rx_9000(vendor: u32, device: u32) -> bool {
    vendor == 0x1002 && matches!(device, 0x7550 | 0x7590)
}

/// `LARP_RADEON_SAFE`: `1` on any AMD card, `0` on none, else an RX 9000 card
/// under Wine. `adapter` is asked only where its answer matters, so native
/// Windows does not touch DXGI here.
fn wanted(setting: Option<&str>, wine: bool, adapter: impl FnOnce() -> Option<(u32, u32)>) -> bool {
    match setting.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false" | "no") => false,
        Some("1" | "on" | "true" | "yes") => adapter().is_some_and(|(vendor, _)| vendor == 0x1002),
        _ => wine && adapter().is_some_and(|(vendor, device)| rx_9000(vendor, device)),
    }
}

/// Splits [`DEFAULTS`] into those to set and those the user has set.
fn plan(is_set: impl Fn(&str) -> bool) -> (Vec<(&'static str, &'static str)>, Vec<&'static str>) {
    let (kept, set): (Vec<_>, Vec<_>) = DEFAULTS.iter().copied().partition(|(name, _)| is_set(name));
    (set, kept.into_iter().map(|(name, _)| name).collect())
}

/// Puts [`DEFAULTS`] in the environment on the cards [`wanted`] says. Call at
/// the start of the program: the switches are read once each.
pub fn apply_defaults() {
    let setting = std::env::var("LARP_RADEON_SAFE").ok();
    if !wanted(setting.as_deref(), crate::host::on_wine(), crate::host::preferred_adapter) {
        return;
    }
    let (set, kept) = plan(|name| std::env::var_os(name).is_some());
    for (name, value) in &set {
        // SAFETY: Windows' environment calls are thread-safe, and this build
        // runs on Windows (or Wine) only.
        unsafe { std::env::set_var(name, value) };
    }
    tracing::info!(
        set = %set.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join(" "),
        kept = %kept.join(" "),
        "Radeon: cautious defaults on (LARP_RADEON_SAFE=0 turns them off; a switch you set yourself is kept)"
    );
}

/// The programs `LARP_AMD_LEAVE_OUT` names for an AMD card of PCI id `device`:
/// unset or `default`, [`MESH_RX_9000`] on an RX 9000 card; `off`, none; else
/// a list of `default`, `on` (that program on any AMD card) and 16-digit
/// hashes. A list without `default` replaces it.
fn leave_out_list(value: Option<&str>, device: u32) -> Vec<String> {
    let value = value.map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty());
    let value = value.as_deref().unwrap_or("default");
    if matches!(value, "off" | "0" | "none" | "false" | "no") {
        return Vec::new();
    }
    let mut list: Vec<String> = Vec::new();
    for token in value.split(',').map(str::trim) {
        let hash = match token {
            "default" if rx_9000(0x1002, device) => MESH_RX_9000,
            "on" | "1" => MESH_RX_9000,
            h if h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()) => h,
            _ => continue,
        };
        if !list.iter().any(|known| known == hash) {
            list.push(hash.to_owned());
        }
    }
    list
}

/// Whether `LARP_AMD_LEAVE_OUT` leaves out program `hash`. Only for an AMD
/// host, once its `device` id is known.
pub(crate) fn left_out(hash: &str, device: u32) -> bool {
    static LIST: OnceLock<Vec<String>> = OnceLock::new();
    LIST.get_or_init(|| {
        let list = leave_out_list(std::env::var("LARP_AMD_LEAVE_OUT").ok().as_deref(), device);
        tracing::info!(
            device = format_args!("{device:#06x}"),
            programs = %list.join(","),
            "pipelines: AMD programs left out, their draws are skipped (LARP_AMD_LEAVE_OUT; off draws them)"
        );
        list
    })
    .iter()
    .any(|known| known.eq_ignore_ascii_case(hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RX_9070: (u32, u32) = (0x1002, 0x7550);
    const RX_7900: (u32, u32) = (0x1002, 0x744C);
    const RTX: (u32, u32) = (0x10de, 0x2684);

    #[test]
    fn defaults_are_for_rx_9000_under_wine_unless_asked_for() {
        for unset in [None, Some(""), Some("unknown")] {
            assert!(wanted(unset, true, || Some(RX_9070)));
            assert!(wanted(unset, true, || Some((0x1002, 0x7590))));
            assert!(!wanted(unset, true, || Some(RX_7900)));
            assert!(!wanted(unset, true, || Some(RTX)));
            assert!(!wanted(unset, true, || None));
            assert!(!wanted(unset, false, || panic!("native Windows enumerated adapters")));
        }
        assert!(wanted(Some(" 1 "), false, || Some(RX_7900)));
        assert!(!wanted(Some("1"), true, || Some(RTX)));
        assert!(!wanted(Some("OFF"), true, || panic!("asked though off")));
    }

    #[test]
    fn a_switch_the_user_set_is_kept() {
        let (set, kept) = plan(|name| name == "LARP_ASYNC_COMPUTE");
        assert_eq!(kept, ["LARP_ASYNC_COMPUTE"]);
        assert_eq!(set.len(), DEFAULTS.len() - 1);
        assert!(set.iter().all(|(name, _)| *name != "LARP_ASYNC_COMPUTE"));
    }

    #[test]
    fn leave_out_follows_the_card_and_the_list() {
        let (new, old) = (RX_9070.1, RX_7900.1);
        for unset in [None, Some(""), Some("default")] {
            assert_eq!(leave_out_list(unset, new), [MESH_RX_9000]);
            assert!(leave_out_list(unset, old).is_empty());
        }
        for off in ["off", "0", " NONE "] {
            assert!(leave_out_list(Some(off), new).is_empty());
        }
        assert_eq!(leave_out_list(Some("on"), old), [MESH_RX_9000]);
        let asked = DEFAULTS.iter().find(|(name, _)| *name == "LARP_AMD_LEAVE_OUT").unwrap().1;
        assert_eq!(leave_out_list(Some(asked), new), [MESH_RX_9000, "4cc64e0e379e2541"]);
        assert_eq!(leave_out_list(Some("4CC64E0E379E2541, bad,4cc64e0e379e2541"), new), ["4cc64e0e379e2541"]);
    }
}
