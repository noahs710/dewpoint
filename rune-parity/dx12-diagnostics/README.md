# Rune DX12 adapter-probe receipt (source-only candidate)

## Evidence
- Existing snapshot.log shows "DX12 D3D12CreateDevice: The parameter is incorrect." It does not include a numeric HRESULT or model identity.
- In crates/rune-gpu/src/dx12/device/adapter.rs, request_adapter's hardware closure discards failures using wrap_adapter_checked(...).ok(); after hardware fails, it attempts WARP. The visible terminal error can therefore be WARP's, not the physical Radeon.
- create_tier2_device requests D3D_FEATURE_LEVEL_11_0, and then checks ResourceBindingTier >= 2. These are separate admissions.
- In loader.rs, D3d12Lib::create_device converts raw HRESULT through Dx12Error::from_win, losing its numeric representation in the ordinary HResult branch.
- SDK source gives FL_11_0 = 0xb000, ID3D12Device IID = 189819f1-1db6-4b57-be54-1821339b85f7, D3D12CreateDeviceFn uses the expected argument types. No source-proven ABI defect or grounds to alter level, adapter type or fallback.

## Patch
Apply only when the SDK is idle, from rune-preview/sdk:
    git apply --check <absolute path to adapter-probe.patch>
    git apply <absolute path to adapter-probe.patch>

Original file SHA256:
- loader.rs: 5d3b8f3c1978b911b85574e27cd840c75be621494cda00b5c945c094846eceaf
- adapter.rs: 095757af1a3182edb8cc837cab009b13cf486829d9b97eba122ed369f1a72cfc

No extra COM queries: carry exact VendorId/DeviceId from previously read DXGI_ADAPTER_DESC1, software classification from existing helper. Device creation returns exact numeric HRESULT and whether an output pointer was non-null; no pointer value is logged. Minimum requested feature level explicitly identified, not the adapter's maximum supported level. CheckFeatureSupport failure HRESULT is preserved; successful wrapper return is reported query=ok rather than an invented exact success HRESULT. No fallback/priority/settings/stderr-error behavior changes (write errors ignored). This logs only actual creation probes; adapters excluded before creation or failing GetDesc1 have no receipt and same-model devices cannot be distinguished (purposefully no LUIDs/serial/name paths).

## Validation
- git apply --check: PASS.
- Extracted exact new formatter and its source-owned tests into receipt_fixture.rs (only pub(super) changed to private for standalone crate).
- rustc --edition 2024 --test receipt_fixture.rs -o <temp executable>
- Run: 1 test passed, with synthetic AMD ID, WARP ID, E_INVALIDARG, success and success/null examples.

No shared SDK edit, full Cargo compile, GPU/driver execution, app launch or runtime diagnosis performed.
