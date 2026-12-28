// SPDX-License-Identifier: Apache-2.0
//! `import-roster --staff-approve` and `--approved-by` go together, at the command line itself.
//!
//! Staff approval publishes content the screen did not clear, on one person's say-so. The run
//! stores who said so, and why, as the reason of every decision it makes (spec 045 FR-018) — so a
//! run that could approve without naming anybody would write decisions nobody can be asked about.
//! The pairing is refused by the argument parser, before the roster is read and before a database
//! is asked for anything, which is why this test needs neither.
//!
//! The control is the same command with both flags: it gets past the parser and fails later, on
//! the file it was pointed at — so the refusals above are about the flags and not about a command
//! that refuses everything.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use std::process::{Command, Output};

fn import_roster(flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ever-now-admin"))
        // Never reached by the refusals; unreachable on purpose for the control.
        .env("DATABASE_URL", "postgres://nobody@127.0.0.1:1/none")
        .args([
            "import-roster",
            "--file",
            "there-is-no-such-roster.json",
            "--owner-email",
            "owner@example.test",
        ])
        .args(flags)
        .output()
        .expect("the command runs")
}

#[test]
fn staff_approval_and_its_note_are_refused_without_each_other() {
    for (flags, missing) in [
        (&["--staff-approve"][..], "--approved-by"),
        (
            &["--approved-by", "A. Reviewer: read it"][..],
            "--staff-approve",
        ),
    ] {
        let refused = import_roster(flags);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert_eq!(refused.status.code(), Some(2), "{flags:?}: {stderr}");
        assert!(
            stderr.contains(missing),
            "{flags:?} must name the flag it needs: {stderr}"
        );
        assert!(
            !stderr.contains("there-is-no-such-roster.json"),
            "refused by the parser, before the roster was looked for: {stderr}"
        );
        assert!(refused.stdout.is_empty());
    }

    // The control: both together are accepted by the parser, and the run gets as far as the file.
    let accepted = import_roster(&["--staff-approve", "--approved-by", "A. Reviewer: read it"]);
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&accepted.stdout),
        String::from_utf8_lossy(&accepted.stderr)
    );
    assert!(
        said.contains("there-is-no-such-roster.json"),
        "with both flags the command reaches the roster: {said}"
    );
}
