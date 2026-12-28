// SPDX-License-Identifier: Apache-2.0
//! `ever-now-realtime` — the hub, the dispatcher, coalescing, and the delivery protocol.
//!
//! **Every page in Ever Now is live (ruling D64, a hard requirement).** There are no static pages: a
//! frozen counter on a product whose premise is a live auction is not a fast page, it is a wrong
//! one, and the absence of live update anywhere is a defect.
//!
//! **The stream, however, is still never a dependency** — and under D64 that half carries more
//! weight, not less. Every page renders fully without it; a live value that cannot be refreshed
//! degrades to an honest "as of" label and **never to a stale number presented as current**; and no
//! money action rides the stream — bids, captures and refunds are ordinary idempotent HTTPS
//! requests.
//!
//! The chain is deliberately one-directional:
//!
//! ```text
//! action → Postgres transaction (domain change + outbox row) → commit
//!                                        ↓
//!        a dispatcher (any process) marks committed rows and announces their ids
//!                                        ↓
//!     every process's relay hears the ids, fetches the rows, publishes into its own hub
//!                                        ↓
//!                                hub fans out to SSE
//! ```
//!
//! Nothing publishes directly into the hub except the relay, which is what makes "an event on the
//! wire already happened" a structural property rather than a convention. A process that cannot
//! vouch for having heard every announcement tells its subscribers to resynchronise.
//!
//! **That same chokepoint is where the events stop naming people.** The outbox row holds the whole
//! committed fact, because the notification fan-out reads the table and has to know whom to mail;
//! what crosses into the hub is a [`PublicProjection`] of it, because `/rt/sse` takes no credential
//! and a stranger on a seller's topic must not harvest account identifiers (D74 §2.14). One
//! consumer on each side of the crossing, and the crossing does the redacting.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod coalesce;
pub mod dispatcher;
pub mod hub;
pub mod public;
pub mod relay;

pub use coalesce::{CoalescePolicy, CoalesceReport, coalesce, coalesce_events, coalesce_reporting};
pub use dispatcher::{BATCH_SIZE, Dispatcher, PassReport};
pub use hub::{CHANNEL_CAPACITY, Delivery, Hub, Subscriber};
pub use public::{PublicEvent, PublicProjection};
pub use relay::{RECENT_IDS, Relay, RelayReport};
