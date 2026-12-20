//! Sequential JSON Lines jobs. The manifest can be replayed after interruption.
use folium_sdk::{Request, Workspace};
use serde_json::json;
use std::io::{self, BufRead, Read, Write};

const MAX_LINE: u64 = 64 * 1024;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Summary {
    pub processed: u64,
    pub failed: u64,
}

/// Flush one result per input line. Document errors are isolated, transport errors
/// stop consumption so the caller can reconnect and replay the original manifest.
pub fn run(
    workspace: &Workspace,
    mut input: impl BufRead,
    mut output: impl Write,
) -> io::Result<Summary> {
    let mut line = Vec::new();
    let mut summary = Summary::default();
    loop {
        line.clear();
        let n = input
            .by_ref()
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            return Ok(summary);
        }
        summary.processed += 1;
        let request = if n as u64 > MAX_LINE {
            if !line.ends_with(b"\n") {
                input.skip_until(b'\n')?;
            }
            None
        } else {
            serde_json::from_slice::<Request>(&line).ok()
        };
        let result = match request {
            Some(req) => workspace.execute(&req).map_err(|_| "job"),
            None => Err("request"),
        };
        let row = match result {
            Ok(report) => json!({"line":summary.processed,"report":report}),
            Err(kind) => {
                summary.failed += 1;
                json!({"line":summary.processed,"error":kind})
            }
        };
        writeln!(output, "{row}")?;
        output.flush()?;
    }
}
