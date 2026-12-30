// SPDX-License-Identifier: MIT
//! A manifest's text is taken or refused as Python's `json` takes or refuses it, and
//! what the crate writes it reads back equal.
//!
//! Two differences, both on the strict side: half of a surrogate pair is an error here
//! (`json.loads` takes it), and `-0` is no integer to `serde_json`.

use std::path::{Path, PathBuf};

use z80_rust::conformance::{load_manifest, write_checkpoint, ConformanceHost, MemorySegment};
use z80_rust::Z80;

fn folder(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A manifest with `name` and `steps` put in as they are, quotes included.
fn text(name: &str, steps: &str) -> String {
    format!(r#"{{"version":1,"name":{name},"memory":[],"stop":{{"max_steps":{steps}}}}}"#)
}

#[test]
fn text_that_python_reads_is_read_the_same() {
    let path = folder("text-taken").join("manifest.json");
    for (name, value) in [
        (r#""\ud83d\ude00""#, "\u{1F600}"),
        ("\"\u{1F600}\"", "\u{1F600}"),
        (r#""\u00e9\/\"\\\b\f\n\r\t""#, "\u{E9}/\"\\\u{8}\u{C}\n\r\t"),
        ("\"a\u{7F}\"", "a\u{7F}"),
    ] {
        std::fs::write(&path, text(name, "20")).unwrap();
        let manifest = load_manifest(&path).unwrap();
        assert_eq!(
            (manifest.name.as_str(), manifest.stop.max_steps),
            (value, 20)
        );
    }
}

#[test]
fn text_that_python_refuses_is_refused() {
    let path = folder("text-refused").join("manifest.json");
    for refused in [
        text("\"x\"", "020"),
        text("\"x\"", "20."),
        text("\"x\"", ".5"),
        text("\"x\"", "+20"),
        text("\"x\"", "0x14"),
        text("\"a\tb\"", "20"),
        text("\"a\u{1}b\"", "20"),
        text(r#""\u+123""#, "20"),
        text(r#""\u12""#, "20"),
        text(r#""\x41""#, "20"),
        text("'x'", "20"),
        text("\"x\"", "20,"),
        text("\"x\"", "20") + " x",
        text("\"x\"", "20") + " // x",
        String::from("\u{FEFF}") + &text("\"x\"", "20"),
        String::from("\u{A0}") + &text("\"x\"", "20"),
        String::new(),
        // Half of a pair: a high half alone, a low one, a high one before another character.
        text(r#""\ud83d""#, "20"),
        text(r#""\ude00""#, "20"),
        text(r#""\ud83dx""#, "20"),
        text(r#""\ud83d\u0041""#, "20"),
    ] {
        std::fs::write(&path, &refused).unwrap();
        assert!(load_manifest(&path).is_err(), "{refused}");
    }
}

#[test]
fn every_manifest_the_crate_writes_reads_back_equal() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = folder("written");
    let mut written = 0;
    for source in ["tests/data", "conformance/interrupts", "conformance/host"] {
        for entry in std::fs::read_dir(root.join(source)).unwrap() {
            let path = entry.unwrap().path();
            if !path.to_str().unwrap().ends_with(".json")
                || path.ends_with("rejected-manifests.json")
            {
                continue;
            }
            let mut manifest = load_manifest(&path).unwrap();
            manifest.events.clear(); // checkpoints refuse them
            manifest.name += " \u{1F600}\u{FFFF}\u{E9}\"\\\n\u{1}\u{7F}";
            let mut cpu = Z80::new(ConformanceHost::new(&manifest));
            cpu.restore_state(&manifest.initial);
            let checkpoint = write_checkpoint(&manifest, &cpu, 7, 9, &dir).unwrap();

            manifest.name += "-000000000007";
            manifest.stop.max_steps = 9;
            manifest.memory = vec![MemorySegment {
                address: 0,
                data: cpu.bus.memory.to_vec(),
            }];
            assert_eq!(load_manifest(&checkpoint).unwrap(), manifest);
            written += 1;
        }
    }
    assert!(written > 20);
}
