//! Manually route P6 synthetic file-only transcripts through the exact local
//! practice parser. This example neither captures sound nor executes commands.
#[cfg(windows)]
fn main() {
    use serde_json::{Value, json};
    use std::path::PathBuf;
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().expect("expected decode.json from p6_handsfree_corpus.py"));
    assert!(args.next().is_none(), "exactly one synthetic receipt path is required");
    let root: Value = serde_json::from_slice(&std::fs::read(&input).expect("read synthetic receipt"))
        .expect("parse synthetic receipt");
    let cases = root["results"].as_array().expect("receipt results");
    let mut out = Vec::with_capacity(cases.len());
    let start = std::time::Instant::now();
    for row in cases {
        let expected = row["expected"].as_str().expect("expected route");
        let reference = row["reference"].as_str().expect("reference phrase");
        let transcript = row["transcript"].as_str().expect("raw transcript");
        let expected_text = match expected {
            "NoWake" => "Missing wake phrase. Say puffco first.".to_owned(),
            "Unsupported" => "Unrecognized. Try: puffco, battery.".to_owned(),
            action => format!("Recognized {action}. Nothing executed."),
        };
        let reference_route = dewpoint_voice::practice(reference, "puffco");
        assert_eq!(reference_route, expected_text, "incorrect fixture expectation: {reference}");
        let route = dewpoint_voice::practice(transcript, "puffco");
        let success = route == expected_text;
        out.push(json!({"id":row["id"],"voice":row["voice"],"tier":row["tier"],
            "reference":reference,"transcript":transcript,"expected":expected_text,
            "route":route,"passed":success}));
    }
    println!("{}", serde_json::to_string_pretty(&json!({"route_elapsed_us":start.elapsed().as_micros(),
        "results":out, "limitations":"Pure practice parser, no command dispatch."})).unwrap());
}

#[cfg(not(windows))]
fn main() { panic!("Windows synthetic receipt route fixture"); }
