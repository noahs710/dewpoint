//! File-only production practice adapter. This binary never creates a VoiceEngine,
//! dispatches a command, opens a device, captures audio, or reads application data.
use std::io::{self, BufRead, Write};
fn main() -> io::Result<()> {
    let mut output = io::BufWriter::new(io::stdout().lock());
    for (i, line) in io::stdin().lock().lines().enumerate() {
        let line = line?;
        if i >= 4096 || line.len() > 4096 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "fixture bounds exceeded"));
        }
        let Some((wake, text)) = line.split_once('\t') else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected wake TAB transcript"));
        };
        if wake.len() > 80 || text.contains('\t') {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid input"));
        }
        let started = std::time::Instant::now();
        let result = dewpoint_voice::practice(text, wake);
        let nanos = started.elapsed().as_nanos();
        writeln!(output, "{nanos}\t{result}")?;
    }
    output.flush()
}
