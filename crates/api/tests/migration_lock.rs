// SPDX-License-Identifier: Apache-2.0
//! **An applied migration keeps the bytes it was applied with**, and this is the test that says so
//! before a database does.
//!
//! # What it guards
//!
//! The runner stores a checksum of each migration's whole file in `ever_now_migrations` and
//! refuses a database whose stored checksum differs from the build's (`MigrationChanged`,
//! `crates/db/src/migrate.rs`). That refusal is correct, and it arrives too late: every test in
//! this repository runs on a database it has just created, so an edited migration applies cleanly
//! there and the first database to object is a deployed one, at boot.
//!
//! A one-line comment change is enough: every check passes, and the image built from it crash-loops
//! on a deployed database with `MigrationChanged`.
//!
//! So the checksums are committed. `crates/api/migrations.lock` holds one line for every migration
//! this build applies (`schema version name checksum`, the checksum computed by the runner's own
//! function), and this test compares the build with it:
//!
//! - a line whose checksum no longer matches the file fails: the file was edited;
//! - a line with no migration behind it fails: the migration was removed, renumbered or moved;
//! - a migration with no line fails too, and says how to add it, so the lock is always complete.
//!
//! The lock only grows. The command that adds a new migration's line refuses to touch a line that
//! is already there, so "regenerate the lock" is never the way past a failure here.
//!
//! # Reworded migrations
//!
//! The runner accepts an earlier checksum for a pinned list of migrations whose comments were
//! reworded (`REWORDED` in `crates/db/src/migrate.rs`). Their lines carry that earlier checksum as
//! a fifth field, and the test requires the two to agree: a pair added to the runner alone, or
//! changed in one place, fails here.
//!
//! # The control
//!
//! A comparison that finds nothing passes on an empty lock as happily as on a correct one. So the
//! comparison function is also run against doctored inputs (an edited checksum, a removed
//! migration, a rename, a migration nobody locked) and required to object to each, and the lock is
//! required to hold at least [`MINIMUM_ENTRIES`] lines.
//!
//! # Builds that compile a plugin out
//!
//! The assistant and the two payment rails are optional features, and a build without one has no
//! migration set for it (`plugins::migration_sets`). Their lines are not "disappeared" in such a
//! build: [`compiled_out`] names exactly those three schemas, each tied to its feature, and nothing
//! else is ever skipped.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// The failure an edited, removed or renamed applied migration reports. One sentence, the same
/// every time, so it can be searched for.
const EDITED: &str = "an applied migration was edited: add a new migration instead";

/// Set to add the lines of new migrations to the lock (see [`render`] for what is written).
const WRITE: &str = "EVER_NOW_WRITE_MIGRATION_LOCK";

/// Below this, assume the lock was truncated or the parse broke rather than that migrations left.
///
/// A floor, not an equality: a new migration adds a line without touching this number, and the
/// comparison below is what notices a missing one.
const MINIMUM_ENTRIES: usize = 97;

/// One migration as the tracking table identifies it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Entry {
    schema: String,
    version: i64,
    name: String,
    checksum: String,
    /// The checksum of an earlier text the runner also accepts; only a reworded migration has one.
    earlier: Option<String>,
}

fn entry(schema: &str, version: i64, name: &str, checksum: &str) -> Entry {
    Entry {
        schema: schema.to_owned(),
        version,
        name: name.to_owned(),
        checksum: checksum.to_owned(),
        earlier: None,
    }
}

fn lock_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations.lock")
}

/// Every migration this build applies, hashed by the runner's own function, in the lock's order.
fn built() -> Vec<Entry> {
    let mut entries: Vec<Entry> = ever_now_api::plugins::migration_sets()
        .iter()
        .flat_map(|set| {
            set.migrations.iter().map(|migration| Entry {
                earlier: ever_now_db::earlier_checksum(set.schema, migration.version)
                    .map(str::to_owned),
                ..entry(
                    set.schema,
                    migration.version,
                    migration.name,
                    &ever_now_db::migration_checksum(migration.sql),
                )
            })
        })
        .collect();
    entries.sort();
    entries
}

/// The lock's lines. `#` starts a comment; anything else is four fields separated by one space, and
/// a fifth for a reworded migration.
fn parse(lock: &str) -> Vec<Entry> {
    lock.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|(index, line)| {
            let fields: Vec<&str> = line.split(' ').collect();
            let ([schema, version, name, checksum], earlier) = match fields.as_slice() {
                [schema, version, name, checksum] => ([schema, version, name, checksum], None),
                [schema, version, name, checksum, earlier] => (
                    [schema, version, name, checksum],
                    Some((*earlier).to_owned()),
                ),
                _ => panic!(
                    "migrations.lock line {}: expected `schema version name checksum [earlier]`, \
                     read `{line}`",
                    index + 1
                ),
            };
            let version: i64 = version.parse().unwrap_or_else(|_| {
                panic!(
                    "migrations.lock line {}: `{version}` is not a version",
                    index + 1
                )
            });
            Entry {
                earlier,
                ..entry(schema, version, name, checksum)
            }
        })
        .collect()
}

/// The lock file's whole text for a set of entries: the header, then one line each in order.
fn render(entries: &BTreeSet<Entry>) -> String {
    let mut text = String::from(HEADER);
    for entry in entries {
        write!(
            text,
            "{} {} {} {}",
            entry.schema, entry.version, entry.name, entry.checksum
        )
        .expect("writing to a String does not fail");
        if let Some(earlier) = &entry.earlier {
            write!(text, " {earlier}").expect("writing to a String does not fail");
        }
        text.push('\n');
    }
    text
}

const HEADER: &str = "\
# SPDX-License-Identifier: Apache-2.0
# Every migration this build applies, with the checksum the runner stores for it in
# `ever_now_migrations`. One line each: schema version name checksum [earlier].
#
# An applied migration is immutable, comments included: a database that ran it holds this
# checksum, and a build whose file differs by one byte refuses to start (`MigrationChanged`).
# So a line here never changes and never leaves. A new migration adds its line:
#
#   EVER_NOW_WRITE_MIGRATION_LOCK=1 cargo test -p ever-now-api --test migration_lock
#
# That command only adds lines. If `crates/api/tests/migration_lock.rs` fails on a line that is
# already here, restore the migration file (`git checkout <commit> -- <file>`) and put the change
# in a new migration.
#
# The fifth field is on the migrations whose comments were reworded after they were applied: the
# checksum of the earlier text, which the runner accepts for exactly this pair (`REWORDED` in
# `crates/db/src/migrate.rs`). Their statements are the same in both texts.
#
# To see whether a database will accept a build, compare what it stores with this file:
#
#   psql -At -F' ' -c \"SELECT schema_name, version, checksum FROM ever_now_migrations
#                       ORDER BY schema_name COLLATE \\\"C\\\", version\"
#   grep -v '^#' crates/api/migrations.lock | awk '{print $1, $2, $4; if ($5) print $1, $2, $5}'
#
# Every line the database prints must be in the second list. A migration with no line in the first
# list is one the build will apply.
";

/// The schemas this build has no migration set for because their feature is off. Exactly the three
/// optional sets `plugins::migration_sets` gates, each behind the feature that gates it there.
fn compiled_out() -> BTreeSet<&'static str> {
    let mut out = BTreeSet::new();
    if !cfg!(feature = "assistant") {
        out.insert("p_assistant");
    }
    if !cfg!(feature = "stripe") {
        out.insert("p_payments_stripe");
    }
    if !cfg!(feature = "ever-pay") {
        out.insert("p_payments_ever_pay");
    }
    out
}

/// What is wrong between the lock and the build, one sentence per finding; empty when they agree.
///
/// A finding about a line already in the lock starts with [`EDITED`]. A finding about a migration
/// with no line does not: that one is fixed by adding the line, the others never are.
fn problems(locked: &[Entry], built: &[Entry], compiled_out: &BTreeSet<&str>) -> Vec<String> {
    let in_build: BTreeMap<(&str, i64), &Entry> = built
        .iter()
        .map(|entry| ((entry.schema.as_str(), entry.version), entry))
        .collect();
    let in_lock: BTreeSet<(&str, i64)> = locked
        .iter()
        .map(|entry| (entry.schema.as_str(), entry.version))
        .collect();
    let mut found = Vec::new();
    for entry in locked {
        if compiled_out.contains(entry.schema.as_str()) {
            continue;
        }
        let Entry {
            schema,
            version,
            name,
            checksum,
            earlier,
        } = entry;
        match in_build.get(&(schema.as_str(), *version)) {
            None => found.push(format!(
                "{EDITED} ({schema} {version} {name} is in the lock and not in this build: it was \
                 removed, renumbered or moved to another schema)"
            )),
            Some(now) if now.checksum != *checksum => found.push(format!(
                "{EDITED} ({schema} {version} {name}: applied with checksum {checksum}, the file \
                 now hashes to {}; a changed comment counts)",
                now.checksum
            )),
            Some(now) if now.name != *name => found.push(format!(
                "{EDITED} ({schema} {version}: applied as `{name}`, now named `{}`)",
                now.name
            )),
            Some(now) if now.earlier != *earlier => found.push(format!(
                "{EDITED} ({schema} {version} {name}: the lock says its earlier checksum is \
                 {earlier:?} and the runner accepts {:?})",
                now.earlier
            )),
            Some(_) => {}
        }
    }
    for entry in built {
        if !in_lock.contains(&(entry.schema.as_str(), entry.version)) {
            found.push(format!(
                "{} {} {} is not in crates/api/migrations.lock: add its line with \
                 `{WRITE}=1 cargo test -p ever-now-api --test migration_lock` and commit the file",
                entry.schema, entry.version, entry.name
            ));
        }
    }
    found
}

#[test]
fn every_migration_has_the_checksum_it_was_applied_with() {
    let path = lock_path();
    let read =
        || parse(&std::fs::read_to_string(&path).expect("crates/api/migrations.lock exists"));
    let built = built();
    let out = compiled_out();

    if std::env::var_os(WRITE).is_some() {
        let locked = read();
        // The lock only grows: with a line that no longer matches, nothing is written at all.
        let refused: Vec<String> = problems(&locked, &built, &out)
            .into_iter()
            .filter(|problem| problem.starts_with(EDITED))
            .collect();
        assert!(
            refused.is_empty(),
            "the lock was not rewritten, because a line already in it no longer matches:\n{}",
            refused.join("\n")
        );
        let mut all: BTreeSet<Entry> = locked.into_iter().collect();
        all.extend(built.iter().cloned());
        std::fs::write(&path, render(&all)).expect("the lock is writable");
    }

    let locked = read();
    assert!(
        locked.len() >= MINIMUM_ENTRIES,
        "crates/api/migrations.lock holds {} line(s), fewer than the {MINIMUM_ENTRIES} \
         it must hold: lines were removed, or the parse broke",
        locked.len()
    );
    // In order and without repeats, so two branches that each add a line merge without rewriting
    // each other's, and so the file diffs line for line against what a database prints.
    assert!(
        locked.windows(2).all(|pair| {
            (pair[0].schema.as_str(), pair[0].version) < (pair[1].schema.as_str(), pair[1].version)
        }),
        "crates/api/migrations.lock is not in (schema, version) order, or repeats a line"
    );
    // Four migrations of three sets, reworded ones among them, so the lock is known to cover the
    // case it exists for and not only whatever the parse happened to return.
    for (schema, version, name) in [
        ("core", 20_260_830_230_000_i64, "core_identity"),
        ("core", 20_260_903_100_000, "staff_scopes_and_2fa"),
        ("p_profiles", 20_260_831_000_000, "profiles_schema"),
        ("p_webhooks", 20_261_025_130_000, "workspace_endpoints"),
    ] {
        assert!(
            locked.iter().any(|entry| entry.schema == schema
                && entry.version == version
                && entry.name == name),
            "{schema} {version} {name} is not in the lock"
        );
    }
    let found = problems(&locked, &built, &out);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The control: the comparison objects to each way an applied migration can stop being what a
/// database ran, and to a migration nobody locked — and to nothing else.
#[test]
fn the_comparison_objects_to_every_kind_of_edit() {
    let locked = vec![
        entry("core", 1, "first", "aaaaaaaaaaaaaaaa"),
        entry("core", 2, "second", "bbbbbbbbbbbbbbbb"),
        entry("p_assistant", 1, "assistant", "cccccccccccccccc"),
    ];
    let none = BTreeSet::new();

    // Level: nothing to say, which is the only state that passes.
    assert!(problems(&locked, &locked, &none).is_empty());

    // One byte of a comment: a different checksum under the same version and name.
    let mut edited = locked.clone();
    edited[0].checksum = "dddddddddddddddd".to_owned();
    let found = problems(&locked, &edited, &none);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with(EDITED), "{found:?}");
    assert!(found[0].contains("core 1 first"), "{found:?}");

    // Removed (or renumbered: the old version is gone and a new one has no line).
    let removed = vec![locked[0].clone(), locked[2].clone()];
    let found = problems(&locked, &removed, &none);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with(EDITED) && found[0].contains("core 2 second"));

    let mut renumbered = locked.clone();
    renumbered[1].version = 3;
    let found = problems(&locked, &renumbered, &none);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].starts_with(EDITED));
    assert!(!found[1].starts_with(EDITED) && found[1].contains(WRITE));

    // Renamed: the tracking table keeps the name the migration was applied under.
    let mut renamed = locked.clone();
    renamed[1].name = "zweite".to_owned();
    let found = problems(&locked, &renamed, &none);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with(EDITED) && found[0].contains("now named `zweite`"));

    // An earlier checksum the runner accepts and the lock does not name, and the reverse.
    let mut pinned = locked.clone();
    pinned[0].earlier = Some("ffffffffffffffff".to_owned());
    for (lock, build) in [(&locked, &pinned), (&pinned, &locked)] {
        let found = problems(lock, build, &none);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with(EDITED) && found[0].contains("ffffffffffffffff"));
    }
    assert!(problems(&pinned, &pinned, &none).is_empty());

    // A new migration: not an edit, and the message is the command that adds its line.
    let mut grown = locked.clone();
    grown.push(entry("core", 3, "third", "eeeeeeeeeeeeeeee"));
    let found = problems(&locked, &grown, &none);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(!found[0].starts_with(EDITED) && found[0].contains(WRITE));

    // A build without the assistant has no `p_assistant` set: its line is skipped there, and
    // only there. The same build with nothing declared compiled out reports the line missing.
    let without: Vec<Entry> = locked[..2].to_vec();
    assert!(problems(&locked, &without, &BTreeSet::from(["p_assistant"])).is_empty());
    assert_eq!(problems(&locked, &without, &none).len(), 1);
    // And a compiled-out schema excuses nothing in the schemas that are built.
    assert_eq!(
        problems(&locked, &edited[..2], &BTreeSet::from(["p_assistant"])).len(),
        1
    );
}

/// What is written is what is read back, in order, so the write command and the check agree on the
/// file's format.
#[test]
fn the_lock_text_round_trips() {
    let entries: BTreeSet<Entry> = [
        entry("p_b", 2, "two", "0000000000000002"),
        entry("core", 10, "ten", "000000000000000a"),
        Entry {
            earlier: Some("0000000000000001".to_owned()),
            ..entry("core", 9, "nine", "0000000000000009")
        },
    ]
    .into_iter()
    .collect();
    let text = render(&entries);
    assert!(text.starts_with("# SPDX-License-Identifier: Apache-2.0\n"));
    assert_eq!(parse(&text), entries.into_iter().collect::<Vec<_>>());
    assert!(text.contains("core 9 nine 0000000000000009 0000000000000001\n"));
    assert!(text.ends_with("p_b 2 two 0000000000000002\n"));
}
