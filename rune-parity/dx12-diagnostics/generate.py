import difflib, hashlib, pathlib
base=pathlib.Path('rune-preview/sdk')
out=pathlib.Path('rune-parity/dx12-diagnostics')
changes={}
def edit(rel, mutate):
    raw=(base/rel).read_bytes()
    old=raw.decode('utf-8')
    # Preserve local file newline convention.
    norm=old.replace('\r\n','\n')
    new=mutate(norm)
    if new==norm: raise AssertionError(rel)
    changes[rel]=(norm,new,hashlib.sha256(raw).hexdigest())
def exactly(s,old,new,n=1):
    if s.count(old)!=n: raise AssertionError(f"Expected {n} occurrences, got {s.count(old)}: {old!r}")
    return s.replace(old,new)
def loader(s):
    s=exactly(s,'''type D3D12CreateDeviceFn = unsafe extern "system" fn(''','''/// Deliberately excludes LUID, adapter descriptions, driver paths, host names,
/// pointers and other machine-specific identifiers. Vendor/device are PCI model
/// IDs; multiple same-model adapters can produce identical receipts.
#[derive(Clone, Copy)]
pub(super) struct DeviceProbeIdentity {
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

fn report_device_probe(identity: DeviceProbeIdentity, level: D3D_FEATURE_LEVEL, hr: HResult, device_returned: bool) {
    use std::io::Write as _;
    // Diagnostics must not panic or change selection when stderr is unavailable.
    let _ = writeln!(
        std::io::stderr().lock(), "{}",
        device_probe_line(identity, level.0 as u32, hr.0 as u32, device_returned),
    );
}

type D3D12CreateDeviceFn = unsafe extern "system" fn(''')
    s=exactly(s,'''    ) -> Result<ID3D12Device, Dx12Error> {
        let (hr, raw) = with_device_creation_guard(''','''    ) -> Result<ID3D12Device, Dx12Error> {
        self.create_device_inner(adapter, level, None)
    }

    /// Adapter selection has already obtained GetDesc1; carry exactly its
    /// non-unique model IDs so diagnostics require no additional COM/GPU query.
    pub(super) fn create_device_with_probe(
        &self,
        adapter: &IDXGIAdapter1,
        level: D3D_FEATURE_LEVEL,
        identity: DeviceProbeIdentity,
    ) -> Result<ID3D12Device, Dx12Error> {
        self.create_device_inner(adapter, level, Some(identity))
    }

    fn create_device_inner(
        &self,
        adapter: &IDXGIAdapter1,
        level: D3D_FEATURE_LEVEL,
        identity: Option<DeviceProbeIdentity>,
    ) -> Result<ID3D12Device, Dx12Error> {
        let (hr, raw) = with_device_creation_guard(''')
    s=exactly(s,'''        hr.ok().map_err(|e| Dx12Error::from_win("D3D12CreateDevice", &e))?;''','''        // Record the real HRESULT before hr.ok()/from_win erase its numeric
        // value, and outside the device-creation synchronization guard.
        if let Some(identity) = identity {
            report_device_probe(identity, level, hr, !raw.is_null());
        }
        hr.ok().map_err(|e| Dx12Error::from_win("D3D12CreateDevice", &e))?;''')
    s+='''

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
'''
    return s
def adapter(s):
    s=exactly(s,'''    D3d12Lib, DeviceKey, Dx12Counters, decode_adapter_name, query_allow_tearing,''','''    D3d12Lib, DeviceKey, DeviceProbeIdentity, Dx12Counters, decode_adapter_name, query_allow_tearing,''')
    s=exactly(s,'''    raw: &IDXGIAdapter1,
    name: &str,
) -> Result<PrecreatedDevice, Dx12Error> {
    let device = lib.create_device(raw, D3D_FEATURE_LEVEL_11_0)?;''','''    raw: &IDXGIAdapter1,
    desc: &DXGI_ADAPTER_DESC1,
    name: &str,
) -> Result<PrecreatedDevice, Dx12Error> {
    let identity = DeviceProbeIdentity {
        vendor: desc.VendorId,
        device: desc.DeviceId,
        software: is_software_desc(desc),
    };
    let device = lib.create_device_with_probe(raw, D3D_FEATURE_LEVEL_11_0, identity)?;''')
    s=exactly(s,'''    let queried = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            ptr::from_mut(&mut opts).cast(),
            size_of_val(&opts) as u32,
        )
    }
    .is_ok();
    let tier = if queried {''','''    let query_result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            ptr::from_mut(&mut opts).cast(),
            size_of_val(&opts) as u32,
        )
    };
    // CheckFeatureSupport's wrapper normalizes success to (), so report raw
    // numeric HRESULT only on failure rather than fabricating a success code.
    let queried = query_result.is_ok();
    let tier = if queried {''')
    s=exactly(s,'''    if !supports_d3d12_resource_binding_tier(tier) {
        drop(device);''','''    {
        use std::io::Write as _;
        let mut stderr = std::io::stderr().lock();
        match query_result {
            Ok(()) => {
                let _ = writeln!(stderr, "rune: DX12 adapter probe stage=CheckFeatureSupport(D3D12_OPTIONS) vendor=0x{:04x} device=0x{:04x} software={} query=ok binding_tier={} accepted={}", identity.vendor, identity.device, identity.software, tier.0, supports_d3d12_resource_binding_tier(tier));
            }
            Err(hr) => {
                let _ = writeln!(stderr, "rune: DX12 adapter probe stage=CheckFeatureSupport(D3D12_OPTIONS) vendor=0x{:04x} device=0x{:04x} software={} hresult=0x{:08x} binding_tier=unknown accepted=false", identity.vendor, identity.device, identity.software, hr.0 as u32);
            }
        }
    }
    if !supports_d3d12_resource_binding_tier(tier) {
        drop(device);''')
    s=exactly(s,'create_tier2_device(&self.lib, &raw, &name)?','create_tier2_device(&self.lib, &raw, &desc, &name)?',2)
    s=exactly(s,'create_tier2_device(&self.lib, &self.raw, &self.info.name)?','create_tier2_device(&self.lib, &self.raw, &self.desc, &self.info.name)?',2)
    return s
edit('crates/rune-gpu/src/dx12/device/loader.rs',loader)
edit('crates/rune-gpu/src/dx12/device/adapter.rs',adapter)
patch=''.join('diff --git a/{0} b/{0}\n'.format(rel)+''.join(difflib.unified_diff(old.splitlines(keepends=True),new.splitlines(keepends=True),fromfile='a/'+rel,tofile='b/'+rel)) for rel,(old,new,_) in changes.items())
(out/'adapter-probe.patch').write_bytes(patch.encode())
for rel,(old,new,sha) in changes.items():
    print(f'ORIGINAL {rel} SHA256 {sha}')
    (out/pathlib.Path(rel).name).write_bytes(new.encode())
# Extract exact new pure formatter and exact actual tests, replacing only imports
# to make stand-alone execution independent of Rune/GPU/toolchain cargo builds.
s=changes['crates/rune-gpu/src/dx12/device/loader.rs'][1]
a=s.index('#[derive(Clone, Copy)]\npub(super) struct DeviceProbeIdentity')
b=s.index('\nfn report_device_probe',a)
fixture=s[a:b].replace('pub(super) struct','struct')
tests=s[s.index('#[cfg(test)]\nmod adapter_probe_diagnostic_tests'):]
(out/'receipt_fixture.rs').write_bytes((fixture+'\n'+tests).encode())
