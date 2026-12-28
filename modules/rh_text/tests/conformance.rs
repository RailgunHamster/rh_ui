//! Run with RH_TEXT_UCD pointing to the pinned Unicode data sets listed in docs/text.md.
use rh_text::{directional_runs, line_break::unicode_breaks};
use std::path::PathBuf;
use unicode_segmentation::UnicodeSegmentation;

fn data(name: &str, header: &str) -> String {
    let path = PathBuf::from(std::env::var_os("RH_TEXT_UCD").expect("RH_TEXT_UCD data directory"))
        .join(name);
    let data = std::fs::read_to_string(path).unwrap();
    assert!(data.lines().next().unwrap().contains(header));
    data
}
fn scalar(hex: &str) -> char {
    char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap()
}
fn expected_numbers(s: &str) -> Vec<usize> {
    s.split_whitespace()
        .map(|s| {
            if s == "x" {
                usize::MAX
            } else {
                s.parse().unwrap()
            }
        })
        .collect()
}
fn check_bidi(input: &str, base: Option<bool>, levels: &[usize], order: &[usize]) -> bool {
    let bytes: Vec<_> = input.char_indices().map(|(n, _)| n).collect();
    assert_eq!(bytes.len(), levels.len());
    let mut positions = Vec::new();
    for r in directional_runs(input, base) {
        let start = positions.len();
        for i in bytes.partition_point(|&x| x < r.start)..bytes.partition_point(|&x| x < r.end) {
            if levels[i] != usize::MAX {
                if levels[i] != r.level as usize {
                    return false;
                }
                positions.push(i);
            }
        }
        if r.level % 2 == 1 {
            positions[start..].reverse()
        }
    }
    positions == order
}
fn representative(class: &str) -> char {
    match class {
        "L" => 'a',
        "R" => 'א',
        "AL" => 'ا',
        "AN" => '١',
        "EN" => '1',
        "ES" => '+',
        "ET" => '$',
        "CS" => ',',
        "NSM" => '\u{0300}',
        "BN" => '\u{00ad}',
        "B" => '\u{2029}',
        "S" => '\t',
        "WS" => ' ',
        "ON" => '!',
        "LRE" => '\u{202a}',
        "RLE" => '\u{202b}',
        "PDF" => '\u{202c}',
        "LRO" => '\u{202d}',
        "RLO" => '\u{202e}',
        "LRI" => '\u{2066}',
        "RLI" => '\u{2067}',
        "FSI" => '\u{2068}',
        "PDI" => '\u{2069}',
        _ => panic!("unexpected bidi class {class}"),
    }
}

#[test]
#[ignore = "requires pinned Unicode conformance data"]
fn unicode_conformance() {
    let mut errors = 0;
    for (name, header, required) in [
        ("GraphemeBreakTest", "17.0.0", 766),
        ("LineBreakTest", "15.0.0", 7654),
        ("BidiCharacterTest", "16.0.0", 91707),
        ("BidiTest", "16.0.0", 770241),
    ] {
        let input = data(&format!("{name}.txt"), header);
        let (mut count, mut failures) = (0, 0);
        let mut levels = Vec::new();
        let mut order = Vec::new();
        for (idx, line) in input.lines().enumerate() {
            let line = line.split('#').next().unwrap().trim();
            if line.is_empty() {
                continue;
            }
            let mut check = |ok: bool| {
                count += 1;
                if !ok {
                    failures += 1;
                    if failures <= 75 {
                        eprintln!("{name} line {}: {line}", idx + 1)
                    }
                }
            };
            if name == "BidiCharacterTest" {
                let fields: Vec<_> = line.split(';').collect();
                let text: String = fields[0].split_whitespace().map(scalar).collect();
                let base = match fields[1] {
                    "0" => Some(false),
                    "1" => Some(true),
                    "2" => None,
                    _ => panic!(),
                };
                check(check_bidi(
                    &text,
                    base,
                    &expected_numbers(fields[3]),
                    &expected_numbers(fields[4]),
                ));
            } else if name == "BidiTest" {
                if let Some(v) = line.strip_prefix("@Levels:") {
                    levels = expected_numbers(v);
                    continue;
                }
                if let Some(v) = line.strip_prefix("@Reorder:") {
                    order = expected_numbers(v);
                    continue;
                }
                let (class, bits) = line.split_once(';').unwrap();
                let text: String = class.split_whitespace().map(representative).collect();
                let bits = u8::from_str_radix(bits.trim(), 16).unwrap();
                for (flag, base) in [(1, None), (2, Some(false)), (4, Some(true))] {
                    if flag & bits != 0 {
                        check(check_bidi(&text, base, &levels, &order));
                    }
                }
            } else {
                let mut text = String::new();
                let mut expected = Vec::new();
                for tok in line.split_whitespace() {
                    match tok {
                        "×" => (),
                        "÷" => expected.push(text.len()),
                        _ => text.push(scalar(tok)),
                    }
                }
                let actual: Vec<_> = if name == "GraphemeBreakTest" {
                    text.grapheme_indices(true)
                        .map(|(i, _)| i)
                        .chain([text.len()])
                        .collect()
                } else {
                    unicode_breaks(&text).into_iter().map(|(i, _)| i).collect()
                };
                check(expected == actual);
            }
        }
        println!("{name} {header} {count} checked, {failures} failed");
        assert_eq!(count, required, "incomplete corpus: {name}");
        errors += failures;
    }
    assert_eq!(errors, 0);
}
