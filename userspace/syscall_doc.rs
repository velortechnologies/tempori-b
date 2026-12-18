//! `docs/syscalls.md` and `abi/syscalls.rs` list the same (name, value) pairs.
extern crate std;
use std::{collections::BTreeMap, string::{String, ToString}, vec::Vec};

#[path = "../abi/syscalls.rs"]
mod sysno;

const DOC: &str = include_str!("../docs/syscalls.md");

fn number(text: &str) -> u64 {
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => text.parse(),
    }
    .unwrap_or_else(|_| panic!("bad selector id `{text}` in docs/syscalls.md"))
}

/// Rows of the table under the `## ` heading that contains `title`.
fn doc_rows(title: &str) -> Vec<(String, u64)> {
    let mut rows = Vec::new();
    let mut inside = false;
    for line in DOC.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            inside = heading.contains(title);
        } else if inside {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            if let [_, id, name, _] = cells[..]
                && let Some(name) = name.strip_prefix('`').and_then(|n| n.strip_suffix('`'))
                && id.starts_with(|c: char| c.is_ascii_digit())
            {
                rows.push((name.to_string(), number(id)));
            }
        }
    }
    rows
}

fn check(title: &str, registry: &[(&str, u64)]) {
    let doc = doc_rows(title);
    assert!(!doc.is_empty(), "docs/syscalls.md has no `{title}` table");
    let names: BTreeMap<_, _> = doc.iter().cloned().collect();
    assert_eq!(names.len(), doc.len(), "`{title}`: duplicate name in docs");
    let mut values: Vec<u64> = doc.iter().map(|r| r.1).collect();
    values.sort_unstable();
    values.dedup();
    assert_eq!(values.len(), doc.len(), "`{title}`: duplicate value in docs");
    let code: BTreeMap<_, _> = registry.iter().map(|&(n, v)| (n.to_string(), v)).collect();
    assert_eq!(
        names, code,
        "`{title}`: docs/syscalls.md and abi/syscalls.rs differ"
    );
}

#[test]
fn el0_table_matches_registry() {
    check("EL0 selectors", sysno::ALL);
}

#[test]
fn native_table_matches_registry() {
    check("`native`", sysno::native::ALL);
}

#[test]
fn boot_table_matches_registry() {
    check("`boot`", sysno::boot::ALL);
}

#[test]
fn boot_names_do_not_alias_the_el0_meaning() {
    // The boot table exists only for numbers that the EL0 table names differently.
    for &(name, value) in sysno::boot::ALL {
        let el0 = sysno::ALL.iter().find(|e| e.1 == value);
        assert!(el0.is_some(), "boot `{name}` ({value}) has no EL0 meaning to split from");
        assert_ne!(el0.unwrap().0, name);
    }
}
