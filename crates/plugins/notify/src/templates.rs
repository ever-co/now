// SPDX-License-Identifier: Apache-2.0
//! The mail templates: server-authored copy, one place per notification.
//!
//! # The money flag is a catalogue field, not a template author's memory
//!
//! D81 kept a draft-review banner on every surface that states Ever Now's money terms — the published
//! legal pages as literal markup, money mail through [`render`] — until D101 lifted it. The banner
//! is gone from every surface (the six web pages, the dashboard's bids panel, and this module), the
//! legal review is tracked outside the repo, and `templates::tests` asserts the absence so it
//! cannot drift back.
//!
//! What stays is the seam the banner hung on. [`Entry::mentions_money`](crate::catalogue::Entry)
//! is still a catalogue field rather than a reviewer's memory, because the fact it records — this
//! template states a sum or a money outcome — is the one any future money footer, and today's
//! reviewer, needs to be true; wiring it to memory would fail the first time somebody adds a sum
//! to a notification that did not have one. `templates::tests` still asserts it in both
//! directions: a money template that lost its flag fails, and a flagged template that stopped
//! mentioning money fails too. [`render`] takes the entry so the seam is in the signature, and
//! appends nothing.
//!
//! # Every money sentence comes from a fact
//!
//! No template here composes its own claim about where money is. The outbid template is handed a
//! [`MoneyPosition::line`] produced from the movement's `ever_now_rail_call` row, and the refund
//! templates are rendered from the rail event that resolved them. A template is allowed to say
//! what was *bought* — the sum is on the invoice either way — and is not allowed to say where
//! that sum now *is*.

use ever_now_core::{Money, slot_window};

use crate::catalogue::{Entry, Role};

/// A rendered mail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    /// The subject line.
    pub subject: String,
    /// The body, plain text.
    pub body: String,
}

/// Finishes a template: the body, guaranteed to end in a newline.
///
/// `entry` is the seam D81's banner hung on — this appended it whenever `entry.mentions_money` —
/// and it stays in the signature after D101 lifted the banner, so a future
/// footer for money mail lands in one place with the catalogue fact already in hand. Nothing is
/// appended today; the module note says why, and the tests say so.
#[must_use]
pub fn render(_entry: &Entry, subject: String, body: String) -> Mail {
    let mut text = body;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Mail {
        subject,
        body: text,
    }
}

/// `$105.00` — the one money formatter, in `ever-now-core`.
#[must_use]
pub fn money(amount: Money) -> String {
    amount.to_display()
}

/// The slot window as a person reads it — the one time formatter, in `ever-now-core`.
///
/// A bare concatenation of the two arguments formats nothing: the subject would read *"You won
/// nora-hale's time — 2026-09-05T09:21:28.773166Z → 2026-09-05T10:21:28.773166Z"*, two
/// pre-serialised instants at microsecond precision, joined with an arrow, in an inbox — and the
/// same pair would go out in the sold, contact-exchange and relay mails.
///
/// So time goes the way [`money`] above does, through `ever-now-core` and the formatter the WEB
/// renders with, so the page and the mail about one slot cannot print it two ways. The templates
/// carry no trailing `(UTC)`: the zone is inside the stamp, and saying it twice would let a reader
/// tell the two formatters apart.
#[must_use]
pub fn slot_line(start: &str, end: &str) -> String {
    slot_window(start, end)
}

/// N7 — the buyer won the slot.
///
/// `bid` is the BID, not the charge, and the sentence says so: *"your bid of $X won"*. The
/// distinction matters because [`ever_now_core::MoneyPosition::line`] is emphatic in the other
/// direction — a sum quoted where the **charge** is meant must be the charge, or a refund reads as
/// smaller than it is by the buyer fee. Here the bid is what is being named, so the bid is what is
/// passed; the fan-out's `charged_of(data, "amount_minor")` is the bid for the same reason.
#[must_use]
pub fn won(
    entry: &Entry,
    seller: &str,
    slot: &str,
    bid: Money,
    escrow: bool,
    web_url: &str,
) -> Mail {
    let escrow_note = if escrow {
        "\nPaid after the work: the money settles once you confirm the time was given (or on \
         silence after the slot)."
    } else {
        ""
    };
    render(
        entry,
        format!("You won {seller}'s time: {slot}"),
        format!(
            "Your bid of {} won {seller}'s slot.\n\nThe slot: {slot}.{escrow_note}\n\n\
             {QUALITY_REMINDER}\n\n\
             Your purchases: {web_url}/dashboard\n",
            money(bid)
        ),
    )
}

fn trial_length(hours: i64) -> String {
    if hours == 1 {
        "1 hour".to_owned()
    } else {
        format!("{hours} hours")
    }
}

/// Somebody asked a seller for a trial (spec 040). What they wrote stays on the page: the one thing
/// here that came from them is the address they signed in with.
#[must_use]
pub fn trial_requested(entry: &Entry, from: &str, hours: i64, requests_url: &str) -> Mail {
    render(
        entry,
        format!("{from} asks you for a trial"),
        format!(
            "{from} asks for your trial of {}.\n\n\
             Read what they want, then approve or decline it: {requests_url}#trial-requests\n\n\
             Nothing is charged until you approve it and they pay. A request nobody answers \
             expires by itself.\n",
            trial_length(hours)
        ),
    )
}

/// What the applicant of an approved trial has to know to pay for it.
#[derive(Debug, Clone, Copy)]
pub struct TrialApproved<'a> {
    /// Who approved it.
    pub seller: &'a str,
    /// How long it lasts.
    pub hours: i64,
    /// For how many days from its start the hours can be used; `None` when it is one block.
    pub valid_days: Option<i64>,
    /// The fee the approval fixed.
    pub fee: Money,
    /// When the approval runs out, as a person reads it.
    pub pay_by: &'a str,
    /// Where it is paid.
    pub pay_url: &'a str,
}

/// The seller approved a trial, and its applicant now has a deadline (spec 040).
#[must_use]
pub fn trial_approved(entry: &Entry, terms: &TrialApproved<'_>) -> Mail {
    let seller = terms.seller;
    let usable = terms.valid_days.map_or_else(String::new, |days| {
        format!(", to use within {days} days of its start")
    });
    render(
        entry,
        format!("{seller} approved your trial: pay by {}", terms.pay_by),
        format!(
            "{seller} approved your trial of {}{usable}.\n\n\
             Pay the {} fee before {} to book it: {}\n\n\
             The fee is not refundable, except when {seller} cancels before the trial starts. If \
             you do not pay, the approval runs out and nothing is charged.\n",
            trial_length(terms.hours),
            money(terms.fee),
            terms.pay_by,
            terms.pay_url,
        ),
    )
}

/// The seller declined a trial (spec 040), in their own words when they gave any.
#[must_use]
pub fn trial_declined(entry: &Entry, seller: &str, reason: Option<&str>, web_url: &str) -> Mail {
    let reason = reason.map_or_else(String::new, |reason| {
        format!("They wrote: \"{reason}\"\n\n")
    });
    render(
        entry,
        format!("{seller} declined your trial request"),
        format!(
            "{seller} declined your trial request. Nothing was charged.\n\n{reason}\
             Others for hire: {web_url}/hire\n"
        ),
    )
}

/// N7 for a trial (spec 040): the fee is paid and the time is theirs.
///
/// Not [`won`]: nothing was won and no bid was made, and [`QUALITY_REMINDER`] would promise the money
/// back inside a window a trial does not have. The one way the fee comes back is said instead.
#[must_use]
pub fn trial_booked(entry: &Entry, seller: &str, slot: &str, fee: Money, web_url: &str) -> Mail {
    render(
        entry,
        format!("Your trial with {seller} is booked: {slot}"),
        format!(
            "You paid {} for a trial with {seller}.\n\nThe trial: {slot}.\n\n\
             The fee is not refundable, except when {seller} cancels before the trial starts: then \
             you get all of it back.\n\n\
             Your purchases: {web_url}/dashboard?view=purchases\n",
            money(fee)
        ),
    )
}

/// N4 for a trial: the applicant the seller approved has paid.
#[must_use]
pub fn trial_sold(entry: &Entry, slot: &str, fee: Money, web_url: &str) -> Mail {
    render(
        entry,
        format!("Your trial is paid: {slot}"),
        format!(
            "An applicant you approved paid the {} fee.\n\nThe trial: {slot}.\n\n\
             All of the fee is yours. Its payout counts from the start of the trial, and if you \
             cancel before then the applicant gets all of it back.\n\n\
             Your sales: {web_url}/dashboard?view=sales\n",
            money(fee)
        ),
    )
}

/// [`trial_booked`] when the seller's hours are used over time (D123): the slot is then the days they
/// can be used in, and the trial is not all of them.
#[must_use]
pub fn trial_hours_booked(
    entry: &Entry,
    seller: &str,
    minutes: i64,
    usable: &str,
    fee: Money,
    web_url: &str,
) -> Mail {
    let hours = hours_bought(minutes);
    render(
        entry,
        format!("Your trial with {seller} is booked: {hours}"),
        format!(
            "You paid {} for a trial of {hours} with {seller}.\n\nYou can use them: {usable}. \
             Hours you have not used by then expire.\n\n\
             The fee is not refundable, except when {seller} cancels before the trial starts: then \
             you get all of it back.\n\n\
             See what was used, day by day: {web_url}/dashboard?view=purchases\n",
            money(fee)
        ),
    )
}

/// [`trial_sold`] for the same sale.
#[must_use]
pub fn trial_hours_sold(
    entry: &Entry,
    minutes: i64,
    usable: &str,
    fee: Money,
    web_url: &str,
) -> Mail {
    let hours = hours_bought(minutes);
    render(
        entry,
        format!("Your trial of {hours} is paid"),
        format!(
            "An applicant you approved paid the {} fee for a trial of {hours}.\n\n\
             They can use them: {usable}.\n\n\
             All of the fee is yours, and it is all you are paid for these hours. Its payout counts \
             from the start of the trial, and if you cancel before then the applicant gets all of it \
             back.\n\n\
             Your sales: {web_url}/dashboard?view=sales\n",
            money(fee)
        ),
    )
}

/// D35, in the mail the buyer reads after paying.
///
/// The product copy asks for it here in as many words — *"a reminder of something we said at
/// checkout, because it matters more now"* — and for the right reason: at checkout the warning is
/// one line among the terms; in the confirmation it is the last thing said before the buyer goes
/// and meets a stranger.
///
/// It states the guarantee it CAN make and no more. The checkout's own refusal sentence
/// (`crates/checkout/src/disclosures.rs::refusal_copy`) is chosen by whether the automatic refund
/// mechanism is in force; this one deliberately says only that a refusal is the route, never that
/// the money comes back by itself, so it cannot come apart from that flag.
const QUALITY_REMINDER: &str = "One thing we said at checkout, because it matters more now: Ever Now \
                                does not guarantee the quality of anybody's work. We guarantee \
                                that the time is given or you get your money back. If it is not \
                                given, tell us inside the window after the slot and we will not \
                                release the payment.";

/// "10 hours", "90 minutes": what was bought, as a person counts it.
fn hours_bought(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (1, 0) => "1 hour".to_owned(),
        (hours, 0) => format!("{hours} hours"),
        _ => format!("{minutes} minutes"),
    }
}

/// What a mail calls a sale: a block by its time, and hours that are used over weeks by how many they are
/// (spec 039), because the weeks they can be used in are no appointment.
#[derive(Debug, Clone, Copy)]
pub struct Sold<'a> {
    /// The time of the block, or the time the hours can be used in.
    pub slot: &'a str,
    /// How many minutes were bought, for hours that are used over weeks.
    pub pool_minutes: Option<i64>,
}

impl Sold<'_> {
    fn name(&self) -> String {
        self.pool_minutes
            .map_or_else(|| self.slot.to_owned(), hours_bought)
    }

    /// The line that says what a booking was, in a mail about one that was called off or refused.
    fn booking(&self, what: &str) -> String {
        let slot = self.slot;
        self.pool_minutes.map_or_else(
            || format!("{what}: {slot}."),
            |minutes| format!("The booking: {}, to use {slot}.", hours_bought(minutes)),
        )
    }

    /// The booking inside a sentence.
    fn mention(&self) -> String {
        let name = self.name();
        if self.pool_minutes.is_some() {
            format!("the booking of {name}")
        } else {
            format!("the slot {name}")
        }
    }

    /// What the sentence of a mail calls it: `slot`, or `booking` where it is no single slot.
    const fn noun(&self) -> &'static str {
        if self.pool_minutes.is_some() {
            "booking"
        } else {
            "slot"
        }
    }

    fn sentence(&self) -> String {
        let slot = self.slot;
        self.pool_minutes.map_or_else(
            || format!("The slot: {slot}."),
            |minutes| {
                format!(
                    "Bought: {}. They can be used: {slot}.",
                    hours_bought(minutes)
                )
            },
        )
    }
}

/// N7 for hours that are used as they are needed (spec 039): the buyer has them for weeks, so the time
/// they can be used in is not a slot, and no day of it is when they are given.
#[must_use]
pub fn hours_booked(
    entry: &Entry,
    seller: &str,
    minutes: i64,
    usable: &str,
    price: Money,
    web_url: &str,
) -> Mail {
    let hours = hours_bought(minutes);
    render(
        entry,
        format!("You bought {hours} of {seller}'s time"),
        format!(
            "You bought {hours} with {seller} for {}.\n\nYou can use them: {usable}.\n\n\
             Unused hours of your first block are refundable within 30 days. Unused hours expire on \
             the last day and are paid to the seller.\n\n\
             One thing we said at checkout, because it matters more now: Ever Now does not \
             guarantee the quality of anybody's work. If you are not given the hours that are \
             counted, tell us, and the seller is paid nothing more until that is answered.\n\n\
             See what was used, day by day: {web_url}/dashboard?view=purchases\n",
            money(price)
        ),
    )
}

/// N4 for the same sale, to whoever sold the hours.
#[must_use]
pub fn hours_sold(entry: &Entry, minutes: i64, usable: &str, price: Money, web_url: &str) -> Mail {
    let hours = hours_bought(minutes);
    render(
        entry,
        format!("You sold {hours} of your time"),
        format!(
            "A buyer bought {hours} for {}.\n\nThey can use them: {usable}.\n\n\
             You are paid for each day's hours after they are reported.\n\n\
             You will be given the buyer's contact details once their payment settles, and we will \
             mail you again then.\n\n\
             Your sales: {web_url}/dashboard?view=sales\n",
            money(price)
        ),
    )
}

/// N10 for the same sale, to its buyer: the hours are used up, or their last day is over.
#[must_use]
pub fn hours_ended_for_buyer(
    entry: &Entry,
    seller: &str,
    minutes: i64,
    closes: &str,
    hours_url: &str,
) -> Mail {
    let hours = hours_bought(minutes);
    render(
        entry,
        format!("Your {hours} with {seller} have ended"),
        format!(
            "Nothing is left of the {hours} you bought from {seller}: they were used, returned to \
             you or have expired.\n\n\
             What was used, day by day: {hours_url}\n\n\
             If {seller} gave you the hours that are counted there, there is nothing to do.\n\n\
             If they did NOT, tell us before {closes}. After it the sale stands and the money goes \
             to {seller}. We are asking whether the time was given, never whether it was good.\n"
        ),
    )
}

/// N10 for the same sale, to its seller.
#[must_use]
pub fn hours_ended_for_seller(entry: &Entry, minutes: i64, closes: &str) -> Mail {
    let hours = hours_bought(minutes);
    render(
        entry,
        format!("The {hours} you sold have ended"),
        format!(
            "Nothing is left of the {hours} you sold: they were used, returned to your buyer or \
             have expired.\n\n\
             The money you have not been sent yet follows, unless your buyer tells us before \
             {closes} that the time was not given.\n\n\
             Nothing is needed from you.\n"
        ),
    )
}

/// N4 — the seller's slot sold.
#[must_use]
pub fn sold(entry: &Entry, slot: &str, paid: Money, web_url: &str) -> Mail {
    render(
        entry,
        format!("You sold your slot: {slot}"),
        format!(
            "Your next slot sold for {}.\n\nThe slot: {slot}.\n\nYou will be given the \
             buyer's contact details once their payment settles, and we will mail you again then.\n\n\
             Your sales: {web_url}/dashboard\n",
            money(paid)
        ),
    )
}

/// N5 — the bidder was displaced. `money_state` is [`ever_now_core::MoneyPosition::line`].
#[must_use]
pub fn outbid(
    entry: &Entry,
    seller: &str,
    money_state: &str,
    minimum_next: Option<Money>,
    web_url: &str,
) -> Mail {
    let retake = minimum_next.map_or_else(String::new, |minor| {
        format!(" Bid {} to retake the lead.", money(minor))
    });
    let market = ever_now_core::profile_url(web_url, seller);
    render(
        entry,
        format!("Outbid on {seller}'s slot"),
        format!(
            "Someone outbid you on {seller}'s next slot, so you are no longer the leading bidder \
             and nothing further is owed on it.{retake}\n\n{money_state}\n\n\
             Rebid in one tap from your dashboard: {web_url}/dashboard?view=bids\n\
             The live market: {market}\n"
        ),
    )
}

/// N9, seller side — D86: the buyer's address and handle, at settlement.
///
/// `handle` is `None` for the common case, and renders as a real state rather than as an empty
/// string or a fallback to the account id (D86 consequence 6). The account id appears nowhere.
#[must_use]
pub fn contact_for_seller(
    entry: &Entry,
    sold: Sold<'_>,
    email: &str,
    handle: Option<&str>,
    web_url: &str,
) -> Mail {
    let profile = handle.map_or_else(
        || "They have no Ever Now handle, so this address is the way to reach them.".to_owned(),
        |handle| {
            format!(
                "Their Ever Now profile: {} (@{handle})",
                ever_now_core::profile_url(web_url, handle)
            )
        },
    );
    render(
        entry,
        format!("Your buyer's contact details: {}", sold.name()),
        format!(
            "Your sale has settled, so here is how to reach the person who bought it.\n\n\
             Email: {email}\n{profile}\n\n{sentence}\n\n\
             Use these details for this booking only. They are not a mailing list, and adding \
             them to one is a breach of the terms you sell under.\n\n\
             If you would rather keep the conversation on Ever Now (and you should, for anything \
             that might end up disputed), reply through the relay on your dashboard: \
             {web_url}/dashboard?view=sales\n",
            sentence = sold.sentence(),
        ),
    )
}

/// N9, buyer side — D86: the buyer is told what was shared, and with whom.
#[must_use]
pub fn contact_for_buyer(entry: &Entry, seller: &str, sold: Sold<'_>, web_url: &str) -> Mail {
    render(
        entry,
        format!("{seller} can now reach you: {}", sold.name()),
        format!(
            "Your payment has settled, so {seller} has been given your email address to deliver \
             the time you bought. You were told this at checkout; it is how the booking gets \
             delivered.\n\n{sentence}\n\n\
             They may only use it for this booking. If they use it for anything else, tell us.\n\n\
             You can also message them through Ever Now without using email: \
             {web_url}/dashboard?view=purchases\n",
            sentence = sold.sentence(),
        ),
    )
}

/// N8 — a refund has been sent to the rail, has settled, or has failed.
#[must_use]
pub fn refund(entry: &Entry, headline: &str, money_state: &str, web_url: &str) -> Mail {
    render(
        entry,
        headline.to_owned(),
        format!("{money_state}\n\nYour purchases: {web_url}/dashboard\n"),
    )
}

/// N19 — a buyer refused release inside the REFUSAL window (D79). The seller may contest it.
///
/// # Two things this copy is careful not to promise
///
/// It said "the window" — the one phrase D86 records as a **naming constraint, not a suggestion**,
/// because the settlement window (D25, auction close → slot start) and the refusal window (D79,
/// slot end → auto-release) are two hours apart in opposite directions and carry the same number
/// for the commonest block.
///
/// And it told the seller to "appeal and attach evidence" against a `?view=sales` link. There is
/// no appeal endpoint, no evidence field and no staff role in this product — `Principal::Staff` is
/// a type no account carries (D76 c.4) — so that was a 72-hour deadline pointed at a control that
/// does not exist. D109 allows evidence files beside links, and nothing takes one yet, so the mail
/// says that no file can be sent here and sends the reader to no file picker. What the seller is
/// told now is the ruled right, the honest state of the surface for it, and the one channel that
/// does exist and IS the record a review would read (D86 c.5).
#[must_use]
pub fn appeal_opened(entry: &Entry, sold: Sold<'_>, web_url: &str) -> Mail {
    let name = sold.name();
    let (subject, happened, ruling) = if sold.pool_minutes.is_some() {
        (
            format!("A buyer reported a problem with {name}"),
            format!(
                "The buyer of {name} of your time has told us that they are not being given. Until \
                 that is answered no more of these hours can be reported, and nothing more is paid \
                 to you for them; no money has moved either way.\n\n{}",
                sold.booking("The slot")
            ),
            "If the report stands, the hours nobody used go back to the buyer, and so do the ones \
             you have not been sent the money for.",
        )
    } else {
        (
            format!("A buyer refused a slot: {name}"),
            format!(
                "The buyer of your slot {name} has told us the time was not given, inside the \
                 refusal window they have to say so. That stops the payment being released to you \
                 while it is looked at; no money has moved either way."
            ),
            "A ruling decides whether the refusal stands. It cannot move money by itself.",
        )
    };
    render(
        entry,
        subject,
        format!(
            "{happened}\n\n\
             Ever Now's rules give you 72 hours to contest a refusal, with evidence that the time was \
             given, such as a recording, a calendar entry or a transcript. There is no place to send \
             an evidence file yet, so share links to it.\n\n\
             The surface that review runs on is not built yet, and neither is the staff role that \
             would read it, so there is nothing for you to submit today and we will not hold those \
             72 hours against you for a form that does not exist. Reply on this booking's Ever Now \
             thread with what happened and any links: it is stored, and it is the record a review \
             reads.\n\n\
             Refusing is free for a buyer and is counted, so a pattern is visible to us even when \
             a single refusal is not contested.\n\n\
             {ruling}\n\n\
             Your sales: {web_url}/dashboard?view=sales\n"
        ),
    )
}

/// The money sentence for a refusal that did **not** stand, per side.
///
/// There is no rail lookup behind this one and there must not be: a dismissed refusal books no
/// movement back to the buyer, so the honest statement is the **absence** of a refund — a fact the
/// ruling itself carries. What it may never do is say where the payment now is: *"the payment is
/// released to the seller on the ordinary schedule"* would say it on the strength of nothing, in
/// the same sentence as "the ruling itself moves no money".
///
/// Quoting the sum the buyer paid is allowed here for the reason stated at the top of this module:
/// a template may say what was *bought* — the sum is on the invoice either way — and may not say
/// where that sum now *is*.
#[must_use]
pub fn no_refund_owed(role: Role, charged: Money) -> String {
    let sum = money(charged);
    match role {
        Role::Seller => format!(
            "Nothing is refunded to the buyer: the {sum} they paid stands against this booking. \
             This ruling is a decision about the booking and is not itself a payment. Your wallet \
             is where your own money's position is read."
        ),
        _ => format!(
            "No refund is owed on this booking, and nothing further will be taken from you: the \
             {sum} you paid stands."
        ),
    }
}

/// N20 — the refusal was ruled. `money_state` names the money outcome, from the rail.
///
/// Both parties get this mail and they are not interchangeable: on an upheld refusal the buyer
/// reads [`ever_now_core::MoneyPosition::line`] (their own card) and the seller reads
/// [`ever_now_core::MoneyPosition::counterparty_refund_line`] (their buyer's). Handing both sides
/// the same sentence would tell a seller their card was being refunded.
#[must_use]
pub fn appeal_ruled(
    entry: &Entry,
    sold: Sold<'_>,
    upheld: bool,
    money_state: &str,
    web_url: &str,
) -> Mail {
    let hours = sold.pool_minutes.is_some();
    let verdict = match (hours, upheld) {
        (false, true) => "The refusal stands: the time was not given.",
        (false, false) => "The refusal did not stand: the sale is treated as delivered.",
        (true, true) => "The report stands: the hours were not given as they were sold.",
        (true, false) => "The report did not stand: the hours count as they were reported.",
    };
    let name = sold.name();
    let subject = if hours {
        format!("The problem reported with {name} has been decided")
    } else {
        format!("The refusal on {name} has been ruled")
    };
    render(
        entry,
        subject,
        format!(
            "{verdict}\n\n{booking}\n\n{money_state}\n\n\
             Your dashboard: {web_url}/dashboard\n",
            booking = sold.booking("The booking"),
        ),
    )
}

/// Where on the dashboard a party of a sale finds their own side of it.
///
/// A mail that says "reply through Ever Now" and lands the reader on a page with no thread on it is
/// the same defect as a form that always refuses: the panel a buyer's bookings live in is not the
/// panel a seller's do, and D86 §2 gives the relay to **either** side.
///
/// A QUERY, not a `#dash-sales` fragment. The dashboard
/// shows one panel at a time and the shell's sidebar switches between them, so the panel a
/// fragment names is not on the page at all until the view is selected — and a fragment is never
/// sent to the server, so it cannot select one. Every one of these links would have landed the
/// reader on the overview: exactly the defect the paragraph above forbids, arriving by a
/// different road.
#[must_use]
pub const fn panel_query(role: Role) -> &'static str {
    match role {
        Role::Seller => "?view=sales",
        _ => "?view=purchases",
    }
}

/// The Gauzy connector stopped (spec 041 FR-011): the connector user's token is not accepted any
/// more, so nothing more reaches the seller's timesheets until somebody reconnects.
///
/// It says what is NOT lost — every record waits, and a reconnect writes them without duplicates —
/// because "your integration broke" without that sentence reads as "your hours are gone".
#[must_use]
pub fn gauzy_needs_credentials(
    entry: &Entry,
    api_url: &str,
    workspace: bool,
    web_url: &str,
) -> Mail {
    let console = if workspace {
        format!("{web_url}/dashboard/workspace")
    } else {
        format!("{web_url}/dashboard/settings")
    };
    render(
        entry,
        "Your Gauzy connection needs a new token".to_owned(),
        format!(
            "Gauzy at {api_url} stopped accepting the connector user's token, so Ever Now has paused \
             writing sold time to it.\n\n\
             Nothing is lost: every record waits, and once you reconnect they are written once, \
             without duplicates.\n\n\
             Sign in to Gauzy as the connector user, copy a fresh refresh token, and reconnect: \
             {console}\n"
        ),
    )
}

/// The relay (D86 §2): one party's message to the other, carried by Ever Now.
///
/// `to` is the RECIPIENT's side, which is what decides where they are sent to reply.
#[must_use]
pub fn relay(
    entry: &Entry,
    from: &str,
    to: Role,
    sold: Sold<'_>,
    body: &str,
    web_url: &str,
) -> Mail {
    let panel = panel_query(to);
    let mention = sold.mention();
    render(
        entry,
        format!("Message from {from} about {}", sold.name()),
        format!(
            "{from} sent you this through Ever Now about {mention}:\n\n{body}\n\n\
             Reply through Ever Now: {web_url}/dashboard{panel}\n\n\
             This message is stored on Ever Now and can be read by staff if the booking is disputed.\n"
        ),
    )
}

/// N10, buyer's half — the block has ended, and the right to refuse it is now open.
///
/// # Why this mail is the whole point of the entry
///
/// D79 gives the buyer a window to say the time was not given, and **silence inside it pays the
/// seller**. Under an eight-hour block that window is two hours. Without this mail it is
/// disclosed once at checkout and then nowhere: the only other surface stating the deadline is
/// the dashboard, which the buyer has to think to open inside those two hours.
///
/// # What it must say, and what it must not
///
/// Spec 015 FR-052 asks for the exact purchased window, the next step and the deadline — so the
/// block is named at both ends and the deadline is a stamp rather than "soon" or "shortly".
///
/// 🛑 It does NOT say a refusal returns the money by itself. `REFUSAL_REFUND_IS_AUTOMATIC` is
/// false in this build, and `QUALITY_REMINDER` takes the same care for the same reason: a sentence
/// that promised an automatic refund would come apart from that flag the moment somebody read it
/// as a promise. What is promised is the only thing that is true — telling us is the route.
///
/// It also does not ask "was it good?". D40 names that as the drift to prevent: the question is
/// whether the time was GIVEN.
#[must_use]
pub fn block_ended_for_buyer(
    entry: &Entry,
    seller: &str,
    slot: &str,
    closes: &str,
    web_url: &str,
) -> Mail {
    render(
        entry,
        format!("Your time with {seller} has finished: {slot}"),
        format!(
            "The block you bought from {seller} has ended.\n\nThe slot: {slot}.\n\n\
             If {seller} gave you that time, there is nothing to do: the sale stands by itself.\n\n\
             If they did NOT, tell us before {closes}. That is the whole of the window: after it \
             the sale stands and the money goes to {seller}. We are asking whether the time was \
             given, never whether it was good.\n\n\
             Your purchases: {web_url}/dashboard?view=purchases\n"
        ),
    )
}

/// N10, seller's half — the block is done, and here is when the money stops being held.
///
/// # The two lanes owe different sentences
///
/// On the escrow lane the buyer's money is HELD until the window closes; on the ordinary lane it
/// settled at the sale and what waits is the payout. Saying the wrong one to a seller is telling
/// them where their money is, wrongly — which is the failure this repository names in
/// `DisplacedMoney`'s own doc. So the lane picks the sentence, and neither says "you have been
/// paid": that is the rail's fact, not this mail's.
#[must_use]
pub fn block_ended_for_seller(entry: &Entry, slot: &str, closes: &str, escrow: bool) -> Mail {
    // Both branches say "money" in as many words, and that is not incidental: the entry declares
    // `mentions_money`, and `every_flagged_template_states_money` holds the declaration to the
    // copy. It is also the better word — "your payment" and "the payout" are both things a seller
    // has to translate into "where is my money", which is the only question this line answers.
    let money_line = if escrow {
        format!(
            "Your buyer's money is held until {closes}. If they say nothing by then the sale \
             stands, and the payout follows."
        )
    } else {
        format!(
            "This sale settled when it was made, and the money cannot move to you until {closes}, \
             the end of your buyer's window to refuse it."
        )
    };
    render(
        entry,
        format!("You finished a block: {slot}"),
        format!(
            "The block you sold has ended.\n\nThe slot: {slot}.\n\n{money_line}\n\n\
             Nothing is needed from you.\n"
        ),
    )
}

/// Why a purchased block will not happen, as `time.slot_cancelled` says it in `why`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cancelled {
    /// The buyer called it off before it started, and the whole charge is refunded.
    ByBuyer,
    /// The payment's capture was declined or failed for good, so no money moved.
    PaymentDeclined,
    /// The seller called a paid trial off before it started, and the whole fee is refunded (spec 040).
    TrialBySeller,
}

/// The money sentence for a block whose payment was declined, per side.
///
/// Like [`no_refund_owed`], it reads no movement: there is none to read. The event is published
/// only on the rail's own answer that the capture failed, never on a capture still unanswered, so
/// "no money was taken" is that answer and not a guess.
#[must_use]
pub fn payment_declined(role: Role, charged: Money) -> String {
    let sum = money(charged);
    match role {
        Role::Seller => format!(
            "The buyer's payment of {sum} did not go through. No money was taken, so no payout \
             comes from this sale."
        ),
        _ => format!(
            "Your payment of {sum} did not go through. No money was taken, and you owe nothing for \
             this booking."
        ),
    }
}

/// N11, buyer's half — the block will not happen.
///
/// `money_state` is [`ever_now_core::MoneyPosition::line`] for a cancellation and
/// [`payment_declined`] for a declined payment.
#[must_use]
pub fn slot_cancelled_for_buyer(
    entry: &Entry,
    seller: &str,
    sold: Sold<'_>,
    why: Cancelled,
    money_state: &str,
    web_url: &str,
) -> Mail {
    let slot = sold.name();
    let (subject, happened) = match why {
        Cancelled::ByBuyer => (
            format!("You cancelled your time with {seller}: {slot}"),
            format!("You cancelled this booking with {seller} before it started."),
        ),
        Cancelled::PaymentDeclined => (
            format!("Your booking with {seller} is cancelled: {slot}"),
            format!("This booking with {seller} is cancelled, because it was never paid for."),
        ),
        Cancelled::TrialBySeller => (
            format!("{seller} cancelled your trial: {slot}"),
            format!("{seller} cancelled your trial before it started, so you get all of it back."),
        ),
    };
    let market = ever_now_core::profile_url(web_url, seller);
    render(
        entry,
        subject,
        format!(
            "{happened}\n\n{booking}\n\n{money_state}\n\n\
             {seller}'s page: {market}\n\
             Your purchases: {web_url}/dashboard?view=purchases\n",
            booking = sold.booking("The slot"),
        ),
    )
}

/// N11, seller's half — the hour they were keeping is theirs again.
///
/// It does not say the hour is back on sale: only the last booked hour of a queue goes back to it,
/// and this mail cannot know which one this was. `money_state` is
/// [`ever_now_core::MoneyPosition::counterparty_refund_line`] for a cancellation and
/// [`payment_declined`] for a declined payment.
///
/// A declined payment can be known after the block started, so that half never says the time is
/// still ahead.
#[must_use]
pub fn slot_cancelled_for_seller(
    entry: &Entry,
    sold: Sold<'_>,
    why: Cancelled,
    money_state: &str,
    web_url: &str,
) -> Mail {
    let noun = sold.noun();
    let happened = match why {
        Cancelled::ByBuyer => format!(
            "The buyer cancelled this {noun} before it started, which is free for them. You do not \
             need to keep the time, and no payout comes from this sale."
        ),
        Cancelled::PaymentDeclined => "This sale is cancelled, because it was never paid for. If \
             you have not given the time yet, you do not need to."
            .to_owned(),
        Cancelled::TrialBySeller => {
            "You cancelled this trial before it started. The applicant gets \
             the whole fee back, and no payout comes from it."
                .to_owned()
        }
    };
    render(
        entry,
        format!("Your sold {noun} is cancelled: {}", sold.name()),
        format!(
            "{happened}\n\n{booking}\n\n{money_state}\n\n\
             Your sales: {web_url}/dashboard?view=sales\n",
            booking = sold.booking("The slot"),
        ),
    )
}

/// N2 — what a rank claim bought, told to the person who paid for it.
///
/// # The purchase that mailed nobody
///
/// Every other completed money fact in this product mails its counterparty: the sale (N4), the win
/// (N7), the refund's whole lifecycle (N8). The rank claim — the most common purchase here, taken
/// immediately, explicitly non-refundable — mailed no one. Its only trace in the product is the
/// board, and under D34 a claim buys ONE UTC day, so that trace is gone by the rollover.
///
/// # What it can say, and what it must not
///
/// `rank.claimed` carries the handle, the tag, this claim's amount, the day's running total and
/// whether this was the first claim. It does **not** carry a position, so this template does not
/// state one: the board is a live ranking and a number written into a mail is a number that was
/// true when it was sent. `todays_total` is stated instead, because that IS what decides placement
/// (D95 Q16 — claims on one board in one day accumulate) and it is a fact about the payer's own
/// spending rather than about everybody else's.
///
/// The expiry is said plainly. A purchase that ends in under twenty-four hours and cannot be
/// refunded is precisely the one where "you bought a thing" is not enough.
#[must_use]
pub fn rank_claimed(
    entry: &Entry,
    tag: &str,
    paid: Money,
    todays_total: Money,
    first_claim: bool,
    web_url: &str,
) -> Mail {
    // The two shapes are genuinely different purchases and reading the wrong one is confusing: a
    // top-up did not buy a position on a board the payer was absent from, it raised one they
    // already held. D95 Q16 is the ruling that makes the second sentence true.
    let standing = if first_claim {
        format!("You are on the {tag} board for today with {}.", money(paid))
    } else {
        format!(
            "That adds to what you had already claimed on {tag} today. You now have {} in total, which is the \
             figure the board ranks you by.",
            money(todays_total)
        )
    };
    render(
        entry,
        format!("Your {tag} claim is live: {}", money(paid)),
        format!(
            "{standing}\n\n\
             Rank on Ever Now is bought for one day at a time (UTC), so this placement ends at \
             midnight UTC and does not renew by itself. A claim is a purchase and not a bid: it \
             is not refunded if somebody outranks you.\n\n\
             The board: {web_url}/tag/{tag}\n\
             Your claims: {web_url}/dashboard?view=tags\n"
        ),
    )
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, Money, MoneyPosition, ReturnKind};

    use super::{Sold, contact_for_seller, outbid, render, sold, won};
    use crate::catalogue::{CATALOGUE, Entry, Role};

    fn entry_for(event_type: &str, role: Role) -> &'static Entry {
        crate::catalogue::entry(event_type, role).expect("an enabled entry")
    }

    fn charged() -> Money {
        Money::from_minor(10_500, Currency::Usd)
    }

    fn block(slot: &str) -> Sold<'_> {
        Sold {
            slot,
            pool_minutes: None,
        }
    }

    /// The fragments of the draft-review banner D101 lifted, each asserted
    /// absent on its own so a reworded revival that keeps any of them still trips.
    const LIFTED_BANNER_FRAGMENTS: [&str; 3] = [
        "Draft for owner review",
        "not yet legal advice",
        "do not launch payments",
    ];

    fn carries_lifted_banner(text: &str) -> bool {
        LIFTED_BANNER_FRAGMENTS
            .iter()
            .any(|fragment| text.contains(fragment))
    }

    /// D101 lifted the draft-review banner, so a money mail
    /// states its money and nothing after it. The money sentence is the control: the body
    /// demonstrably rendered the bid, so the absence is a fact about the template, not about an
    /// empty string.
    #[test]
    fn a_money_template_does_not_carry_the_lifted_draft_banner() {
        let mail = won(
            entry_for("time.slot_won", Role::Buyer),
            "maria",
            "a slot",
            charged(),
            false,
            "https://ever.test",
        );
        assert!(mail.body.contains("$105.00"), "{}", mail.body);
        assert!(!carries_lifted_banner(&mail.body), "{}", mail.body);
    }

    /// A template that states no money never carried the banner and still does not. Kept beside
    /// the money case so both sides of the line `mentions_money` draws are covered by the
    /// absence: a revival gated on the flag fails the test above, an unconditional one fails both.
    #[test]
    fn a_template_that_states_no_money_does_not_carry_the_lifted_banner() {
        let mail = contact_for_seller(
            entry_for("slot.contact_exchange_ready", Role::Seller),
            block("a slot"),
            "buyer@example.test",
            None,
            "https://ever.test",
        );
        assert!(mail.body.contains("buyer@example.test"), "{}", mail.body);
        assert!(!carries_lifted_banner(&mail.body), "{}", mail.body);
    }

    /// What "states money" means, decidably: a sum, or the word for the thing itself.
    ///
    /// `Entry::mentions_money` is documented as "states a sum of money **or a money outcome**", so
    /// a `'$'` alone under-reads it — N19 states an outcome (*"no money has moved either way"*)
    /// and quotes no figure. Deliberately NOT "payment": the contact-exchange mails say "your
    /// payment has settled" while stating no money terms at all, and D81's banner is for the
    /// surfaces that state the terms.
    const MONEY_MARKERS: [&str; 2] = ["$", "money"];

    fn states_money(body: &str) -> bool {
        MONEY_MARKERS.iter().any(|marker| body.contains(marker))
    }

    /// Renders one catalogue entry with money-shaped inputs available to it.
    ///
    /// Every entry goes through here so neither direction of the flag test can quietly skip a row:
    /// an entry with no case panics rather than passing.
    fn render_entry(entry: &Entry) -> super::Mail {
        render_entry_with_slot(entry, "a slot")
    }

    /// The same, with the slot line supplied — so a test can hand every template the string a
    /// REAL slot produces instead of the placeholder the flag tests are happy with.
    ///
    /// `"a slot"` is exactly the input that could never have caught the timestamp defect: it has
    /// no date in it, so every mail rendered through the tests above looked fine while the mail
    /// a buyer received did not.
    fn render_entry_with_slot(entry: &Entry, slot: &str) -> super::Mail {
        let line = MoneyPosition::Accepted.line(ReturnKind::Refund, charged());
        match (entry.event_type, entry.role) {
            ("time.slot_won", Role::Buyer) => {
                won(entry, "maria", slot, charged(), true, "https://ever.test")
            }
            ("time.slot_won", Role::Seller) => sold(entry, slot, charged(), "https://ever.test"),
            ("auction.bid_leading", Role::DisplacedBidder) => outbid(
                entry,
                "maria",
                &line,
                Some(Money::from_minor(12_000, Currency::Usd)),
                "https://ever.test",
            ),
            ("money.refund_started" | "money.refund_settled" | "money.refund_failed", _) => {
                super::refund(entry, "A refund", &line, "https://ever.test")
            }
            ("escrow.disputed", _) => super::appeal_opened(entry, block(slot), "https://ever.test"),
            ("escrow.resolved", role) => super::appeal_ruled(
                entry,
                block(slot),
                false,
                &super::no_refund_owed(role, charged()),
                "https://ever.test",
            ),
            ("slot.contact_exchange_ready", Role::Seller) => contact_for_seller(
                entry,
                block(slot),
                "buyer@example.test",
                Some("bob"),
                "https://ever.test",
            ),
            ("slot.contact_exchange_ready", Role::Buyer) => {
                super::contact_for_buyer(entry, "maria", block(slot), "https://ever.test")
            }
            ("slot.relay_message", role) => super::relay(
                entry,
                "maria",
                role,
                block(slot),
                "hello",
                "https://ever.test",
            ),
            ("trial.applied", _) => super::trial_requested(
                entry,
                "ana@acme.example",
                4,
                "https://ever.test/dashboard?view=sales",
            ),
            ("trial.approved", _) => super::trial_approved(
                entry,
                &super::TrialApproved {
                    seller: "maria",
                    hours: 4,
                    fee: charged(),
                    pay_by: "2026-09-05 09:21 UTC",
                    pay_url: "https://ever.test/pay/trial?application=01JTRIAL",
                    valid_days: Some(30),
                },
            ),
            ("trial.declined", _) => {
                super::trial_declined(entry, "maria", Some("We are full."), "https://ever.test")
            }
            ("gauzy.needs_credentials", _) => super::gauzy_needs_credentials(
                entry,
                "https://gauzy.example.test",
                true,
                "https://ever.test",
            ),
            // N10, both sides. The deadline passed here is a rendered stamp rather than a raw
            // RFC 3339 string, because `no_mail_puts_a_machine_timestamp_in_front_of_a_person`
            // is one of the four properties this dispatch feeds — and a template that printed the
            // wire format would be caught by it rather than by a reader.
            // N2. `first_claim: true` is the shape that names a sum on its own line; the top-up
            // shape names the day's total instead, and both are money sentences, so either would
            // satisfy the flag test. The first is rendered because it is the one a payer sees on
            // the purchase that creates their board row.
            ("rank.claimed", Role::Seller) => super::rank_claimed(
                entry,
                "marketing",
                charged(),
                charged(),
                true,
                "https://ever.test",
            ),
            ("time.slot_cancelled", Role::Buyer) => super::slot_cancelled_for_buyer(
                entry,
                "maria",
                block(slot),
                super::Cancelled::ByBuyer,
                &line,
                "https://ever.test",
            ),
            ("time.slot_cancelled", Role::Seller) => super::slot_cancelled_for_seller(
                entry,
                block(slot),
                super::Cancelled::ByBuyer,
                &MoneyPosition::Accepted.counterparty_refund_line(charged()),
                "https://ever.test",
            ),
            ("time.slot_ended", Role::Buyer) => super::block_ended_for_buyer(
                entry,
                "maria",
                slot,
                "Sunday 20 September at 15:00 UTC",
                "https://ever.test",
            ),
            ("time.slot_ended", Role::Seller) => {
                super::block_ended_for_seller(entry, slot, "Sunday 20 September at 15:00 UTC", true)
            }
            other => panic!("catalogue entry {other:?} has no case here"),
        }
    }

    /// The two instants the fan-out actually reads out of a `time.slot_won` payload.
    ///
    /// Copied from the mail a real buyer received, microseconds and all — the point of pinning
    /// the true input is that a tidied-up one (`...T09:21:00Z`) would hide the fractional second,
    /// which is the part that reads worst in an inbox.
    const RAW_START: &str = "2026-09-05T09:21:28.773166Z";
    const RAW_END: &str = "2026-09-05T10:21:28.773166Z";

    /// A machine's serialisation of an instant, wherever it appears in a string.
    ///
    /// It looks for the `T` joining a date to a time — `2026-09-05T09:21` — which is the one
    /// feature every RFC3339 instant has and no sentence a person writes does. Deliberately not a
    /// search for the two constants above: a template that formatted the start and passed the end
    /// through would still be a defect, and pinning the literals would call it a pass.
    fn carries_raw_instant(text: &str) -> bool {
        let b = text.as_bytes();
        (0..b.len()).any(|i| {
            b[i] == b'T'
                && i >= 1
                && b[i - 1].is_ascii_digit()
                && i + 3 < b.len()
                && b[i + 1].is_ascii_digit()
                && b[i + 2].is_ascii_digit()
                && b[i + 3] == b':'
        })
    }

    /// No mail puts a machine's timestamp in front of a person — subject or body, every template.
    ///
    /// A `slot_line` that concatenated two pre-serialised instants would put *"You won
    /// nora-hale's time — 2026-09-05T09:21:28.773166Z → 2026-09-05T10:21:28.773166Z"* in a buyer's
    /// subject line, and every other test in this module would stay green, because they all render
    /// with the placeholder `"a slot"`, which has no date in it to get wrong.
    ///
    /// So this one renders the whole catalogue over the string a REAL payload produces, and it
    /// carries both controls the absence needs: that the detector fires on the raw concatenation,
    /// and that the formatted window is genuinely present in the mails being searched.
    #[test]
    fn no_mail_puts_a_machine_timestamp_in_front_of_a_person() {
        let slot = super::slot_line(RAW_START, RAW_END);

        // Control one: the detector fires on the raw concatenation `slot_line` must never return. Without
        // this, a detector that matched nothing would make the loop below green over any string.
        assert!(
            carries_raw_instant(&format!("{RAW_START} → {RAW_END}")),
            "the detector no longer catches the concatenation this test exists for"
        );
        // Control two: what it returns now, pinned to the character. This is the same rule and
        // the same output as `apps/web/src/market/view.ts::slotRange`, whose own test pins
        // "2026-09-01 15:00–16:00 UTC" — the mail and the page format one slot one way.
        assert_eq!(slot, "2026-09-05 09:21–10:21 UTC");
        assert!(!carries_raw_instant(&slot));

        assert!(
            !CATALOGUE.is_empty(),
            "an empty catalogue would pass vacuously"
        );
        for entry in CATALOGUE {
            let mail = render_entry_with_slot(entry, &slot);
            // Control three, per entry: the mail was really rendered, so a clean subject is not
            // a clean empty string.
            assert!(
                !mail.subject.is_empty() && !mail.body.is_empty(),
                "{} rendered nothing, which is not an absence of a timestamp",
                entry.id
            );
            assert!(
                !carries_raw_instant(&mail.subject),
                "{} puts a raw instant in a subject line: {}",
                entry.id,
                mail.subject
            );
            assert!(
                !carries_raw_instant(&mail.body),
                "{} puts a raw instant in a body: {}",
                entry.id,
                mail.body
            );
        }
    }

    /// The mails that name a slot really do name it — the control for the test above.
    ///
    /// Without this, a template that stopped mentioning the slot at all would satisfy every
    /// assertion up there by having no timestamp to get wrong, which is the failure mode a gate
    /// on absence always has.
    #[test]
    fn the_mails_that_name_a_slot_still_name_it() {
        let slot = super::slot_line(RAW_START, RAW_END);
        let named: Vec<_> = CATALOGUE
            .iter()
            .map(|entry| (entry.id, render_entry_with_slot(entry, &slot)))
            .filter(|(_, mail)| mail.subject.contains(&slot) || mail.body.contains(&slot))
            .collect();
        assert!(
            named.len() >= 4,
            "only {} templates render the slot window; the absence test above is going green on \
             templates that stopped mentioning it",
            named.len()
        );
    }

    /// The catalogue flag and the copy must agree, in the direction that ships undeclared money:
    /// no entry may state money without declaring that it does. The flag once put D81's banner on
    /// the copy; since D101 lifted the banner it is the catalogue's record of
    /// which mails state money terms, and this test is what keeps that record honest.
    #[test]
    fn no_unflagged_template_states_money() {
        let unflagged: Vec<_> = CATALOGUE.iter().filter(|e| !e.mentions_money).collect();
        assert!(
            !unflagged.is_empty(),
            "no unflagged entries left — this test would pass vacuously, which is worse than \
             failing"
        );
        for entry in unflagged {
            let rendered = render_entry(entry);
            assert!(
                !states_money(&rendered.body),
                "{} states money without `mentions_money`: {}",
                entry.id,
                rendered.body
            );
        }
    }

    /// **The other direction**, which the module note claimed and nothing checked: a template that
    /// stopped stating money while its entry still claims it does would leave the flag lying about
    /// the copy, and — worse — would make the assertion above pass on a table whose flags had all
    /// been flipped to `true`.
    #[test]
    fn every_flagged_template_states_money() {
        let flagged: Vec<_> = CATALOGUE.iter().filter(|e| e.mentions_money).collect();
        assert!(
            !flagged.is_empty(),
            "no flagged entries left — vacuous, see above"
        );
        for entry in flagged {
            let rendered = render_entry(entry);
            assert!(
                states_money(&rendered.body),
                "{} declares `mentions_money` and states none: {}",
                entry.id,
                rendered.body
            );
        }
    }

    /// Every enabled entry, rendered, carries none of the lifted banner — flagged or not. The two
    /// flag tests above are the control: the same renders demonstrably produce money copy for the
    /// flagged rows, so this is not passing on empty bodies; the emptiness check is belt and braces.
    #[test]
    fn no_rendered_template_carries_the_lifted_draft_banner() {
        assert!(
            !CATALOGUE.is_empty(),
            "an empty catalogue would pass vacuously"
        );
        for entry in CATALOGUE {
            let rendered = render_entry(entry);
            assert!(
                !rendered.subject.is_empty() && !rendered.body.is_empty(),
                "{} rendered nothing, which is not an absence of the banner",
                entry.id
            );
            assert!(
                !carries_lifted_banner(&rendered.subject) && !carries_lifted_banner(&rendered.body),
                "{} carries the draft-review banner D101 lifted: {}",
                entry.id,
                rendered.body
            );
        }
    }

    /// The outbid mail says where the money is by quoting the position's own line, never by
    /// composing one — so the two must be byte-identical.
    #[test]
    fn the_outbid_mail_quotes_the_money_position_verbatim() {
        let line = MoneyPosition::Accepted.line(ReturnKind::Refund, charged());
        let mail = outbid(
            entry_for("auction.bid_leading", Role::DisplacedBidder),
            "maria",
            &line,
            Some(Money::from_minor(12_000, Currency::Usd)),
            "https://ever.test",
        );
        assert!(mail.body.contains(&line), "{}", mail.body);
        assert!(mail.body.contains("Bid $120.00 to retake"), "{}", mail.body);
        // The seller's page is linked at its `@` address, the one the site canonicalises to.
        assert!(
            mail.body
                .contains("The live market: https://ever.test/@maria\n"),
            "{}",
            mail.body
        );
    }

    /// D35 rides the buyer's win mail and does NOT ride the seller's
    /// sale mail — a seller is not the party being told nothing is warranted about the seller.
    ///
    /// Both directions, each the other's control: the seller's mail demonstrably renders (it
    /// quotes the sum), so the absence there is a fact about the template rather than about an
    /// empty body.
    #[test]
    fn the_buyers_win_mail_repeats_the_no_quality_warranty_and_the_sellers_does_not() {
        let won = won(
            entry_for("time.slot_won", Role::Buyer),
            "maria",
            "a slot",
            charged(),
            true,
            "https://ever.test",
        );
        assert!(
            won.body.contains("does not guarantee the quality"),
            "{}",
            won.body
        );
        // The pairing D35 requires: what is not guaranteed, beside what is.
        assert!(won.body.contains("get your money back"), "{}", won.body);
        let sold = sold(
            entry_for("time.slot_won", Role::Seller),
            "a slot",
            charged(),
            "https://ever.test",
        );
        assert!(sold.body.contains("$105.00"), "the control: {}", sold.body);
        assert!(!sold.body.contains("does not guarantee"), "{}", sold.body);
    }

    /// The seller's sale mail must NOT carry the buyer's contact: it fires at the close, and the
    /// close is not settlement (D86).
    #[test]
    fn the_sale_mail_promises_contact_later_and_carries_none() {
        let mail = sold(
            entry_for("time.slot_won", Role::Seller),
            "a slot",
            charged(),
            "https://ever.test",
        );
        assert!(!mail.body.contains('@'), "{}", mail.body);
        assert!(
            mail.body.contains("once their payment settles"),
            "{}",
            mail.body
        );
    }

    /// D86 consequence 6: no handle renders as a real state, never as an empty string.
    #[test]
    fn an_absent_handle_renders_as_a_state() {
        let with = contact_for_seller(
            entry_for("slot.contact_exchange_ready", Role::Seller),
            block("a slot"),
            "buyer@example.test",
            Some("bob"),
            "https://ever.test",
        );
        let without = contact_for_seller(
            entry_for("slot.contact_exchange_ready", Role::Seller),
            block("a slot"),
            "buyer@example.test",
            None,
            "https://ever.test",
        );
        assert!(
            with.body
                .contains("Their Ever Now profile: https://ever.test/@bob (@bob)"),
            "{}",
            with.body
        );
        assert!(
            without.body.contains("no Ever Now handle"),
            "{}",
            without.body
        );
        assert!(!without.body.contains("(@)"), "{}", without.body);
    }

    /// `render` still normalises the body's ending — and appends NOTHING after it.
    ///
    /// D101 lifted D81's banner, and the `\n— \n` separator that set it off from the last
    /// sentence is the banner's footprint, so its absence is asserted with the body pinned byte for byte: a revival that glues the banner
    /// back on — or its separator alone — fails here before it fails the fragment tests above. The
    /// entry is a money-flagged one on purpose, because that is the row a flag-gated revival would
    /// pick first.
    #[test]
    fn render_ends_the_body_in_one_newline_and_appends_nothing() {
        let entry = entry_for("time.slot_won", Role::Buyer);
        assert!(entry.mentions_money, "the control must be a money row");
        let mail = render(entry, "s".to_owned(), "no trailing newline".to_owned());
        assert_eq!(mail.body, "no trailing newline\n");
        assert!(!mail.body.contains("\n— \n"), "{}", mail.body);
        // A body that already ends in a newline is passed through untouched — no doubling, no
        // trailing separator.
        let already = render(entry, "s".to_owned(), "already ends\n".to_owned());
        assert_eq!(already.body, "already ends\n");
    }
}
