# Scoped history mutation candidate (after PhysicalControlScope)

Active engine baseline B8DE92D39EAEFC865A7B23F5144C0E1B756D841B2CAE80FB169FCE01B19B3924 remains untouched. This candidate's immediate base is the frozen PhysicalControlScope source E76FE15FC4FD530ECF911962E8AADDEF63BC6858684C04C6846728292786F642. Apply control-scope.patch first, then this history-scoped.patch. The private ScopedAdmission enum adds History alongside the existing Device/Control; the latter two handlers and legacy None path remain unchanged.

- History patch SHA256 94B2C37DF7768B5692EBE7C65CE463C671A5F808876C9A8FD92024640B7481C4.
- Combined engine.rs SHA256 ED8D412921DA2FD188FE477799EE6CAFC88BD60AE16A48BEB5DFA39C077B1E9E.
- Applied/check-tested against exact control candidate in an isolated W copy; normalized source equals combined candidate.
- Full actual core direct rustc test build in W:\Dewpoint-Offline\history-scoped-isolated-20261227; filtered 6 history tests + 3 existing PhysicalControlScope tests => 9/9 passes. Three pre-existing unused-code warnings. No Cargo build, physical session, file-backed Store, network or actual user mutation.

## UI integration contract

Selected deletion:
1. Read the selected full SessionRecord using the authorized existing Engine::session_detail, not the capped summary.
2. Capture Engine::history_delete_scope(&displayed_record) before showing confirmation. This already verifies uniquely matching authoritative record and captures exact fingerprint.
3. Show the record identity and explicit destructive confirmation. Store this *single-use* HistoryScope with the confirmation; on confirm call Engine::call_history_scoped(scope, Op::DeleteSession{id}). Do not refresh/re-capture scope silently on the confirm click.
4. On any refusal, reread latest data; require a fresh confirmation. Never fall back to Engine::call(Op::DeleteSession).

Clear:
1. Explicitly fetch Engine::history_clear_evidence() when initiating clear. It returns all authoritative summaries (up to existing 2000 Store cap), and a private scope built atomically from the entire ordered list of IDs and full record fingerprints. If no records, malformed records, duplicate IDs or excessive size, it refuses.
2. Display actual total count and clarify if it includes records not visible in the currently filtered/300-summary view. Confirm ALL captured records, not just the visible rows. Present full authoritative evidence as needed. Prepare hashing off the UI thread if necessary.
3. On confirmation call Engine::call_history_scoped(evidence.into_scope(), Op::ClearSessions). No scope constructor from Snapshot or partial IDs is provided. Never invoke unscoped clear on error.

## Host invariants
Single-use scope captures Weak identity of Engine's Store (cannot cross engines), unique IDs and deterministic SHA-256 of complete finite serialized SessionRecord (score, trace and heater power included). Rejects nonfinite data by exhaustive field checks; future fields require deliberate handling. Ordered vector equality detects added/deleted/reordered/content-changed records including records hidden beyond summary cap. Compare and mutate only within same Store lock; no await, no legacy fallback. Busy recording, pending start, curve, raw heating, or heating state deny before mutation. Rejected scope does not save/write any dirty data. Successful mutation uses existing save_if_dirty and mirrors legacy last-result/activity side effects; on save error memory ownership is restored and caller sees error. Existing Store writer's fallback copy/atomicity limitations remain and this is not a new disk-transaction guarantee.

Tests use only synthetic in-memory sessions: wrong engine/op/nonfinite, duplicate IDs, same-id content change before queued dispatch, hidden record changed, complete 301-record clear, additions/deletions/reorder, explicit pending-start/recording/curve/heating guards, exact unscoped legacy compatibility.
