#[derive(Clone, Copy)]
struct DeviceProbeIdentity {
    pub vendor: u32,
    pub device: u32,
    pub software: bool,
}

fn device_probe_line(
    identity: DeviceProbeIdentity,
    minimum_feature_level: u32,
    hresult: u32,
    device_returned: bool,
) -> String {
    format!(
        "rune: DX12 adapter probe stage=D3D12CreateDevice vendor=0x{:04x} device=0x{:04x} software={} min_feature_level=0x{:04x} hresult=0x{:08x} device_returned={}",
        identity.vendor, identity.device, identity.software, minimum_feature_level, hresult, device_returned,
    )
}

#[cfg(test)]
mod adapter_probe_diagnostic_tests {
    use super::*;

    #[test]
    fn device_probe_receipts_preserve_exact_result_codes_and_only_model_ids() {
        let hardware = DeviceProbeIdentity { vendor: 0x1002, device: 0x1234, software: false };
        let warp = DeviceProbeIdentity { vendor: 0x1414, device: 0x008c, software: true };
        assert_eq!(
            device_probe_line(hardware, 0xb000, 0x80070057, false),
            "rune: DX12 adapter probe stage=D3D12CreateDevice vendor=0x1002 device=0x1234 software=false min_feature_level=0xb000 hresult=0x80070057 device_returned=false",
        );
        assert_eq!(
            device_probe_line(warp, 0xb000, 0, true),
            "rune: DX12 adapter probe stage=D3D12CreateDevice vendor=0x1414 device=0x008c software=true min_feature_level=0xb000 hresult=0x00000000 device_returned=true",
        );
        assert!(device_probe_line(hardware, 0xb000, 0, false).ends_with("hresult=0x00000000 device_returned=false"));
    }
}
