# Optional scoped curve run candidate

- Active engine base: CA5C8FD76423FC1C0D312AAF98325C472E6FE1C7C83E2E1E7E3003B7BC02884D
- Patch: C283FC106CC83BE184EC1610978EEC4EC32CF24E87170342E4EFFACDA254E605
- Candidate source: B8F4CF3710C09FCE9AB5C80502C865B49E0BD74322E79680C82E81C5CF755A44
- `git apply --check rune-parity/curve-run-scoped/curve-run-scoped.patch` passed on active workspace; **not applied**.
- Direct rustc complete actual-core test build `python rune-parity/curve-run-scoped/test_candidate.py` (isolated source copied to `W:\Dewpoint-Offline\curve-scope-isolated-20261227`) passed 5/5 new pure tests with three pre-existing unused-code warnings. No Cargo build, device, simulator, network, actual Store files, or heater execution.

## Contract

Rune must expose live mode only, refuse simulator/preview/read-only CARTA and capture `Engine::curve_run_scope(&displayed_snapshot, &displayed_curve)` at review/confirmation initiation. Keep the private non-Clone `CurveRunScope` with that confirmation, then on explicit confirmation consume it using `Engine::call_curve_scoped(scope, Op::RunCurve{id})` on same owned Engine. Do not recapture after confirmation, never use unscoped fallback, reject expired click/reopen confirmation. Existing legacy API still accepts unscoped calls unchanged.

Scope contains exact unique canonical stored curve (all fields and ordered keyframes), engine Store identity, active and scratch profiles, physical transport/serial/family/epoch, original telemetry timestamp, driver and cutoff settings. It verifies idle, no pending start/recording/curve/scan, fresh telemetry at review and both before/after bounded actor read-only preflight, finite battery/chamber/thermal data and accepted curve setpoints, and no prior vault. Wire checks require current exact active and scratch profiles, complete readable backup leaves, current active slot/state and direct safety telemetry. The legacy handler still owns its existing scratch backup and durable save and healing/restoration path. The serialized actor cannot interleave a reconnect or Store write before handler dispatch and external Engine store_data returns clones. Physical device buttons can still change the state outside the actor after any read; no physical atomicity, timing, safety, compatibility or heater outcome is established here. This narrower opt-in may disable runs on firmware without an authoritative readback; do not weaken or bypass for support claims.

Tests synthetic: matching pure canonical and observer admission; wrong operation/id; stale metadata, duplicate canonical ID, outstanding vault; heating/pending/recording/curve/scan/stale telemetry, changed active/scratch profiles/settings, unavailable battery, high chamber temperature and unknown state; stale transport identity/epoch/read-only CARTA/simulator/disconnect; exact weak Store ownership. No test dispatches Op::RunCurve.
