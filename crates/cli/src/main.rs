// SPDX-License-Identifier: Apache-2.0
//! `ever-now-admin` — operational commands.
//!
//! Everything here is something an operator or a test harness needs to do to a running system:
//! apply migrations, build the performance corpus, check health, inspect the plugin set. It shares
//! the same crates the server uses, so a command can never drift from what the server does.

#![allow(
    clippy::print_stdout,
    reason = "a CLI's output IS its interface; tracing would hide it from the operator"
)]

use clap::{Parser, Subcommand};
use ever_now_admin::seed_market;
use ever_now_db::{SeedPlan, apply, connect, core_migration_set, seed};

#[derive(Parser)]
#[command(
    name = "ever-now-admin",
    version,
    about = "Ever Now operational commands"
)]
struct Cli {
    /// Postgres connection string.
    // Deliberately NOT a doc comment: on a clap field, `///` becomes the long help an operator
    // reads, and this is rationale for whoever edits the line. `hide_env_values` is load-bearing,
    // not tidiness — clap renders an `env` argument with its CURRENT VALUE inline, so on a
    // deployment (where DATABASE_URL is always set) plain `ever-now-admin --help` printed the
    // production connection string, password included, to stdout. That is one `kubectl exec …
    // --help` away from a credential in a scrollback, a CI log, an error report or a pasted
    // transcript, and `--help` is the one command nobody expects to be handed a secret by.
    //
    // The flag keeps `[env: DATABASE_URL]` in the help — an operator still learns which variable
    // to set — and drops only the value, which is the half they already have and the half that
    // must not travel. Held by `tests/help_never_prints_the_database_password.rs`.
    #[arg(long, env = "DATABASE_URL", hide_env_values = true, global = true)]
    database_url: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Apply the core migrations only.
    ///
    /// Each enabled plugin's own migrations are applied by the API when it boots, before it binds
    /// its listener; this command does not touch them.
    Migrate,

    /// Build the performance corpus.
    ///
    /// The corpus every performance and E2E measurement runs against. A measurement taken against
    /// an empty database is not a measurement.
    Seed {
        /// Profiles to create.
        #[arg(long, default_value_t = 100_000)]
        profiles: usize,
        /// Tags to create.
        #[arg(long, default_value_t = 5_000)]
        tags: usize,
        /// Rank claims to create.
        #[arg(long, default_value_t = 250_000)]
        claims: usize,
        /// Bids to create.
        #[arg(long, default_value_t = 500_000)]
        bids: usize,
        /// PRNG seed. The same seed always produces the same corpus.
        #[arg(long, default_value_t = 42)]
        rng_seed: u64,
        /// Add to the existing corpus instead of replacing it.
        ///
        /// Off by default, deliberately: claims and bids have no natural key, so appending on
        /// every run gives the corpus an unknowable size and makes every measurement taken
        /// against it meaningless.
        #[arg(long)]
        append: bool,
    },

    /// Build the REAL-entity market corpus: listings, rounds, bids, slots, rank claims — and
    /// the ledger entries behind every cent, on the same hash chain the live flow writes.
    ///
    /// Additive and idempotent: identities are derived from the seed, so a rerun completes a
    /// partial corpus instead of duplicating it, and nothing already present is touched.
    SeedMarket {
        /// Sellers to list.
        #[arg(long, default_value_t = 100_000)]
        sellers: usize,
        /// Distinct tags for rank claims.
        #[arg(long, default_value_t = 2_000)]
        tags: usize,
        /// Historical sold slots.
        #[arg(long, default_value_t = 150_000)]
        sold_slots: usize,
        /// Rank claims.
        #[arg(long, default_value_t = 250_000)]
        claims: usize,
        /// Auctions open right now (live holds + scheduled close jobs).
        #[arg(long, default_value_t = 2_000)]
        open_auctions: usize,
        /// Days of history.
        #[arg(long, default_value_t = 60)]
        days: i64,
        /// PRNG seed. The same seed always produces the same corpus.
        #[arg(long, default_value_t = 42)]
        rng_seed: u64,
    },

    /// Build a small, browsable DEMO market on a NON-PRODUCTION environment.
    ///
    /// The same seeder as `seed-market`, asked for a different shape: two dozen sellers with
    /// names, taglines, bios, typed links and an intake block, spread across D100's thirty starter
    /// tags, with sold history, live auctions and a board for every day up to and including today.
    ///
    /// Rerun it daily. Boards roll at midnight UTC and `/v1/tags` lists tags with a claim TODAY,
    /// so a market seeded on Tuesday reads as dead on Wednesday. Every identity is derived from
    /// the day rather than the clock, so a rerun inside the same UTC day writes nothing at all.
    ///
    /// 🛑 Refuses a production database, and refuses any database whose name does not match
    /// `--confirm-database`. Under D61 Ever Now may seed tags and boards anywhere; seeded SELLERS are
    /// a development fixture and belong nowhere a buyer can reach.
    SeedDemo {
        /// The name of the database you believe you are seeding, checked against
        /// `current_database()` before anything is written.
        #[arg(long)]
        confirm_database: String,
        /// Sellers, humans and agents together.
        #[arg(long, default_value_t = 24)]
        sellers: usize,
        /// One in every N sellers is an AI agent (D54's second kind).
        #[arg(long, default_value_t = 3)]
        agent_every: u64,
        /// Days of board history, ending today.
        #[arg(long, default_value_t = 14)]
        days: i64,
        /// The most sales any one seller has made.
        #[arg(long, default_value_t = 5)]
        sales_per_seller: u64,
        /// Auctions standing open right now.
        #[arg(long, default_value_t = 6)]
        open_auctions: usize,
        /// PRNG seed. The same seed always produces the same market, names included.
        #[arg(long, default_value_t = 7)]
        rng_seed: u64,
    },

    /// Verify the database is reachable and migrated.
    Healthcheck,

    /// Print the plugin set this build contains: ids, versions, capabilities, activation order.
    Plugins,

    /// Walk the whole ledger, recomputing every hash and re-checking every entry balances.
    ///
    /// The triggers prevent alteration through the application; this detects alteration around it.
    /// Intended to run nightly, and on demand whenever anyone asks whether the books are intact.
    VerifyLedger,

    /// List the PARKED jobs — the ones the worker says require operator attention.
    ///
    /// The worker warns `persistent PARKED jobs require operator attention` at boot and whenever
    /// the count moves, which is what makes a terminal non-success observable rather than silent.
    /// Without it there is **nothing to attend with**: no other command, no route, and the API
    /// image carries no `psql`, so a deployment reporting a count could not show what the jobs
    /// are.
    ///
    /// Read-only. It prints; it never releases, retries or deletes a job. Reviving one is a
    /// decision about money and belongs to whoever reads this, not to the tool that lists them.
    ParkedJobs {
        /// How many to print, oldest first.
        #[arg(long, default_value_t = 50)]
        limit: i64,
    },

    /// Resolve a PARKED sale capture to the payment provider's answer (spec 033). A parked
    /// capture's outcome was lost; once a person has asked the provider, this
    /// records the answer exactly as the dispatcher would have: `--succeeded` records the handle
    /// and wakes the block's jobs, so its end, release and payout follow; `--declined` reverses the
    /// capture's optimistic ledger entries and voids and cancels the block. Editing the rail call
    /// row by hand does neither. One of the two flags, never both.
    ///
    /// It prints the sale first — slot, buyer, seller, amount, gate, any refund stopped behind the
    /// capture, and what a decline could not repair — and writes nothing until `--confirm` repeats
    /// that sale's slot id: a mistyped movement key must not reverse another
    /// buyer's capture.
    ReconcileCapture {
        /// The capture's movement key, as `parked-jobs` prints it.
        movement_key: String,
        /// The provider took the money: its reference for the charge (`pi_…` or `ch_…` on Stripe).
        #[arg(long, conflicts_with = "declined")]
        succeeded: Option<String>,
        /// The provider refused it: why, as the provider put it.
        #[arg(long)]
        declined: Option<String>,
        /// The slot id this command printed for the movement: nothing is written without it.
        #[arg(long)]
        confirm: Option<String>,
        /// Record a decline that cannot repair everything (it says what is left) — never silently.
        #[arg(long)]
        force_partial: bool,
    },

    /// List a provider's roster as staff: the workspace, its seller accounts, their cards,
    /// fixed-price listings and pictures (spec 045).
    ///
    /// Run it in the API pod, so the moderation screen and the object store are the API's own:
    /// `kubectl exec -i -n <namespace> deploy/ever-now-api -- ever-now-admin import-roster --file -
    /// --owner-email <owner> --dry-run < deploy/rosters/example.json`.
    ///
    /// Idempotent: every step compares what is stored with what the roster says and writes only a
    /// difference, so a second run of the same file changes nothing. `--dry-run` prints the same
    /// comparison and writes nothing. It never accepts the seller terms for the owner and never
    /// attaches a payee: both stay the owner's own acts, in the console.
    ///
    /// Until the owner has accepted the seller terms every listing is PAUSED, whatever the flags
    /// say: listed with its card and its price, taking no sale. A listing the import creates is
    /// created paused after that too; selling starts only with `--resume`. The report prints
    /// `paused` or `selling` for each seller.
    ///
    /// Exits 0 when the roster is fully listed; 1 when a seller has a skipped or failed step, a
    /// line waiting for staff or a line staff rejected (each is printed); 2 when the run was
    /// refused and nothing was written.
    ImportRoster {
        /// The roster file, or `-` to read it from standard input.
        #[arg(long)]
        file: String,
        /// The e-mail of the person who owns the workspace. Found, or created as a first magic
        /// link would create it; they take the workspace over when they first sign in.
        #[arg(long)]
        owner_email: String,
        /// Compare and report; write nothing.
        #[arg(long)]
        dry_run: bool,
        /// A host pictures may be fetched from; repeat for more. Default: ever.tech and its CMS.
        #[arg(long = "avatar-host")]
        avatar_hosts: Vec<String>,
        /// Pause every listing the roster names: the sellers stay public with their cards and
        /// prices, and take no new sale. Without this flag or `--resume`, a pause is left as it
        /// is. Before the owner has accepted the seller terms every listing is paused anyway.
        #[arg(long, conflicts_with = "resume")]
        paused: bool,
        /// Put the roster's listings on sale. Refused, with nothing written, until the owner has
        /// accepted the seller terms, and in a process with no payment rail. An account with no
        /// payee routed, or a deactivated one, is skipped and stays paused.
        #[arg(long)]
        resume: bool,
        /// Approve, as staff, the lines of THIS roster that nobody has judged: a name, a card's
        /// text, a link or a team member that the moderation screen could not answer for, or held
        /// without naming a category. Through the staff console's own decision, for a roster staff
        /// have read. It never approves a line the screen judged or a person rejected, a held line
        /// whose words are not the roster's, or anything of a seller the run refuses to write.
        /// Needs `--approved-by`.
        #[arg(long, requires = "approved_by")]
        staff_approve: bool,
        /// Who approved the roster and why, stored as the reason of each decision the run makes
        /// and readable by the provider on its audit log: a name and a reason, no e-mail address.
        /// `--approved-by "A. Reviewer: Northwind Studio roster, read 2026-12-08"`.
        #[arg(long, requires = "staff_approve", value_name = "WHO AND WHY")]
        approved_by: Option<String>,
    },

    /// Give a seller a new handle, and retire the old one (D88), in one transaction.
    ///
    /// For a seller with no history: the account, its card, links, click counts and team
    /// memberships, its listing, its Gauzy worker mappings and the workspace's record of it move
    /// to the new name; the old name then answers 410 and can never be claimed again. The new name
    /// goes through moderation as a claim's would. Refused for a new name that is not claimable,
    /// held, retired, a look-alike, left behind anywhere, or not passed by moderation; for a
    /// seller with any history (round, bid, slot, hold, feedback, rank, checkout, Gauzy record,
    /// appeal, ledger account), anything waiting for staff, or a listing on sale (pause it
    /// first); and for a workspace's page account. A second run of a rename already made says so
    /// and writes nothing.
    ///
    /// When the screen cannot answer (a gateway that is down or refuses the call holds every name),
    /// `--staff-approve --approved-by "<who and why>"` approves that hold as staff, as the roster
    /// import's flag does, in the rename's own transaction; never a name the screen judged or a
    /// person rejected.
    ///
    /// Run it in the API pod, so the database and the moderation screen are the API's own:
    /// `kubectl exec -n <namespace> deploy/ever-now-api -- ever-now-admin rename-seller
    /// --from <old> --to <new> --reason "<why>" --operator "<who>" --dry-run`. A dry run asks the
    /// moderation model too: a real, paid call.
    ///
    /// Exits 0 when renamed (or already renamed), 2 when refused.
    RenameSeller {
        /// The handle the seller holds now.
        #[arg(long)]
        from: String,
        /// The handle the seller is to hold.
        #[arg(long)]
        to: String,
        /// Why. Stored as the old name's retirement note (private) and on the workspace's audit
        /// log, which the workspace's owner and admins can read: no e-mail address, nothing they
        /// should not see.
        #[arg(long, value_name = "WHY")]
        reason: String,
        /// Who ran it, a name or role, stored beside the reason on the same two records.
        #[arg(long, value_name = "WHO")]
        operator: Option<String>,
        /// Approve, as staff, the new name's handle review when the moderation screen could not
        /// answer for it (or held it without naming a category): through the staff console's own
        /// decision, as `import-roster --staff-approve` does, recorded with this command as the
        /// decider and `--approved-by` as the reason, in the rename's own transaction. A hold left
        /// by an earlier run is asked of the screen again first. It never approves a name the
        /// screen judged, a person rejected, or somebody else's claim. Needs `--approved-by`.
        #[arg(long, requires = "approved_by")]
        staff_approve: bool,
        /// Who approves the name and why, stored as the review's reason and on the workspace's
        /// audit log, which its owner and admins can read: a name and a reason, no e-mail
        /// address. `--approved-by "A. Reviewer: the seller asked for their own name"`.
        #[arg(long, requires = "staff_approve", value_name = "WHO AND WHY")]
        approved_by: Option<String>,
        /// Run the same statements, the moderation screen (a real, paid call to the model) and any
        /// staff approval included, and roll them back: the counts are the real ones.
        #[arg(long)]
        dry_run: bool,
    },

    /// Take one of a workspace's sellers off every public surface, as staff.
    ///
    /// What the workspace's owner does in the console with "deactivate", for a workspace nobody has
    /// taken over yet: the profile, market, search, sitemap, provider page and picture stop showing
    /// the seller, and the listing is paused. Nothing is deleted, and sales already made stand. A
    /// roster import never removes a seller that has left its file; this is how one is taken off.
    ///
    /// Run it in the API pod: `kubectl exec -n <namespace> deploy/ever-now-api -- ever-now-admin
    /// deactivate-seller --handle <handle> --reason "<why>" --operator "<who>" --dry-run`.
    ///
    /// Exits 0 when the seller is off the market (or already was), 2 when refused.
    DeactivateSeller {
        /// The seller's handle.
        #[arg(long)]
        handle: String,
        /// Why. Stored on the workspace's audit log, which its owner and admins can read: no e-mail
        /// address, nothing they should not see.
        #[arg(long, value_name = "WHY")]
        reason: String,
        /// Who ran it, a name or role, stored beside the reason.
        #[arg(long, value_name = "WHO")]
        operator: Option<String>,
        /// Put a deactivated seller back on the public surfaces. The listing stays paused.
        #[arg(long)]
        reactivate: bool,
        /// Run the same statements and roll them back.
        #[arg(long)]
        dry_run: bool,
    },

    /// Staff acts for a TEST environment that has no owner to do them (dev, stage).
    ///
    /// 🛑 Every one of them refuses a production database, and any database whose name does not
    /// match `--confirm-database`, before it reads or writes anything else: the same guard, with
    /// the same words, as `seed-demo`. On production these acts are the workspace owner's.
    Staging {
        #[command(subcommand)]
        act: StagingAct,
    },

    /// After a model-gateway change is deployed: prove the screen still answers, and that a forced
    /// failure still logs under `ever_now.moderation`, where the D85 alert listens (spec 021 FR124).
    ///
    /// Run it in the API pod of each environment once it serves the merged image:
    /// `kubectl exec -n <namespace> deploy/ever-now-api -- ever-now-admin moderation-smoke`.
    ///
    /// Makes ONE real screening call on this process's `OPENROUTER_API_KEY`, and one call with a key
    /// that is not a credential, which the upstream refuses. Needs no database and writes nothing.
    /// Exits 1, with every reason printed, unless both halves are proven.
    ModerationSmoke,
}

#[derive(Subcommand)]
enum StagingAct {
    /// Mint ONE workspace credential, as staff, for an integration under test.
    ///
    /// `kubectl exec -n <namespace> deploy/ever-now-api -- ever-now-admin staging mint-credential
    /// --confirm-database ever_now_dev --workspace northwind-studio --name ever-ops --scopes
    /// webhooks.write,events.read,payouts.read`.
    ///
    /// The token is the ONLY line on stdout; everything an operator reads goes to stderr. It is
    /// shown once and stored nowhere. A second run under a live name is refused until `--rotate`.
    MintCredential {
        /// The name of the database you believe this is, checked against `current_database()`
        /// before anything is read or written.
        #[arg(long)]
        confirm_database: String,
        /// The workspace: the id `import-roster` prints, or a handle it holds (a seller's, or its
        /// page's).
        #[arg(long)]
        workspace: String,
        /// The credential's name in the workspace's list.
        #[arg(long)]
        name: String,
        /// Its scopes, comma-separated: `webhooks.write,events.read,payouts.read`.
        #[arg(long, value_delimiter = ',', required = true)]
        scopes: Vec<String>,
        /// Revoke the live credential of the same name and mint a new one, in one transaction.
        #[arg(long)]
        rotate: bool,
    },

    /// Take a provisioned workspace over, as staff, so that its sellers can be bought from.
    ///
    /// What its owner would do in the console: the seller terms and the owner's membership are
    /// recorded as accepted; the workspace's own payee is onboarded on this environment's payment
    /// rail and granted to the workspace; every seller account is routed to it; and every paused
    /// listing of an active account is put on sale. Each step is audited as staff, and a second
    /// run changes nothing.
    ///
    /// On Stripe in test mode the payee is a test connected account. The command prints the link
    /// to its hosted onboarding and says whether it can receive yet: buying works either way, and
    /// the sellers' share stays owed until that onboarding is finished with Stripe's test data. On
    /// Ever Pay (a direct pipe: a sale is charged on the payee's own account) a payee that cannot
    /// receive yet refuses every sale's capture until its onboarding is finished, and it says so.
    ///
    /// Run it in the API pod, so the rail is the API's own: `kubectl exec -n <namespace>
    /// deploy/ever-now-api -- ever-now-admin staging take-over --confirm-database ever_now_dev
    /// --workspace northwind-studio --dry-run`.
    ///
    /// Exits 0 when the take-over is done (or, with `--dry-run`, described); 2 when it was
    /// refused and nothing was written to the database (a rail that created the payee's account
    /// before it refused names that account); 1 when the database or the rail failed, or the
    /// rail's answer could not be read, and then its transaction did not commit.
    TakeOver {
        /// The name of the database you believe this is, checked against `current_database()`
        /// before anything is read or written.
        #[arg(long)]
        confirm_database: String,
        /// The workspace: the id `import-roster` prints, or a handle it holds (a seller's, or its
        /// page's).
        #[arg(long)]
        workspace: String,
        /// The payee's country, ISO-3166 alpha-2: what the owner would pick in the console.
        #[arg(long, default_value = "US")]
        country: String,
        /// Stop after the routes: leave every listing's pause as it is.
        #[arg(long)]
        no_resume: bool,
        /// Compare and report. Writes nothing and creates nothing at the rail; it READS the rail
        /// and prints whether its key is a test key the rail accepts and whether it can onboard
        /// a payee (`yes`, `NO`, or `NOT PROVEN` with the reason).
        #[arg(long)]
        dry_run: bool,
    },
}

#[tokio::main]
#[expect(
    clippy::too_many_lines,
    reason = "a dispatch table over subcommands; each arm is one short paragraph"
)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    // `plugins` needs no database, so it must not demand one — an operator inspecting a build
    // should not have to stand up Postgres to ask what is in it.
    if let Command::Plugins = cli.command {
        return print_plugins();
    }
    // Nor does the smoke: it screens and reads its own log lines, and the API pod it runs in
    // should not need a reachable database to say whether moderation works.
    if let Command::ModerationSmoke = cli.command {
        return moderation_smoke().await;
    }

    let url = cli
        .database_url
        .ok_or("no database: pass --database-url or set DATABASE_URL")?;

    match cli.command {
        Command::Migrate => {
            let pool = connect(&url, 4).await?;
            let report = apply(&pool, &core_migration_set()).await?;
            println!(
                "core: {} applied, {} already present",
                report.applied.len(),
                report.skipped.len()
            );
            for version in &report.applied {
                println!("  + {version}");
            }
        }

        Command::Seed {
            profiles,
            tags,
            claims,
            bids,
            rng_seed,
            append,
        } => {
            let pool = connect(&url, 8).await?;
            // Seeding into an unmigrated database fails deep inside an insert with an unhelpful
            // message, so migrate first rather than assuming.
            apply(&pool, &core_migration_set()).await?;

            let plan = SeedPlan {
                profiles,
                tags,
                claims,
                bids,
                rng_seed,
                reset: !append,
            };
            let started = std::time::Instant::now();
            let report = seed(&pool, plan).await?;
            // The corpus TOTAL, not what this run inserted: a measurement must name the corpus it
            // ran against, and "inserted 250k" says nothing about a table that already held more.
            println!(
                "seeded in {:?}; corpus now holds: {} tags, {} profiles, {} claims, {} bids (rng seed {rng_seed})",
                started.elapsed(),
                report.tags,
                report.profiles,
                report.claims,
                report.bids
            );
        }

        Command::SeedMarket {
            sellers,
            tags,
            sold_slots,
            claims,
            open_auctions,
            days,
            rng_seed,
        } => {
            let pool = connect(&url, 8).await?;
            // The market corpus writes plugin tables, so every plugin's set must be applied —
            // the same ordered runner the API boots with (D70), not just core.
            for set in ever_now_api::plugins::migration_sets() {
                apply(&pool, &set).await?;
            }
            let plan = seed_market::MarketPlan {
                sellers,
                tags,
                sold_slots,
                claims,
                open_auctions,
                days,
                rng_seed,
                // Never exposed as a flag: an operator has no reason to build a corpus whose
                // auctions cannot close, and the one caller that does is the regression control.
                record_rail_calls: true,
            };
            let report = seed_market::seed_market(&pool, plan).await?;
            println!(
                "market corpus now holds: {} listings, {} rounds, {} bids, {} slots, {} claims \
                 over {} board tenures, {} ledger entries ({} posted, {} skipped as already \
                 present; rng seed {rng_seed})",
                report.listings,
                report.rounds,
                report.bids,
                report.slots,
                report.claims,
                report.tenures,
                report.ledger_entries,
                report.posted,
                report.skipped
            );
        }

        Command::SeedDemo {
            confirm_database,
            sellers,
            agent_every,
            days,
            sales_per_seller,
            open_auctions,
            rng_seed,
        } => {
            let pool = connect(&url, 4).await?;
            // Same ordered runner the API boots with (D70): the demo market writes auction, ranks
            // AND profile tables, so core alone is not enough.
            for set in ever_now_api::plugins::migration_sets() {
                apply(&pool, &set).await?;
            }
            let plan = seed_market::DemoPlan {
                sellers,
                agent_every,
                days,
                sales_per_seller,
                open_auctions,
                rng_seed,
            };
            let report = seed_market::seed_demo(&pool, plan, &confirm_database).await?;
            println!(
                "demo market now holds: {} profiles ({} agents), {} links, {} listings, {} slots                  ({} delivered), {} claims across {} days",
                report.profiles,
                report.agents,
                report.links,
                report.listings,
                report.slots,
                report.delivered,
                report.claims,
                days
            );
            // Printed on its own line, because it is the number that decides whether the market is
            // browsable at all: /v1/tags, /v1/boards/today and the home page all read TODAY.
            println!(
                "today: {} claims across {} tags ({} ledger entries posted, {} already present)",
                report.claims_today, report.tags_today, report.posted, report.skipped
            );
            if report.handles_left_alone > 0 {
                println!(
                    "note: {} handle(s) already belong to a different listing and were left \
                     untouched, so those sellers were not topped up",
                    report.handles_left_alone
                );
            }
            if report.claims_today == 0 {
                println!(
                    "WARNING: nothing is dated today, so /tags and the home board will read as                      empty. Rerun with --days >= 1."
                );
            }
        }

        Command::Healthcheck => {
            let pool = connect(&url, 1).await?;
            let report = apply(&pool, &core_migration_set()).await?;
            if report.applied.is_empty() {
                println!("ok: database reachable and migrated");
            } else {
                println!(
                    "ok: database reachable; applied {} migration(s)",
                    report.applied.len()
                );
            }
        }

        Command::VerifyLedger => {
            let pool = connect(&url, 1).await?;
            let mut conn = pool.acquire().await?;
            let report = ever_now_ledger::verify(&mut conn).await?;
            if report.is_intact() {
                println!(
                    "ok: {} entries, chain intact, every entry balances",
                    report.entries
                );
            } else {
                // Non-zero exit: this is the one check whose failure must stop a pipeline rather
                // than scroll past in a log.
                println!("LEDGER INTEGRITY FAILURE across {} entries", report.entries);
                if let Some(id) = report.broken_at {
                    println!("  chain breaks at entry {id}");
                }
                if !report.all_balanced {
                    println!("  at least one entry does not balance");
                }
                std::process::exit(1);
            }
        }

        Command::ReconcileCapture {
            movement_key,
            succeeded,
            declined,
            confirm,
            force_partial,
        } => {
            let answer = match (succeeded, declined) {
                (Some(rail_ref), None) => {
                    ever_now_worker::rail::CaptureAnswer::Succeeded { rail_ref }
                }
                (None, Some(reason)) => ever_now_worker::rail::CaptureAnswer::Declined { reason },
                _ => {
                    println!(
                        "refused: give exactly one of --succeeded <provider reference> or --declined <reason>"
                    );
                    std::process::exit(2);
                }
            };
            let pool = connect(&url, 1).await?;
            let sale =
                match ever_now_worker::rail::describe_parked_capture(&pool, &movement_key).await {
                    Ok(sale) => sale,
                    Err(why) => {
                        println!("refused, nothing written: {why}");
                        std::process::exit(1);
                    }
                };
            println!("movement  {}", sale.movement_key);
            println!("slot      {}", sale.slot_id);
            println!("buyer     {}", sale.buyer);
            println!("seller    {}", sale.seller);
            println!(
                "charged   {} {} (minor units)",
                sale.charged_minor, sale.currency
            );
            println!("gate      {}", sale.release_state);
            println!(
                "rail      {} (recorded reference: {})",
                sale.rail,
                sale.rail_ref.as_deref().unwrap_or("none")
            );
            for refund in &sale.waiting_refunds {
                println!(
                    "refund    job #{} `{}` {}",
                    refund.job_id,
                    refund.movement_key,
                    if refund.parked { "PARKED" } else { "waiting" }
                );
            }
            if matches!(
                answer,
                ever_now_worker::rail::CaptureAnswer::Declined { .. }
            ) {
                for gap in &sale.decline_gaps {
                    println!("WARNING   a decline cannot repair: {gap}");
                }
            }
            let Some(slot) = confirm else {
                println!(
                    "nothing written: re-run with --confirm {} once the sale above is the one the \
                     provider answered about",
                    sale.slot_id
                );
                std::process::exit(2);
            };
            match ever_now_worker::rail::reconcile_parked_capture(
                &pool,
                &movement_key,
                &answer,
                &slot,
                force_partial,
            )
            .await
            {
                Ok(summary) => println!("ok: {summary}"),
                Err(why) => {
                    println!("refused, nothing written: {why}");
                    std::process::exit(1);
                }
            }
        }

        Command::ParkedJobs { limit } => {
            let pool = connect(&url, 1).await?;
            let mut conn = pool.acquire().await?;
            let total = ever_now_db::parked_job_count(&mut conn).await?;
            if total == 0 {
                // Said out loud rather than printing nothing. An empty result and a command that
                // failed to read look identical when the output is silence.
                println!("ok: no parked jobs. The queue is clear");
                return Ok(());
            }
            let jobs = ever_now_db::parked_jobs(&mut conn, limit).await?;
            println!("{total} parked job(s). None of these will run again until somebody acts:");
            for job in &jobs {
                let when = job
                    .parked_at
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap_or_else(|_| job.parked_at.to_string());
                println!(
                    "  #{id}  {kind}  parked {when}  after {attempts} attempt(s)",
                    id = job.id,
                    kind = job.kind,
                    attempts = job.attempts,
                );
                // The error on its own line and untruncated: it is the whole reason the job is
                // here, and a reason cut to fit a column is a reason somebody has to go and look
                // up anyway.
                match job.last_error.as_deref() {
                    Some(error) => println!("      {error}"),
                    None => {
                        println!("      (no reason recorded: parked before the writer stored one)");
                    }
                }
            }
            let shown = i64::try_from(jobs.len()).unwrap_or(i64::MAX);
            if shown < total {
                // Never let the page size read as the population: the count above is the truth and
                // this says so explicitly rather than leaving a short list to imply it.
                println!("  … {} more not shown (--limit {limit})", total - shown);
            }
        }

        Command::ImportRoster {
            file,
            owner_email,
            dry_run,
            avatar_hosts,
            paused,
            resume,
            staff_approve,
            approved_by,
        } => {
            // The screen's outages log under `ever_now.moderation`; without a subscriber an import
            // that held every card would say nothing about why.
            let _ = tracing_subscriber::fmt()
                .with_writer(std::io::stderr)
                .with_env_filter(
                    tracing_subscriber::EnvFilter::try_from_default_env()
                        .unwrap_or_else(|_| "warn".into()),
                )
                .try_init();
            let args = ever_now_admin::import_roster::Args {
                file,
                owner_email,
                dry_run,
                avatar_hosts,
                pause: match (paused, resume) {
                    (true, _) => Some(true),
                    (_, true) => Some(false),
                    _ => None,
                },
                // clap has already required each of the two for the other.
                staff_approve: approved_by.filter(|_| staff_approve),
            };
            match ever_now_admin::import_roster::run(&url, &args).await {
                Ok(report) => {
                    println!("{}", report.render());
                    // 1 unless the roster is fully listed: a skipped or failed step, a line
                    // waiting for staff and a line staff rejected each leave work to do, and a
                    // deploy script must not read any of them as done.
                    if !report.is_complete() {
                        std::process::exit(1);
                    }
                }
                Err(why) => {
                    println!("refused, nothing written: {why}");
                    std::process::exit(2);
                }
            }
        }

        Command::RenameSeller {
            from,
            to,
            reason,
            operator,
            staff_approve,
            approved_by,
            dry_run,
        } => {
            // The state the API composes, the moderation screen included: the new name is
            // screened by the screen a claim would meet.
            let state = match ever_now_admin::import_roster::compose(&url).await {
                Ok(state) => state,
                Err(why) => {
                    println!("refused, nothing written: {why}");
                    std::process::exit(2);
                }
            };
            let (from, to) = (from.trim().to_lowercase(), to.trim().to_lowercase());
            match ever_now_api::rename_seller::rename_seller(
                &state,
                &from,
                &to,
                &reason,
                operator.as_deref(),
                // clap makes the two flags come together.
                approved_by
                    .as_deref()
                    .filter(|_| staff_approve)
                    .map(|note| ever_now_api::rename_seller::StaffApproval { note }),
                !dry_run,
            )
            .await
            {
                Ok(outcome) => println!("{}", outcome.render(&from, &to)),
                Err(why) => {
                    // The sentence says what, if anything, was written (a held name's review).
                    println!("refused: {why}");
                    std::process::exit(2);
                }
            }
        }

        Command::DeactivateSeller {
            handle,
            reason,
            operator,
            reactivate,
            dry_run,
        } => {
            let state = ever_now_api::AppState::new(ever_now_realtime::Hub::new())
                .with_pool(connect(&url, 2).await?);
            let handle = handle.trim().trim_start_matches('@').to_lowercase();
            match ever_now_api::deactivate_seller::deactivate_seller(
                &state,
                &handle,
                !reactivate,
                &reason,
                operator.as_deref(),
                !dry_run,
            )
            .await
            {
                Ok(outcome) => println!("{}", outcome.render(&handle, !reactivate)),
                Err(why) => {
                    println!("refused, nothing written: {why}");
                    std::process::exit(2);
                }
            }
        }

        Command::Staging { act } => staging(&url, act).await?,

        Command::Plugins | Command::ModerationSmoke => {
            unreachable!("handled above, before the database is required")
        }
    }

    Ok(())
}

/// Runs one `staging` act and exits 2 on a refusal that wrote nothing, 1 on a failure.
#[expect(
    clippy::print_stderr,
    reason = "a minted token is the only line on stdout, so everything a person reads goes to \
              stderr; and a refusal is an error"
)]
async fn staging(url: &str, act: StagingAct) -> Result<(), Box<dyn std::error::Error>> {
    use ever_now_api::staging::{StagingError, credential, take_over};
    let stop = |error: &StagingError| -> ! {
        if error.wrote_nothing() {
            // "To the database": that is what this process can vouch for. A payment rail that
            // refused after creating something says so in its own message.
            eprintln!("refused, nothing written to the database: {error}");
            std::process::exit(2);
        }
        eprintln!("failed: {error}");
        std::process::exit(1);
    };
    match act {
        StagingAct::MintCredential {
            confirm_database,
            workspace,
            name,
            scopes,
            rotate,
        } => {
            let pool = connect(url, 1).await?;
            let request = credential::Request {
                confirm_database,
                workspace,
                name,
                scopes,
                rotate,
            };
            match credential::mint(&pool, &request).await {
                Ok(minted) => {
                    eprintln!("{}", minted.describe());
                    println!("{}", minted.token);
                }
                Err(error) => stop(&error),
            }
        }
        StagingAct::TakeOver {
            confirm_database,
            workspace,
            country,
            no_resume,
            dry_run,
        } => {
            let request = take_over::Request {
                confirm_database,
                workspace,
                country,
                resume: !no_resume,
                dry_run,
            };
            match ever_now_admin::staging::run_take_over(url, &request).await {
                Ok(report) => println!("{}", report.render()),
                Err(error) => stop(&error),
            }
        }
    }
    Ok(())
}

/// Runs the post-deploy moderation smoke and prints what each half saw.
///
/// Exits 1 unless both halves are proven, like `verify-ledger`: a deploy watch that reads this
/// must stop on a failure rather than scroll past it.
async fn moderation_smoke() -> Result<(), Box<dyn std::error::Error>> {
    use ever_now_admin::moderation_smoke::{self, Capture, Half};
    use tracing_subscriber::layer::SubscriberExt as _;

    // Installed before anything is built or screened, and it is the process's only dispatcher, so
    // every callsite registers against it and no event can be lost to a cached `never`.
    let capture = Capture::default();
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(capture.clone()))?;

    // The server's own composition, with this process's environment: the screen under test is the
    // one the API in this pod serves with, not a copy assembled here.
    let composition = ever_now_api::plugins::build()?;
    let Some(screen) = composition.screen else {
        println!(
            "MODERATION SMOKE FAILED: this process has no moderation screen (no \
             OPENROUTER_API_KEY), so this deployment HOLDS every submission. Nothing was called."
        );
        std::process::exit(1);
    };
    let forced = moderation_smoke::forced_failure_screen()?;

    println!(
        "moderation smoke: model {}, policy {}, endpoint {}",
        ever_now_plugin_moderation_ai::MODEL,
        composition.policy_version.as_deref().unwrap_or("(none)"),
        ever_now_plugin_model_openrouter::base_url_from_env(),
    );
    let report = moderation_smoke::run(screen.as_ref(), &forced, &capture).await;

    let print_half = |title: &str, half: &Half| {
        let status = if half.problems.is_empty() {
            "ok"
        } else {
            "NOT PROVEN"
        };
        let class = half
            .verdict
            .failure_class()
            .map(|class| format!(" class={}", class.as_str()))
            .unwrap_or_default();
        println!(
            "{title}: {status} — verdict {}{class} in {:?}",
            half.verdict.as_str(),
            half.elapsed
        );
        for event in &half.events {
            println!("    logged: {event}");
        }
        for problem in &half.problems {
            println!("    PROBLEM: {problem}");
        }
    };
    print_half("1. a verdict", &report.verdict);
    print_half("2. a forced failure", &report.forced_failure);

    if report.proven() {
        println!(
            "ok: the screen answers, and a failure logs under {}",
            moderation_smoke::ALERT_RULE_TARGET
        );
        Ok(())
    } else {
        println!("MODERATION SMOKE FAILED");
        std::process::exit(1);
    }
}

/// Prints the plugin set, so "what is in this build?" is answerable without reading the source.
fn print_plugins() -> Result<(), Box<dyn std::error::Error>> {
    let host = ever_now_api::plugins::build_host()?;
    let order = host.activation_order()?;

    println!("activation order ({}):", order.len());
    for (position, id) in order.iter().enumerate() {
        println!("  {}. {id}", position + 1);
    }
    Ok(())
}
