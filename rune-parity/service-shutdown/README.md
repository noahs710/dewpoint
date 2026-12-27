# Dewpoint owned API service shutdown candidate

Apply only to matching active server source SHA256:
4CC558293363329BFFDDC912E724AE82485A310B09B3C7469D79108600150C8A.

Candidate patch: service-shutdown.patch (1E99927E2230DEB226AD2306F73572EA8CED6ABD847B805E30A6A4573DA7C1D1).
Candidate full source: server.rs (47674A4565E6A480D4FDB2FAFC3F97D76588F415A2E50DE0327AF420C0464D54).
git apply --check succeeded; no active source was edited.

## Root cause
The old ApiServer::stop consumed its handle and discarded the 2s timeout result. Its one-shot signal only reached the Axum top-level serve future. The upgraded WebSocket callback selected only engine snapshot/input; send, receive and command replies could block beyond stop. The installed Axum 0.8.9 extract/ws.rs:on_upgrade explicitly creates an independent Tokio task. Only tracking HTTP serve completion could therefore incorrectly report service release.

## New contract
Existing public ApiState { engine }, router(engine), ApiServer::start, port and stop()->() remain callable without source changes. Independent routers have no owned service cancellation, matching previous behavior. Use:
```rust
use dewpoint_api::server::ApiStopOutcome;
match server.stop_checked().await {
    ApiStopOutcome::Released => { /* publish verified graceful stop; eligible for next bind */ }
    ApiStopOutcome::TimedOut { listener_task_joined, websocket_drained } => {
        /* publish timeout explicitly; do not silently mark stopped/rebind */
    }
    ApiStopOutcome::Failed { reason, websocket_drained } => {
        /* publish failure explicitly */
    }
}
```

The owner-controlled admission gate rejects late requests (503 JSON), records leases before Axum spawns detached upgrade tasks, and closes admission atomically on stop. Cancellation wraps the full WebSocket work future (including blocked sends, receive, snapshot waits or command reply); existing pending engine actions are not revoked. Best-effort Going Away frame is capped at 100ms; socket drops before lease. Graceful HTTP serve join plus all tracked upgrade leases dropped => Released. Grace timeout is 2s with at most 250ms additional wait after aborting parent listener task; aborted HTTP connection tasks are not asserted drained and outcome always remains TimedOut. A pending pre-callback Axum upgrade has no exposed abort handle; its lease prevents false release, timeout truthfully indicates it may remain. Drop begins cancellation/graceful behavior but only explicit awaited stop_checked can certify success. Cancelling the stop future before it returns likewise cannot certify release.

This is API service ownership evidence, not a proof of immediate TCP port rebind, peer close-handshake receipt or cancellation/rollback of engine work already enqueued. Do not add actual API restart behavior until consumer handles each outcome.

## Offline validation
test_candidate.py reconstructs exact API dependency fingerprints from the existing dewpoint-api-e7551ef4cd95634e debug artifact and selects current dewpoint-core-8ff3f6602c5009cc (CARTA and daily schema). It compiles the full candidate with rustc --edition=2021 --test and executes ONLY shutdown_tests. Seven synthetic tests passed: closed admission and late upgrade lease, blocked work cancellation/biased preemption, synthetic pending command reply receiver dropped, successful graceful join plus drain, joined listener with lingering upgrade timeout, stuck listener abort without false success, completed serve error failure.
No listening socket, HTTP requests, real engine initialization, user Store, external network, physical device or driver action was performed.
