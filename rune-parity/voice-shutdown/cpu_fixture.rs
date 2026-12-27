//! CPU-only lifecycle fixture. Platform factories are inert stubs; all lifecycle
//! cases construct explicit Mock/GatedBackend instances, never audio services.
#[path="engine.rs"] mod engine;
#[path="../../crates/dewpoint-voice/src/parser.rs"] mod parser;
#[path="../../crates/dewpoint-voice/src/types.rs"] mod types;
pub const ENGINE_NAME:&str="Fixture: no microphone";
#[cfg(windows)] mod sapi {pub struct SapiBackend; impl SapiBackend{pub fn new(_:bool,_:Option<String>)->Self{Self}}impl crate::engine::Backend for SapiBackend{fn run(&mut self,_:&std::sync::Arc<crate::engine::Inner>)->crate::engine::SessionOutcome{panic!("platform backend forbidden in CPU-only fixture")}}}
#[cfg(windows)] mod winrt {pub struct WindowsBackend;impl WindowsBackend{pub fn new(_:bool)->Self{Self}}impl crate::engine::Backend for WindowsBackend{fn run(&mut self,_:&std::sync::Arc<crate::engine::Inner>)->crate::engine::SessionOutcome{panic!("platform backend forbidden in CPU-only fixture")}}}
