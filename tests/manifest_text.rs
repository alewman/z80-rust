// SPDX-License-Identifier: MIT
//! A manifest's text is taken or refused as Python's `json` takes or refuses it, and
//! what the crate writes it reads back equal.
//!
//! Two differences, both on the strict side: half of a surrogate pair is an error here
//! (`json.loads` takes it), and `-0` is no integer to `serde_json`.

use std::path::{Path, PathBuf};

use z80_rust::conformance::{
    load_manifest, trace_manifest, write_checkpoint, ConformanceHost, MemorySegment, RunError,
};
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
            manifest.name += " \u{1F600}\u{FFFF}\u{E9}\"\n\u{1}\u{7F}";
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

fn load(name: &str, memory: &str) -> Result<Vec<MemorySegment>, String> {
    let dir = folder(&format!("segments-{name}")); // tests run side by side
    std::fs::write(dir.join("four.bin"), [1, 2, 3, 4]).unwrap();
    let path = dir.join(format!("{name}.json"));
    let text =
        format!(r#"{{"version":1,"name":"x","memory":[{memory}],"stop":{{"max_steps":9}}}}"#);
    std::fs::write(&path, text).unwrap();
    load_manifest(&path).map(|manifest| manifest.memory)
}

#[test]
fn hexadecimal_is_what_python_takes() {
    let data = |text: &str| load("hex", &format!(r#"{{"address":0,"data":"{text}"}}"#));
    for spaced in ["3cdb0176", "3c db01  76", r" 3C\tDb\n01\r76\f"] {
        assert_eq!(
            data(spaced).unwrap()[0].data,
            [0x3C, 0xDB, 1, 0x76],
            "{spaced}"
        );
    }
    for refused in [
        "3",
        "3 c",
        "+f",
        "0x",
        "\u{E9}",
        "3\u{E9}",
        "3c\u{A0}db",
        " ",
    ] {
        assert!(data(refused).is_err(), "{refused:?}");
    }
}

#[test]
fn a_file_segment_lies_inside_its_file() {
    let part = |keys: &str| {
        load(
            "file",
            &format!(r#"{{"address":0,"file":"four.bin"{keys}}}"#),
        )
    };
    for (keys, wanted) in [
        ("", &[1, 2, 3, 4][..]),
        (r#","offset":3"#, &[4]),
        (r#","offset":1,"length":3"#, &[2, 3, 4]),
        (r#","length":4"#, &[1, 2, 3, 4]),
    ] {
        assert_eq!(part(keys).unwrap()[0].data, wanted, "{keys}");
    }
    let kind = "must be non-negative/positive integers";
    for (keys, message) in [
        (r#","length":5"#, "run past the end"),
        (r#","offset":1,"length":4"#, "run past the end"),
        (r#","offset":9,"length":1"#, "run past the end"),
        (
            r#","offset":1,"length":18446744073709551615"#,
            "run past the end",
        ),
        (r#","offset":4"#, kind),
        (r#","offset":5"#, kind),
        (r#","length":0"#, kind),
        (r#","offset":"1""#, kind),
        (r#","offset":true"#, kind),
        (r#","offset":-1"#, kind),
    ] {
        let error = part(keys).unwrap_err();
        assert!(error.contains(message), "{keys}: {error}");
    }
}

#[test]
fn a_checkpoint_stays_in_the_folder_it_was_given() {
    let dir = folder("names").join("in");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("manifest.json");
    std::fs::write(&path, text("\"x\"", "1")).unwrap();
    let mut manifest = load_manifest(&path).unwrap();
    let cpu = Z80::new(ConformanceHost::new(&manifest));
    for name in ["../out", "a/b", r"a\b", "/abs"] {
        manifest.name = name.to_string();
        let error = write_checkpoint(&manifest, &cpu, 0, 1, &dir).unwrap_err();
        assert!(error.to_string().contains("path separator"), "{name}");
    }
    assert!(!dir.join("../out-000000000000.json").exists());
    manifest.name = "..".to_string();
    let written = write_checkpoint(&manifest, &cpu, 0, 1, &dir).unwrap();
    assert_eq!(written, dir.join("..-000000000000.json"));
}

/// LD C,9; LD DE,1234h; CALL 5, in memory without a `$`.
#[test]
fn a_print_without_an_end_stops_the_run() {
    let path = folder("no-dollar").join("manifest.json");
    let text = r#"{"version":1,"name":"x","host":"cpm-minimal","initial":{"pc":256,"sp":61440},
        "memory":[{"address":256,"data":"0e09113412cd0500"}],"stop":{"max_steps":9}}"#;
    std::fs::write(&path, text).unwrap();
    let run = trace_manifest(&load_manifest(&path).unwrap(), |_| Ok(()));
    assert!(matches!(run, Err(RunError::UnterminatedString(0x1234))));
}
