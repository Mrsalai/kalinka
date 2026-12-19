//! Shared by the Windows launcher and the D3D12 host. Persist PCI addresses,
//! not boot-local LUIDs or enumeration indices.
use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTERADDRESS, D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID,
    D3DKMT_QUERYADAPTERINFO, D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo,
    KMTQAITYPE_ADAPTERADDRESS,
};
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIFactory1,
};

#[derive(Debug, Default)]
pub struct Card {
    pub pci: String,
    pub name: String,
    pub outputs: Vec<String>,
    #[allow(dead_code, reason = "Only the D3D12 host resolves the adapter by LUID")]
    pub luid: LUID,
    pub subsystem: u32,
}

fn address(luid: LUID) -> Result<Option<String>, String> {
    let mut open = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: luid,
        hAdapter: 0,
    };
    let mut address = D3DKMT_ADAPTERADDRESS::default();
    // SAFETY: DXGI supplied the LUID. The query writes into a live typed
    // buffer, and the handle is closed even when the query fails.
    unsafe {
        let status = D3DKMTOpenAdapterFromLuid(&mut open);
        if status.is_err() {
            return Err(format!("Opening GPU for PCI lookup: {status:?}"));
        }
        let query = D3DKMTQueryAdapterInfo(&mut D3DKMT_QUERYADAPTERINFO {
            hAdapter: open.hAdapter,
            Type: KMTQAITYPE_ADAPTERADDRESS,
            pPrivateDriverData: (&raw mut address).cast(),
            PrivateDriverDataSize: size_of_val(&address) as u32,
        });
        let close = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
            hAdapter: open.hAdapter,
        });
        if query.is_err() || close.is_err() {
            return Err(format!(
                "GPU PCI lookup failed: query={query:?}, close={close:?}"
            ));
        }
    }
    let (bus, device, function) = (
        address.BusNumber,
        address.DeviceNumber,
        address.FunctionNumber,
    );
    pci_address(bus, device, function)
}

fn pci_address(bus: u32, device: u32, function: u32) -> Result<Option<String>, String> {
    // A disconnected DXGI alias can report all bits set instead of a PCI slot.
    if (bus, device, function) == (u32::MAX, 0xffff, 0xffff) {
        return Ok(None);
    }
    if bus > 255 || device > 31 || function > 7 {
        return Err(format!(
            "Invalid GPU PCI address: {bus}:{device}.{function}"
        ));
    }
    Ok(Some(format!("{bus:02x}:{device:02x}.{function:x}")))
}

fn text(value: &[u16]) -> String {
    String::from_utf16_lossy(value.split(|&c| c == 0).next().unwrap_or_default())
}

pub fn enumerate() -> Result<Vec<Card>, String> {
    let mut cards: Vec<Card> = Vec::new();
    // SAFETY: descriptors and output interfaces are queried from live DXGI parents.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| e.to_string())?;
        for index in 0.. {
            let adapter = match factory.EnumAdapters1(index) {
                Ok(adapter) => adapter,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(e.to_string()),
            };
            let desc = adapter.GetDesc1().map_err(|e| e.to_string())?;
            if desc.VendorId != 0x10de || desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let mut outputs = Vec::new();
            for i in 0.. {
                let output = match adapter.EnumOutputs(i) {
                    Ok(output) => output,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(e) => return Err(e.to_string()),
                };
                let info = output.GetDesc().map_err(|e| e.to_string())?;
                if info.AttachedToDesktop.as_bool() {
                    outputs.push(text(&info.DeviceName));
                }
            }
            let Some(pci) = address(desc.AdapterLuid)? else {
                if outputs.is_empty() {
                    continue;
                }
                return Err("Active NVIDIA display has no PCI address".into());
            };
            let card = Card {
                pci,
                name: text(&desc.Description),
                outputs,
                luid: desc.AdapterLuid,
                subsystem: desc.SubSysId,
            };
            // A display board can also appear as a disconnected DXGI alias.
            if let Some(previous) = cards.iter_mut().find(|other| other.pci == card.pci) {
                if previous.subsystem != card.subsystem
                    || previous.name != card.name
                    || previous.outputs.is_empty() == card.outputs.is_empty()
                {
                    return Err(format!("Ambiguous GPU PCI address {}", card.pci));
                }
                if !card.outputs.is_empty() {
                    *previous = card;
                }
            } else {
                cards.push(card);
            }
        }
    }
    Ok(cards)
}

pub fn select(cards: &[Card], manual: Option<(&str, &str)>) -> Result<(usize, usize), String> {
    if let Some((render, display)) = manual {
        let find = |pci: &str| {
            cards
                .iter()
                .position(|c| c.pci.eq_ignore_ascii_case(pci))
                .ok_or_else(|| format!("NVIDIA GPU not found: {pci}"))
        };
        let (r, d) = (find(render)?, find(display)?);
        if r == d || cards[d].outputs.is_empty() {
            return Err("Choose distinct GPUs and an active desktop output for display".into());
        }
        return Ok((r, d));
    }
    if let [a, b] = cards {
        match (a.outputs.is_empty(), b.outputs.is_empty()) {
            (true, false) => return Ok((0, 1)),
            (false, true) => return Ok((1, 0)),
            _ => {}
        }
    }
    Err("Automatic dual GPU needs two NVIDIA GPUs, only one driving desktop displays".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(pci: &str, name: &str, attached: bool) -> Card {
        Card {
            pci: pci.into(),
            name: name.into(),
            outputs: if attached {
                vec!["DISPLAY1".into()]
            } else {
                vec![]
            },
            ..Default::default()
        }
    }

    #[test]
    fn disconnected_alias_has_no_slot_but_malformed_addresses_still_fail() {
        assert_eq!(pci_address(u32::MAX, 65535, 65535), Ok(None));
        assert_eq!(pci_address(9, 0, 0), Ok(Some("09:00.0".into())));
        assert!(pci_address(256, 0, 0).is_err());
        assert!(pci_address(9, 32, 0).is_err());
        assert!(pci_address(9, 0, 8).is_err());
    }

    #[test]
    fn mixed_models_follow_the_display_not_enumeration_order() {
        let mut cards = [
            gpu("0a:00.0", "RTX 3080", true),
            gpu("01:00.0", "RTX 4090", false),
        ];
        assert_eq!(select(&cards, None), Ok((1, 0)));
        cards.reverse();
        assert_eq!(select(&cards, None), Ok((0, 1)));
        assert!(select(&cards, Some(("0a:00.0", "01:00.0"))).is_err());
        assert!(select(&cards[..1], None).is_err());
    }

    #[test]
    fn manual_pair_resolves_identical_gpus_but_rejects_stale_or_duplicate_slots() {
        let cards = [gpu("0a:00.0", "RTX", true), gpu("01:00.0", "RTX", true)];
        assert!(select(&cards, None).is_err());
        assert_eq!(select(&cards, Some(("01:00.0", "0A:00.0"))), Ok((1, 0)));
        assert!(select(&cards, Some(("01:00.0", "01:00.0"))).is_err());
        assert!(select(&cards, Some(("03:00.0", "01:00.0"))).is_err());
    }
}
