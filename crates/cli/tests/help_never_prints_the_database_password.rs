// SPDX-License-Identifier: Apache-2.0
//! `--help` must name `DATABASE_URL` and must never print what it is set to.
//!
//! # The defect this exists to prevent coming back
//!
//! `clap` renders an `env` argument as `[env: NAME=<the current value>]`. `ever-now-admin` takes its
//! connection string that way, so on any deployment — where `DATABASE_URL` is always set — plain
//!
//! ```text
//! kubectl exec -n <namespace> <pod> -- ever-now-admin --help
//! ```
//!
//! printed the **production** Postgres connection string, password included, as ordinary help
//! text, and running exactly that command against a deployed API pod would print it.
//!
//! Nothing was compromised by the argument existing; the leak is that `--help` is the one command
//! nobody expects to hand them a secret, and its output goes wherever output goes — a scrollback,
//! a CI log, an error report, a pasted transcript.
//!
//! # Why this is a subprocess test
//!
//! The crate is `forbid(unsafe_code)` and `std::env::set_var` is unsafe in edition 2024, so the
//! environment cannot be mutated in-process. That constraint pushed this test somewhere better: it
//! runs the real binary the way an operator does, with the variable set on the child, and reads
//! what actually reaches stdout. It asserts the OUTCOME a reader of `--help` sees rather than the
//! attribute that produces it, so the test survives the attribute being refactored.
//!
//! # The control
//!
//! "A secret is absent from this output" passes trivially for all the wrong reasons — the argument
//! deleted, the binary failing to start, `--help` printing nothing. So the second assertion
//! requires `DATABASE_URL` still be NAMED in the help, which is the half an operator needs and the
//! half that is safe to print, and the third requires the process to have actually succeeded.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use std::process::Command;

/// A value shaped like the real thing, so a partial redaction cannot pass.
const SECRET: &str = "a-password-that-must-never-be-printed";

#[test]
fn help_names_the_database_variable_and_never_its_value() {
    let url = format!("postgres://ever_now_prod:{SECRET}@pg-rw.databases.svc:5432/ever_now_prod");
    let output = Command::new(env!("CARGO_BIN_EXE_ever-now-admin"))
        .env("DATABASE_URL", &url)
        .arg("--help")
        .output()
        .expect("the ever-now-admin binary should run");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    // The control that the run happened at all. Without it, a binary that failed to start would
    // satisfy every absence assertion below.
    assert!(
        output.status.success(),
        "`--help` did not exit successfully, so the assertions below would pass vacuously.\n\
         stdout:\n{stdout}\nstderr:\n{stderr}"
    );

    // The defect itself — checked on BOTH streams, because a secret printed to stderr is no less
    // printed for having taken the other pipe.
    assert!(
        !stdout.contains(SECRET) && !stderr.contains(SECRET),
        "`--help` printed the value of DATABASE_URL. On a real deployment that value is the \
         production database password."
    );

    // The control that makes the assertion above mean something: the ENV ANNOTATION must survive,
    // not merely the string `DATABASE_URL` — which the `--database-url <DATABASE_URL>` value
    // placeholder satisfies on its own, and would therefore keep this control green even if the
    // `env` binding were dropped altogether and the variable stopped being read at all.
    assert!(
        stdout.contains("[env: DATABASE_URL]"),
        "`--help` no longer shows `[env: DATABASE_URL]`, so an operator cannot learn which \
         variable to set — and the absence assertion above would now pass for the wrong reason.\n\
         stdout:\n{stdout}"
    );
}
