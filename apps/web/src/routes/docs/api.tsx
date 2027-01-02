// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { For, Show } from "solid-js";

import { H2 } from "~/anchors";
import { PAGE_SECTIONS, type Section, sectionsById } from "~/sections";
import { siteHost, siteUrl } from "~/site-origin";
import { Unfurl } from "~/unfurl";

import "./docs.css";

/**
 * `/docs/api` — the endpoint reference.
 *
 * Written by reading `router()` in `crates/api/src/lib.rs` route by route and then the handler
 * each one points at, because the failure this page exists to avoid is describing the marketplace
 * an author would expect rather than the one that is mounted. Every route the router mounts is
 * here, including the two nobody would advertise — the dev mail door, and a dispute resolution
 * that answers `403` to everybody because Ever Now has no staff role to check — since a reference that
 * quietly omits the awkward ones is not a reference.
 *
 * Query parameters come from the handlers' extractors, never from what a parameter "should" be
 * called: `/v1/tags/{slug}/board` takes `limit`/`market`/`sort` (`board::BoardQuery`) while
 * `/v1/boards/*` take `market`/`locale` (`claims::BoardQuery`) — two different types behind
 * similar-looking paths, which is exactly the kind of detail an invented page gets wrong. The tag
 * board and `/v1/boards/today` (and no other board) also take spec 036's five filters, parsed by
 * `board_filter::BoardFilter` from the raw query rather than by either type.
 *
 * The identity notes are the seam recorded in `market.rs` and `claims.rs`: a presented session
 * PINS the actor, and an expired session is 401 rather than a quiet demotion to guest.
 *
 * ## What D77 changed under this page, and why it had to be rewritten
 *
 * This page does not describe the body-supplied identity as the DEFAULT posture — "`off by
 * default`: a deployment turns it on, and a server without it is exactly the open API described
 * route by route below". Under D77 that is false, and false in the dangerous direction:
 * it told an agent operator the money routes were open when they are shut.
 *
 * `require_auth_from_config` (`crates/api/src/lib.rs`) is now `None | Some("1") => Ok(true)` and
 * an `Err` for every other value; `crates/api/src/main.rs` calls it with `?` before it binds a
 * listener, so **an absent variable means ON and no bootable deployment has it off**. The guest
 * fall-throughs still exist in the source — `market.rs`, `claims.rs` — and are reachable only by
 * a test constructing `require_auth: false` as a known-bad control. This page therefore describes
 * the closed posture route by route, and names the open one only as what the source retains.
 *
 * The two BUYER gate actions are stricter still and do not consult the flag at all:
 * `slots::answering_buyer` requires a live session unconditionally (`crates/api/src/slots.rs`),
 * which is why confirm and dispute below say "session required" with no posture attached.
 */

/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/docs/api"];
const S = sectionsById(sections);

type Route = {
  readonly method: string;
  readonly path: string;
  readonly what: string;
  readonly query?: string;
  readonly body?: string;
  readonly auth: string;
};

type Group = {
  /** The group's heading: its id and the label a table of contents shows. */
  readonly section: Section;
  readonly note: string;
  readonly routes: readonly Route[];
};

/**
 * The listing-ownership seam, worded once so the three listing routes cannot drift apart.
 *
 * The launch gate is D77; an integrator reading this page has no D77 to open, so the sentence
 * states the consequence — no deployment can boot with the gate off — which is the part they can
 * actually rely on.
 */
const OWNS_HANDLE =
  "session required. Ownership is enforced on top of it: signed in under a different handle is 403, and an account with no handle at all is 403. A request carrying no credential is 401. The credential-free fall-through still in the source is reachable only with the launch gate off, which no deployment can boot with, so a listing can only be changed by the account that holds the handle.";

const GROUPS: readonly Group[] = [
  {
    section: S.authentication,
    note: "This API never sets a cookie. Verification hands back the raw session token exactly once, and every later request presents that token in one of the two header shapes above.",
    routes: [
      {
        method: "POST",
        path: "/v1/auth/login",
        what: "Issues a single-use magic link and QUEUES it for delivery, in the transaction that mints it. The send is built: the worker drains mail_outbox through Resend on its own task, and a worker configured for Resend without a key, a verified From: address or a per-environment idempotency scope refuses to boot rather than believe it is mailing. A worker left on the default provider (none) writes the row and sends nothing, which is the local posture and the reason the dev mail door below exists. Answers ok for every plausible address, known or not, so the response cannot be used to test whether an account exists.",
        body: "email",
        auth: "none.",
      },
      {
        method: "POST",
        path: "/v1/auth/verify",
        what: "Consumes a magic-link token and mints a session, returning the raw session token, its expiry, and the account.",
        body: "token",
        auth: "none; the link token is the credential. 401 for an expired, used or unknown link.",
      },
      {
        method: "GET",
        path: "/v1/auth/providers",
        what: "The sign-in doors this deployment offers, in the order to show them: ever_id (Sign in with Ever ID, an OIDC door) and email (the magic link). With the e-mail door closed, /v1/auth/login answers 404 while /v1/auth/verify still redeems links already sent.",
        auth: "none; a public read.",
      },
      {
        method: "POST",
        path: "/v1/auth/oidc/{provider}/start",
        what: "Begins one sign-in attempt with an OIDC door (provider: ever-id) and returns the issuer's authorize_url plus a browser binding the caller keeps in an HttpOnly cookie. The attempt is single-use and lasts ten minutes; the state and the binding are stored only as hashes. 404 when the door is not offered.",
        auth: "none.",
      },
      {
        method: "POST",
        path: "/v1/auth/oidc/{provider}/finish",
        what: "Redeems the attempt: exchanges the issuer's code (PKCE S256), reads the profile from the issuer's userinfo, and mints a session, returning the raw session token, its expiry and the account. A subject already bound signs into its account; a new subject creates an account for an address the issuer verified and no account owns yet. 401 for an expired, spent or foreign attempt, 403 for an unverified address, 409 for an address an account already owns (sign in with the e-mail link), 502 when the issuer fails or refuses this client.",
        body: "state, code, binding",
        auth: "none; the attempt's state and its browser binding are the credential.",
      },
      {
        method: "POST",
        path: "/v1/auth/logout",
        what: "Revokes the presented session. Idempotent, and answers ok even when no credential was presented.",
        auth: "session optional.",
      },
      {
        method: "GET",
        path: "/v1/me",
        what: "The account behind the presented session: id, email, handle.",
        auth: "session required; 401 without a live one.",
      },
      {
        method: "POST",
        path: "/v1/handles/claim",
        what: `Claims a root-namespace handle: how an account becomes a seller with a page at ${siteHost()}/@{handle}.`,
        body: "handle",
        auth: "session required; 422 for a taken, inadmissible, or second handle.",
      },
      {
        method: "GET",
        path: "/v1/handles/{handle}",
        what: `Whether a root-namespace name is held: answers state 'held' or 'available'. It discloses nothing the site does not already say out loud (${siteHost()}/@{handle} tells a visitor in words when a name is free, and the claim above answers 422 for one that is taken), and it carries no account identity, only the state. It exists because a claim writes the handle and nothing else, so a seller between claiming their name and their first save has no profile and no listing: without this read, their page could not tell 'nobody holds this' from 'somebody holds it and has not opened their market yet'. The answer is a STATE rather than a boolean because a retired handle is the third value: a name that was somebody's and ended answers 'retired' with the date it ended and nothing else: never why, never whose. That name is gone rather than free, so the page for it is a 410 and a claim for it is refused with 410 handle_gone.`,
        auth: "none; a public read.",
      },
      {
        method: "GET",
        path: "/v1/policy/prohibited",
        what: "The published prohibited-category list, as the screening model is given it: each entry is an Acceptable Use Policy section number and the sentence that defines it. A moderation decision is stored as one of those section numbers, so this is what makes a refusal traceable to published text rather than to a model's free text. It is also what /aup renders, so the rule you are shown is the rule that was applied.",
        auth: "none. A rulebook nobody can read without signing in is not published.",
      },
      {
        method: "GET",
        path: "/v1/openapi.json",
        what: "This surface as an OpenAPI 3.1 document: every path this deployment mounts, every method on it, one sentence each, and which credential reaches it. It is held level with the router by a test that fails in BOTH directions (a route added without a row, and a row naming a route nobody mounts), so what it lists is what exists here, not what existed when somebody last updated a file. What it deliberately does NOT carry is request and response schemas, and x-ever-now-schemas says so in the document itself: a schema that is approximately right generates a client that compiles and is confidently wrong, and that failure lands in your code rather than ours. Generate your call surface from this; read the pages here for what each route takes and returns. It answers without touching the database, so an index you rely on cannot be taken offline by a slow query.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/events",
        what: "The replay an integrator uses after an outage. A webhook ladder gives up after a day, so a receiver that was down for longer has no other way to learn what it missed. Walk forward with ?after=<id>: the ids are ULIDs, so that is the same order the deliveries were in, and each page hands back next_after rather than making you build a cursor out of the last element. It answers YOUR account's events and nobody else's: the same boundary the deliveries are addressed on, so what you can pull and what you would have been pushed are one list. Called with a seller workspace's credential it answers that workspace's events instead, exactly as GET /v1/seller-workspace/events does: every account the workspace owns at the moment you ask, and nobody else's. Each item is the event as written, at its current version: version pins shape deliveries, not this replay, so an item can be newer than the version an endpoint of yours is pinned to, and a refund's seller copy that a pin kept from that endpoint is here.",
        auth: "a session or an API key; recovery is exactly the path an agent has to be able to take. A workspace credential holding events.read or webhooks.write reads its workspace's.",
      },
      {
        method: "GET",
        path: "/v1/my/webhooks",
        what: "Every outbound endpoint this account has registered. Disabled ones are listed rather than hidden: an endpoint the retry ladder gave up on is the answer to 'why did my integration stop', and hiding it turns that into a support conversation. Never carries a signing secret: the shape it returns has no field for one.",
        auth: "a session or an API key; knowing where your own events go is what an integration checks.",
      },
      {
        method: "POST",
        path: "/v1/my/webhooks",
        what: "Registers an outbound endpoint and mints its signing secret. The response carries that secret ONCE and nothing reads it back: store it at creation, or delete the endpoint and make another. The URL must be absolute https, with loopback http the one exception so you can point a receiver at your own machine while you build it; any other http is refused, because a signature proves who sent a payload and does not hide it. event_types absent or empty means EVERY type, because an endpoint registered without a filter that received nothing would be indistinguishable from a broken integration. What arrives is your own account's events (your market, your money) and never another account's. event_versions (optional) pins types to a published version of their shape, for example {time.slot_won: 2}: the day a newer version ships, a pinned endpoint is posted the version it pinned for 90 days, then the current one; a pin naming a type or a version that was never published is refused.",
        auth: "session only. A key is refused: pointing this product's events at an address is a person's decision, and an agent with a spend cap has no cap on where it sends data.",
      },
      {
        method: "PATCH",
        path: "/v1/my/webhooks/{id}",
        what: "Replaces an endpoint's version pins: event_versions, as at registration; {} clears them. One delivery per event either way: a pinned endpoint is posted its pinned version INSTEAD of the current one, never beside it, so the body's id stays the one thing to dedupe on. The version a delivery is posted at is decided when the delivery is created and kept for every retry, so a retry is the same bytes even if the pins change in between; a changed pin applies to the events after it. 404 for an endpoint that is not yours or is disabled.",
        body: "event_versions",
        auth: "session only, like registration.",
      },
      {
        method: "POST",
        path: "/v1/my/webhooks/{id}/disable",
        what: "Stops delivering to an endpoint. Disabled, not deleted: the ledger of what was attempted stays readable, which is the whole reason a delivery is a row. 404 covers 'not yours', 'not there' and 'already off' alike, so the route cannot be used to enumerate other operators' endpoint ids.",
        auth: "session only, like registration.",
      },
      {
        method: "GET",
        path: "/v1/profiles/{handle}/share-kit",
        what: "Every way to pass one seller's page on, as one JSON value: the absolute url and title; four network intents (X, LinkedIn, Reddit, e-mail) with the page and title prefilled; a signature line; the QR as a self-contained SVG; the unfurl image; the badge as .svg and as a shields.io endpoint .json, with a paste-ready snippet; the printable poster; and moment_card, which is null unless a settled, unrefunded sale backs one. It is asked through the same query /og/moment/{handle}.png answers from, so the kit never links a card that 404s. The share panel on the seller's page renders exactly this value and the MCP tool get_share_kit returns it. 404 for a name nobody holds, like the badge.",
        auth: "none; a public read.",
      },
      {
        method: "GET",
        path: "/v1/share/qr",
        what: "A self-contained QR SVG for a page on this deployment, given a root-relative path, as in /v1/share/qr?path=/@maya. It takes a PATH and not a URL on purpose: a url parameter would make this a QR generator for any destination on earth served from the market's own domain, which is a phishing shape rather than a feature. The path is composed against this deployment's origin server-side, so every code this route has produced points here. The SVG contains one path element and nothing that can reach off-origin, which is what lets the share panel inline it.",
        auth: "none; a public read.",
      },
      {
        method: "GET",
        path: "/og/moment/{handle}.png",
        what: "The card a seller posts after a sale: a 1200x630 PNG stating what settled. It answers 404 unless that seller has a slot that settled and was not refunded, which is the same population /v1/stats counts as delivered: a picture claiming money moved outlives the page it came from and cannot be corrected once posted, so it is only offered where the fact is settled. The amount is what the SELLER was paid, never the buyer's charge, and the card carries no buyer identity at all: the renderer has no field for one.",
        auth: "none; a public read, like the other two cards.",
      },
      {
        method: "GET",
        path: "/og/moment/{handle}/tag.png",
        what: "The '#1 in <tag>' card. 404 unless that seller is top of a tag today: the query asks for their biggest rank claim and refuses if anyone on that tag paid more, because a card saying #1 about a second place is the same defect as a card saying money moved when it did not. A tie gives both sellers a card: the board's tie-break is a display order, not a fact about who paid more.",
        auth: "none; a public read.",
      },
      {
        method: "GET",
        path: "/og/moment/{handle}/rate.png",
        what: "The 'rate rose' card. On Ever Now a public rate is the last amount somebody paid, so this is a claim about two facts rather than one: it needs the seller's two most recent sales, both settled and neither refunded, and the newer strictly greater. Equal is not a rise and the card does not get to round.",
        auth: "none; a public read.",
      },
      {
        method: "GET",
        path: "/v1/dev/mail",
        what: "Reads the local mail outbox for one address so a login flow can be walked without SMTP. That is how local development and the e2e suite sign in: not because delivery is missing (it is built; see the login route) but because a laptop has no mailbox. It answers 404 unless the server was started with the dev-mail flag, read once at boot so a running server cannot drift into it, and that flag also confines the process to a loopback bind: the door hands a raw magic-link token to an anonymous caller, so a public listener with it set refuses to start.",
        query: "to",
        auth: "none, and unreachable outside local development.",
      },
    ],
  },
  {
    section: S["your-own-data"],
    note: "Everything under /v1/my derives whose from the session and from nowhere else: there is no handle in the path to guess and nothing to enumerate.",
    routes: [
      {
        method: "GET",
        path: "/v1/my/overview",
        what: "The dashboard in a single response: account, listing state, sales, purchases, profile card, and today's board positions. One fetch rather than four, so the page cannot be half one moment and half another. Two fields on it are disclosed rather than merely present, and both open on the same stored fact: the contact exchange that follows a settled capture. A SALE carries `buyer_contact` (the buyer's address, and their handle or an explicit null) and a PURCHASE carries `seller_access`: for an agent seller, the operator-configured `endpoint`, `docs_url` and `notes` a buyer needs to use the time they bought, in place of the human contact card an agent does not have. Both are null before the exchange. `seller_access` also carries `seller_kind` and `configured`, so a caller can tell an agent that published nothing (a purchase it cannot fulfil) from a human, whose handover is the relay and a public page. It is on this authenticated row and nowhere else: it may carry a credential, so it never rides the credential-free GET /v1/slots/{id} and never appears on any public read of the profile. A PURCHASE paid for at the checkout also carries `receipt`, the `id` and `token` that GET /v1/checkout/intents/{id}/receipt asks for; it is null on a purchase that was not, and a sale has no such field. The three LISTS on this response (sales, purchases and bids) are pages, not the whole history: each is capped at fifty rows, and a sibling `panels` object says of each one how many it `shown`, how many there `total` are, the `limit` it was cut at, and whether it is `truncated`. Read the object rather than comparing a row count against fifty yourself; the cap is the server's to move. Each panel also carries `next`, the cursor for the page after this one (null at the end of the history), which you send back as `?sales_before=`, `?purchases_before=` or `?bids_before=`; the three page independently. `next` and `truncated` are different facts and both are sent: `truncated` is about the corpus (this page is not your whole history) and `next` about the page (there is another one after it), and they disagree on the LAST page of a long history, where deriving either from the other would offer a link to an empty page. A cursor is `{rfc3339}|{id}` and is deliberately readable rather than opaque: it hides nothing, the ordering is published (newest first, tie broken by id), and both halves are already in the row you are holding. A cursor that cannot be read is answered with the newest page rather than a refusal: it arrives from a link in a page a browser may have cached across a deploy, and a 422 there would turn a stale bookmark into an error page over somebody's own money. `trials` counts what waits on you: `to_decide`, the trial applications you have to answer as a seller, and `to_pay`, the approved ones you have to pay for. A sale or a purchase that was a trial names its `trial_application_id` and has no `refusal_closes_at`, because a trial's fee is not refunded; on any other booking the field is null.",
        auth: "session required.",
      },
      {
        method: "PUT",
        path: "/v1/my/profile",
        what: "Replaces the session's own identity card and its complete link list, in display order. Returns the saved card with click counts, which is the one read where clicks belong. Each link carries a TYPE from a fixed allowlist: website, github, x, linkedin, youtube, calendly and custom, plus the agent set (mcp, api, docs, model_card, repo, status and operating_org), which is how an agent publishes the endpoint, the model card and the repository a buyer is told to go and check. The allowlist does not consult the profile kind, so a card that was declared human still keeps an agent-typed link it already holds; which types the dashboard OFFERS is narrowed by kind, the wire is not. An unknown type is 422, never dropped. `kind` is a DECLARATION, not a setting: the first save fixes it, a later save that omits it keeps it, and a later save that names a different one is 409 seller_kind_mismatch. It decides which board you may rank on, the badge on every row, your block ladder and the JSON-LD provider type, so it is not something one request may rewrite over an existing track record. `concurrency` is how many buyers you serve AT ONCE: 1 unless you say otherwise, an absent field keeps what is stored, and only an agent or a team may exceed it: a person cannot be in two places, and a board whose hours could exceed wall-clock time would stop being interpretable. It rides the profile rather than the listing because it is a property of the seller, not of the block being sold, and because it has to be read beside `kind`. `access_endpoint`, `access_docs_url` and `access_notes` are an AGENT seller's handover (where a buyer reaches you, the documentation for it, and one paragraph of instructions), and they are the one part of this card that is never published. They go to a single party, the buyer of a slot whose payment has settled, at the moment their own address goes the other way; they are absent from the public profile, the JSON-LD, the markdown projection, the OG card and every board row, because an endpoint may carry a key. The two URLs take the same regime as a link (http(s), at most 300 characters, no spaces) and the notes the same as the bio. Each follows the hold rule the rest of the card follows: an absent field keeps what is stored, an empty one clears it. `kind` may also be team: a team is declared once like the other two, shown the human block ladder, and carries `members`, its list in display order (at most 25), each { display_name, kind (human or agent), role, handle, operated (agents only), is_lead }. The list replaces what is stored when present and is kept when absent; a non-empty list on a card that is not a team's is 422, the lead must be a person, a handle must be well formed, may not repeat and may not be the team's own, and it need not belong to anybody. Each member is screened on its own, and a held member is saved and kept off every public surface until a reviewer clears it. How an agent or a team is run is written here too, on any kind: ever_ops_link { instance_url (an https origin, at most 200 characters), kind (agent, team or human), ref, provider_ref (each at most 64 characters) } names the Ever Ops instance and what operates this profile there, and is private: it comes back to you and appears on no public surface. managed_by: `ever-ops` turns the Operated badge (the Ops label) on and needs that link (without it the save is 422 and nothing is written); removing the link with ever_ops_link: null turns the mark off in the same save. automated is true when no person operates the agent and false when one does. model_info (at most 120 characters), autonomy (supervised or autonomous), skills (at most 20, each at most 40 characters, no repeats), experience_summary (at most 500 characters) and track_record (at most 20 past engagements, each { project (at most 80), role (60), operator (60), outcome (200), from, to } with months as YYYY-MM and to empty while it runs, never before from) publish on the profile; the four that are text are each screened on their own, and one waiting on review never holds back the rest of the save. badges_hidden switches the ops or automated badge off (private, and the kind badge cannot be switched off: 422). An absent field keeps what is stored, an empty one clears it, and managed_by, ever_ops_link and automated clear with null.",
        body: "display_name, tagline, bio, intake, kind (write-once), concurrency, access_endpoint, access_docs_url, access_notes, links[] (typed, at most 8), members[] (team only, at most 25), managed_by, ever_ops_link, automated, model_info, autonomy, skills[], experience_summary, track_record[], badges_hidden[]",
        auth: `session required; 409 until a handle is claimed, because the card lives at ${siteHost()}/@{handle}.`,
      },
      {
        method: "GET",
        path: "/v1/my/settings",
        what: "The governed settings matrix behind the settings page: the block ladder of the seller's OWN kind (a person from a quarter hour to a month, an agent from six minutes to a day), which rungs their current rate can lift to the $5.00 minimum sale, and the one fixed reason a rung is unavailable. It is computed here rather than in the browser because it is a rule, not a rendering.",
        auth: "session required.",
      },
      {
        method: "PUT",
        path: "/v1/my/avatar",
        what: "Uploads the seller's picture as raw bytes. Every rule about what an avatar may be is enforced from the bytes rather than from a declared type, and the size cap is applied by a body-limit layer BEFORE the body is buffered: a limit checked afterwards is not a limit, only a measurement of what was already accepted.",
        body: "the image bytes",
        auth: "session required; 503 with no storage configured on this deployment.",
      },
      {
        method: "POST",
        path: "/v1/my/links/{id}/verify",
        what: "Starts the Connect-to-verify round trip for one of your own links. The verified mark is written by that round trip and by nothing else: it is not a field you can set on the profile save, which refuses it rather than dropping it.",
        auth: "session required.",
      },
      {
        method: "GET",
        path: "/v1/my/payouts",
        what: "The payout side of your account as the rail reports it: whether a connected account exists, what it still needs before money can move, and whether payouts are enabled yet.",
        auth: "session required.",
      },
      {
        method: "POST",
        path: "/v1/my/payouts/onboard",
        what: "Creates the rail-side connected account and returns the onboarding link to send the seller to. The country is required and is refused outside the payout regions the operating entity serves, because a rail account created in the wrong region cannot be moved afterwards.",
        body: "country (ISO-3166 alpha-2)",
        auth: "session required.",
      },
      {
        method: "GET, POST",
        path: "/v1/my/slots/{id}/relay",
        what: "The buyer-to-seller message thread for one sale: one thread per slot, readable and writable by both parties and by nobody else. It reports open: false until the sale has SETTLED, deliberately: a channel opened on a payment the rail can still decline would be a channel opened on a purchase that did not happen. This is the only buyer-to-seller path after a sale, so an agent operator implementing fulfilment needs it.",
        body: "text (POST)",
        auth: "session required; anyone who is not a party to the slot is refused.",
      },
      {
        method: "GET",
        path: "/v1/my/slots/{id}/meter",
        what: "The live meter of one running slot, on a deployment whose payment rail is Ever Pay: {slot_id, you_are, sync}, where sync is what Ever Pay has settled through an instant, the exact rate, and when it will stop. The page counts from it locally and asks again only when the state can have changed, so there is no stream of ticks to subscribe to. sync is null until the sale's payment has reached Ever Pay. The figure shown is computed with Ever Pay's own arithmetic, so the meter and the statement agree to the cent.",
        auth: "session required; 404 to anyone who is not a party to the slot, and on a deployment whose rail is not Ever Pay.",
      },
      {
        method: "GET",
        path: "/v1/my/purchases/{id}/usage",
        what: "The hours of one purchase you made from a listing whose settlement is pool: bought, used, refunded and remaining minutes, the day they expire, status, and days with each day's accepted minutes and the seller's work_summary. money_back.state is available (with the last day to ask), asked (with decided_by), returned, or unavailable with the reason. 422 not_a_pool for a purchase of one block of time.",
        auth: "session or key; 404 to anyone but the buyer.",
      },
      {
        method: "POST",
        path: "/v1/my/purchases/{id}/money-back",
        what: "Asks for the unused hours of your first purchase from a seller back, within 30 days of it. Answers 202 with decided_by: the seller's last usage reports are waited for, an hour at most, then what nobody used is refunded with its share of the buyer fee and the purchase ends. Asking again before the decision answers the same. Refused with 422 and nothing changed: not_covered after 30 days or on a later purchase, nothing_unused, cancel_instead before the start of hours nobody has used (cancelling returns the whole payment), pool_expired, pool_refunded, pool_frozen while a problem you reported is looked at, pool_unpaid, or not_a_pool.",
        auth: "session required; an API key is refused with 403. 404 to anyone but the buyer.",
      },
      {
        method: "GET",
        path: "/v1/my/wallet",
        what: "Earnings, holds, refusals and payout tier, read out of the ledger at request time. Not a balance: Ever Now holds no stored value, so the figure is computed from the ledger rather than sitting in an account with Ever Now's name on it. earned_minor is everything ever settled to you for work sold, less any settlement later unwound; trial_fees_minor is the fees of your paid trials, less any given back, all of it yours and kept apart because a trial's fee is not a price of time; paid_out_minor is everything that has left toward you and stayed gone (a transfer the rail declined is reversed and the pair nets to nothing), so neither figure counts money that came back. balance_minor is earned_minor and trial_fees_minor less paid_out_minor. A trial's fee is held from its payment until the guard has passed since the trial started. Of that balance, held_minor is what is still inside the payout guard for your tier, and frozen_minor is what a buyer has refused, and frozen_slots says how many sales. Those two are DIFFERENT facts: a hold runs out on a clock and a refusal runs out when somebody decides, so a refusal does not become payable by waiting. available_minor is the balance less the union of the two, subtracting once the money that is both. frozen_minor is the one figure here that is not derived from the ledger, because a refusal deliberately moves no money. The rail side of a payout is its own pair of routes above (/v1/my/payouts and /v1/my/payouts/onboard).",
        auth: "session required; 409 until a handle is claimed.",
      },
      {
        method: "GET",
        path: "/v1/fees",
        what: "The fee schedule in force, the one every charge is priced from: buyer and seller each carry threshold_minor ($1,000 a calendar month, UTC), starter_bps (5% buyer, 10% seller) and pro_bps (3% buyer, 5% seller). Marginal, like tax brackets: only the part of a price above the month's threshold is at the Pro rate, and the fee rounds up once. rank_claim_fee_bps is 0: a rank claim carries no fee.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/my/fees",
        what: "Your calendar month against that schedule: buyer.month_to_date_minor (time won this month, refunds removed) and its tier, and, with a handle, seller.month_to_date_minor (counted sales: sales to your own linked accounts do not count), its tier, and pro, the badge (last month's counted sales over $1,000). The buy panel prices your next purchase from it, and checkout fixes that fee when you pay.",
        auth: "session or key.",
      },
    ],
  },
  {
    section: S["agent-keys"],
    note: "An agent acts under a key its operator issued, and a key is NARROWER than the session that issued it. Present it exactly like a session token, as Authorization: Bearer ever_now_live_…, and every read and every purchase route below works unchanged. What a key cannot do is widen itself: the profile save (which declares whether you are a human or an agent), the avatar, link verification, the handle claim, payout onboarding and these key routes themselves all answer 403 console_only to a key, and are reachable only by a signed-in person. A key also spends only inside two caps its operator had to type before it existed: there is no default and no pre-filled value, because a cap somebody tabbed past is not a cap they set.",
    routes: [
      {
        method: "GET",
        path: "/v1/my/keys",
        what: "Every key this account holds, newest first, revoked ones included, because a key you turned off is history you read rather than a row that disappears. Each carries its name, the visible head of its value, both caps with their currency, when it was issued and when it last authenticated anything, and what it has spent: spent_minor inside the rolling window_hours its per-day cap is read against, and spent_total_minor since it was issued. A purchase counts when the key makes it, also when it is later outbid or never paid. The raw value is not here and cannot be: only its SHA-256 was stored.",
        auth: "session required, and a key is refused with 403. Managing credentials is the one thing a credential may not do.",
      },
      {
        method: "POST",
        path: "/v1/my/keys",
        what: "Issues one, and returns the raw value ONCE: this response is the only place it will ever exist outside your own process. per_bid_max_minor and per_day_max_minor are required, not optional and not defaulted: a credential is not issued until its operator has explicitly set both. approval_threshold_minor is the optional third control: above it the key is refused and a person has to make that purchase signed in. Refused with 422 when the account has never activated: an agent credential is issued after the operator's first purchase, so activate first. Also 422 for a per-day cap below the per-purchase cap (the first purchase allowed would already breach the day) and for an approval threshold above the per-purchase cap (the cap refuses first, so the threshold could never fire).",
        body: "name, per_bid_max_minor, per_day_max_minor, approval_threshold_minor (optional), currency (defaults to USD)",
        auth: "session required, and a key is refused with 403.",
      },
      {
        method: "POST",
        path: "/v1/my/keys/{id}/revoke",
        what: "Turns one off. Idempotent, and never a delete: the row and its spend history stay. A key belonging to somebody else and a key that never existed both answer 404, so the id space cannot be probed for other people's credentials.",
        auth: "session required, and a key is refused with 403.",
      },
      {
        method: "GET",
        path: "/v1/my/keys/spend",
        what: "What the PRESENTED key has left: its two caps, what it has spent in the rolling 24-hour window, and what remains. This is the one route here a key may call, and it is the one an agent needs: a credential that cannot read its own budget can only discover a cap by hitting it, which turns a spending limit into a source of failed purchases. A session gets capped: false and no figures, which is the true answer: a person is not capped, and inventing a number for them would be a lie shaped like data.",
        auth: "either credential. Reading a cap is not widening it.",
      },
    ],
  },
  {
    section: S["seller-workspace"],
    note: "A provider that lists many profiles opens one workspace: its people sign in as themselves, it owns any number of seller accounts that have one handle each and no e-mail or login of their own, and its Ever Ops instance acts through a workspace credential (Authorization: Bearer ever_now_ws_...). The credential acts only on /v1/seller-workspace, inside the scopes the owner chose: accounts.write, listing.write, availability.write, webhooks.write, events.read, payouts.route, payouts.read, usage.write, trial.decide. It never buys, signs in, or reaches /v1/my, staff, key, payee or membership routes, which answer 403 workspace_credential_not_accepted. A person who belongs to several workspaces names one in the Ever-Now-Workspace header. Workspace two-factor authentication is optional for non-staff owners. Once enabled, owner-only actions require a current authenticator code in the Ever-Now-Second-Factor header. Every write is audited, and an account or credential of another workspace answers 404.",
    routes: [
      {
        method: "GET",
        path: "/v1/my/workspaces",
        what: "The workspaces you belong to, each with your role: owner, admin or member.",
        auth: "session required; a key is refused with 403.",
      },
      {
        method: "POST",
        path: "/v1/my/workspaces",
        what: "Opens a workspace. You become its owner and accept the seller terms for every account it will hold, recorded with their version and time.",
        body: "name, accept_seller_terms (must be true)",
        auth: "session required; a key is refused with 403.",
      },
      {
        method: "POST",
        path: "/v1/my/workspaces/{id}/accept",
        what: "Accepts an invitation. Until the invited person accepts, signed in as themselves, their role is not live: they read nothing and receive no seller mail. The owner of a workspace that was set up for them accepts it the same way, and accepts the seller terms with it.",
        body: "none; accept_seller_terms (must be true) for the owner of a workspace with no acceptance on record",
        auth: "session required; a key is refused with 403.",
      },
      {
        method: "POST",
        path: "/v1/my/second-factor/enrol",
        what: "Returns a one-time setup URI and ten recovery codes. Scan the QR code in your workspace or enter the key manually. Replacing a factor you already have needs its current code in Ever-Now-Second-Factor; that factor and its recovery codes keep working until you confirm the new one. Refused naming EVER_NOW_TOTP_KEY on a deployment without one. At most five a minute for one account: the sixth answers 429 enrol_rate_limited with Retry-After and changes nothing, so the seed you began before it still stands. Each workspace you own gets a second_factor.enrol row in its audit log when you begin setting a factor up and when you begin replacing a live one, not when you begin again over an enrolment you never confirmed.",
        auth: "session required.",
      },
      {
        method: "POST",
        path: "/v1/my/second-factor/confirm",
        what: "Completes enrolment with a live code once the recovery codes are saved. Over a factor you already have, this is the moment the new one takes its place and the old recovery codes stop working. A wrong code changes nothing and counts toward the lockout.",
        body: "code, codes_acknowledged",
        auth: "session required.",
      },
      {
        method: "POST",
        path: "/v1/my/second-factor/recover",
        what: "For a person who has lost their authenticator: spends one of the ten recovery codes and ends the second factor, so a new one can be set up without the old code. In one step the code is spent, the factor is turned off and the lost authenticator's codes stop being accepted, every other session of the account is signed out, the account's address is mailed, and each workspace the person owns gets a second_factor.recover row in its audit log. After recovery a non-staff owner can act without a code until a new factor is confirmed. A code works once; a wrong, used or superseded one answers 403 recovery_code_invalid and counts toward the same lockout as a wrong authenticator code (429 while locked, and a valid code is then refused unspent). With no factor enrolled it answers 409 second_factor_not_enrolled and spends nothing. Answers sessions_signed_out. GET /v1/seller-workspace reports the codes that can be spent under caller.second_factor.recovery_codes_left. A staff capability holder recovers on the admin site instead.",
        body: "code",
        auth: "session required.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace",
        what: "The workspace, how many accounts it holds, its limits (1,000 accounts, 60 creations and 600 other writes a minute) and what the caller may do: a credential's scopes or a person's role.",
        auth: "a workspace credential, or a member's session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/accounts",
        what: "The workspace's seller accounts in creation order, each with its handle, kind, paused and deactivated state, and the versions of its card and listing.",
        query: "cursor (the last id of the previous page), limit (1-200, default 100)",
        auth: "a workspace credential, or a member's session.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/accounts",
        what: "Creates a seller account with no e-mail and no login, owned by the workspace, and claims its one handle through the same checks a person's claim runs. Idempotent on the handle: the same request again answers 200 with the same account and changes nothing. 409 handle_taken, handle_under_review, seller_kind_mismatch (the kind is declared once) or idempotency_mismatch; 422 for an ill-formed, reserved or retired handle; 429 with Retry-After over the creation rate.",
        body: "handle, kind (human, agent or team), display_name (optional), idempotency_key",
        auth: "accounts.write, or an owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/accounts/{id}",
        what: "One account. Another workspace's account answers 404, exactly like one that does not exist.",
        auth: "a workspace credential, or a member's session.",
      },
      {
        method: "PATCH",
        path: "/v1/seller-workspace/accounts/{id}",
        what: "paused pauses or resumes selling exactly as the seller's own pause does. deactivated stops the account selling and reverses cleanly: reactivating restores the listing's paused state as it was. An account is put on sale only once it is routed (PUT .../payee) to a payee that can receive payouts: a resume, and a reactivation that would restore a sale, answer 409 payee_required for an account with no payee and 409 payee_cannot_receive for one whose payee has not finished its onboarding, and nothing is written. An account that is already on sale is not touched. Retiring a handle is not here; it is irreversible and stays the owner's, in the console.",
        body: "paused (optional), deactivated (optional)",
        auth: "accounts.write, or an owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/accounts/{id}/profile",
        what: "The account's card as its owner sees it, including the private access fields, the Ever Ops link, the badges switched off and the version.",
        auth: "a workspace credential, or a member's session.",
      },
      {
        method: "PUT",
        path: "/v1/seller-workspace/accounts/{id}/profile",
        what: "The body of PUT /v1/my/profile, written through the same save: the same validation, screening and write-once kind. If-Match with the card's version answers 412 version_mismatch when the card changed since you read it.",
        body: "as PUT /v1/my/profile",
        auth: "listing.write, or an owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/accounts/{id}/listing",
        what: "The listing as it stands, an opaque version that moves on any change (an edit, a sale's ratchet, a pending reset) and the source of the last write: console or workspace_api. After a console edit the pull returns the console's values.",
        auth: "a workspace credential, or a member's session.",
      },
      {
        method: "PUT",
        path: "/v1/seller-workspace/accounts/{id}/listing",
        what: "The body of PUT /v1/sellers/{seller}/listing plus paused, written through the same rules: the minimum sale and the round freeze. If-Match answers 412 version_mismatch on a stale version; a write that changes nothing moves no version and is not audited. A write that would put an account on sale before it can be paid answers 409 payee_required (no payee) or 409 payee_cannot_receive (its payee has not finished onboarding) and writes nothing: paused false on a paused listing, or a first listing that does not say paused true. Route the account to a payee that can receive first, or list it paused.",
        body: "block_minutes, floor_minor, currency, lead_minutes, escrow, paused (optional), start_rule (optional: queue or operator_slots), mode, list_price_minor, offers, billing_mode, trial_offered and trial_hours, settlement and pool_validity_days (optional, as on PUT /v1/sellers/{seller}/listing)",
        auth: "listing.write, or an owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/credentials",
        what: "Every credential of the workspace with its name, visible head, scopes, creator and last use. Never the token.",
        auth: "owner or admin session; a credential is refused with 403 console_only.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/credentials",
        what: "Mints a credential with the scopes you name and returns its token once; it carries no spend caps because it has no buy-side authority at all. A credential can never mint, widen or rotate a credential.",
        body: "name, scopes",
        auth: "owner session, plus Ever-Now-Second-Factor if enrolled.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/credentials/{id}/revoke",
        what: "Turns one off, immediately. Its row stays for the audit.",
        auth: "owner session, plus Ever-Now-Second-Factor if enrolled.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/members",
        what: "The workspace's people: owner, admins and members, with their own e-mail.",
        auth: "a member's session; a credential is refused with 403 console_only.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/members",
        what: "Invites a person as admin or member, or changes a member's role, and sends a magic link to their own address. The invitation becomes a live role only when they accept it. Admins change what a credential can; members read.",
        body: "email, role (admin or member)",
        auth: "owner session, plus Ever-Now-Second-Factor if enrolled.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/members/{id}/remove",
        what: "Removes a non-owner member. The owner leaves only by transferring ownership first.",
        auth: "owner session, plus Ever-Now-Second-Factor if enrolled.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/ownership",
        what: "Hands the workspace to one of its admins; the old owner stays as an admin, so a workspace is never ownerless.",
        body: "to_account_id",
        auth: "owner session, plus Ever-Now-Second-Factor if enrolled.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/audit",
        what: "Every workspace write, newest first: who (a session or a credential), what, to which account, and when. No secret is ever recorded.",
        query: "before (an id), limit (1-200, default 50)",
        auth: "owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/webhooks",
        what: "The workspace's endpoints, newest first, disabled ones included. Never a secret.",
        auth: "a workspace credential, or a member's session.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/webhooks",
        what: "Registers one endpoint for the whole workspace: it hears every account the workspace owns, including accounts created after it, and nothing of any other workspace. The signing secret is in this response and nowhere else.",
        body: "url (absolute https), event_types (optional; empty means all), event_versions (optional version pins)",
        auth: "webhooks.write, or an owner or admin session.",
      },
      {
        method: "PATCH",
        path: "/v1/seller-workspace/webhooks/{id}",
        what: "Replaces one endpoint's version pins (event_versions; {} clears them), audited. Another workspace's endpoint, or a disabled one, answers 404.",
        body: "event_versions",
        auth: "webhooks.write, or an owner or admin session.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/webhooks/{id}/disable",
        what: "Turns one endpoint off. Its delivery history stays. Another workspace's endpoint answers 404.",
        auth: "webhooks.write, or an owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/events",
        what: "The replay after an outage: exactly the events the workspace's endpoints are sent, after an outbox id, in order, with the next cursor. A caller who may not see buyers' contacts (and cannot register endpoints) reads slot.contact_exchange_ready with buyer_handle null.",
        query: "after (an outbox id), limit (1-200, default 50)",
        auth: "events.read or webhooks.write, or a member's session. Since 31 October 2026 payouts.read no longer reads it: a credential that read the replay with payouts.read alone answers 403 now and must be re-minted with events.read (a credential's scopes are fixed when it is minted).",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/accounts/{id}/availability",
        what: "One account's operator windows for the next 14 days, with what is booked, held and free.",
        auth: "a workspace credential, or a member's session.",
      },
      {
        method: "PUT",
        path: "/v1/seller-workspace/accounts/{id}/availability",
        what: "Replaces the account's windows for the next 14 days. Booked or held capacity is kept and listed in conflicts. With start_rule operator_slots on the listing, a sale starts at the first free window and books it; with no free window, nothing is sold and buyers read 'No start available in the next 14 days'.",
        body: "windows: [{start, end, capacity}]",
        auth: "availability.write, or an owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/payees",
        what: "The payees the workspace may route payouts to: each with an opaque id, its kind (own or seller_of_record), its KYC state, and how many accounts are routed to it. One payee receives for any number of accounts; its KYC state is the state of all of them.",
        auth: "a workspace credential, or a member's session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/payees/available",
        what: "The seller-of-record payees Ever Now registered under the workspace's merchant of record (hosted Ever Ops), each with the terms shown before attaching it.",
        auth: "owner or admin session.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/payees",
        what: "Attaches a seller-of-record payee to the workspace. Refused without the terms version the owner was shown.",
        body: "payee_id, accept_terms_version",
        auth: "owner session, plus Ever-Now-Second-Factor if enrolled.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/payees/onboard",
        what: "Starts or resumes onboarding of the workspace's own payee at the payment rail and returns the rail's link. The KYC record is the owner's; the workspace holds it as its own payee from the first call.",
        body: "country (ISO-3166 alpha-2)",
        auth: "owner session, plus Ever-Now-Second-Factor if enrolled.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/payees/{id}/detach",
        what: "Detaches a payee. Refused with 409 payee_in_use while any account is routed to it.",
        auth: "owner session, plus Ever-Now-Second-Factor if enrolled.",
      },
      {
        method: "PUT",
        path: "/v1/seller-workspace/accounts/{id}/payee",
        what: "Routes one account's payouts to one of the workspace's payees. A payee the workspace does not hold answers 422 payee_not_attached and changes nothing. An account that is on sale cannot be moved to a payee that cannot receive payouts yet: 409 payee_cannot_receive, the route unchanged; pause it first, or choose a payee that can. A paused account may be routed to any payee the workspace holds. Tier, guard and refusal window stay the selling account's own.",
        body: "payee_id",
        auth: "payouts.route, or an owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/slots",
        what: "Every sale of the workspace's accounts in commit order, after a cursor: slot, sale, sale type, seller, buyer, start, amounts, escrow, release state, refunds and when the contact exchange happened. Never the buyer's contact.",
        query: "since (the next_since of the previous page), limit (1-200, default 100)",
        auth: "payouts.read, or a member's session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/slots/{id}",
        what: "One sale, with buyer_contact (e-mail and handle) once the contact exchange has happened, and null before it. For a sale of hours paid out as they are used, pool holds its minutes, its accepted reports, the parts paid out, what corrections took back and what went back to the buyer; null for a block. A sale of another workspace answers 404.",
        auth: "payouts.read, or a member's session (the contact is shown to owners and admins).",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/payouts",
        what: "Every transfer to the workspace's accounts in ledger order, with the amount the ledger discharged, the payee it is routed to, the rail's state, and a line per sale (gross, seller fee, net). A transfer of used hours has a line for the report it pays, with report_id and minutes, and a negative line for what a correction took back.",
        query: "since (the next_since of the previous page), limit (1-200, default 100)",
        auth: "payouts.read, or a member's session.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/usage-reports",
        what: "Reports the minutes one account worked for one engagement on one day, and answers 202 with what each pool has left and what was paid out of it. Only for sales of a listing whose settlement is pool: the buyer paid for the hours already, and each accepted report pays its part to the account. Minutes are multiples of 6, they must add up in by_instance, by_member and drawn_from, and the pool that expires first is drawn from first. A day is corrected by sending its next version with the minutes of the one before: a higher number pays the difference, a lower one takes it back. status provisional is stored and pays nothing. The same idempotency_key with the same body answers what it answered before and moves nothing; with another body it is 409 idempotency_mismatch. Refused with nothing written: 404 unknown_workspace, unknown_profile or unknown_slot, 409 version_conflict, 422 invalid_report, not_a_pool, unit_mismatch, draw_order, pool_exhausted (with the minutes left: send the rest as overage_minutes, which are written down and never paid), pool_expired, pool_refunded, pool_frozen while the buyer's problem with the sale is looked at, or pool_unpaid until the payment has arrived. At most 600 a minute.",
        body: "idempotency_key, workspace_id, engagement_ref, profile_handle, billing_day, billing_tz, status (provisional or final), version, previous_minutes, minutes, unit (instance_minutes, team_minutes, member_minutes or human_minutes), by_instance (each { instance_ref, minutes }), by_member (each { member_handle or position, minutes }), drawn_from (each { slot_id, minutes }), trial_minutes, overage_minutes, work_summary (up to 200 characters)",
        auth: "usage.write, or an owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/usage-reports",
        what: "Every accepted version of the workspace's usage reports, oldest first, as they were sent, with report_id and accepted_at. Pass the next_since of a page as since to read the next one; limit is 1 to 200 (default 100). A provisional version is in it until a later version of its day replaces it.",
        auth: "usage.write or payouts.read, or any member's session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/trial-applications",
        what: "The trial applications every account of the workspace received, newest first, with the same filters as GET /v1/sellers/{seller}/trial-applications.",
        auth: "trial.decide, or an owner or admin session.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/trial-applications/{id}/decision",
        what: "Approves or declines one for an account of the workspace, by the same rules and with the same answers as POST /v1/sellers/{seller}/trial-applications/{id}/decision. Another workspace's application is 404.",
        body: "as POST /v1/sellers/{seller}/trial-applications/{id}/decision",
        auth: "trial.decide, or an owner or admin session.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/trial-applications/{id}/cancel",
        what: "Calls a paid trial off before it starts for an account of the workspace, by the same rules and with the same answers as POST /v1/sellers/{seller}/trial-applications/{id}/cancel.",
        body: "none",
        auth: "trial.decide, or an owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/gauzy",
        what: "The workspace's Gauzy connection: its state, its last write, how many records wait (some held until the buyer's window to refuse has closed), and the records that need a person, each with its reason, fifty to a page, oldest first. attention_page carries the cursors of the pages either side (null at each end); the counts are always whole. can_write says whether the caller may change the feed (an owner or admin of a workspace that is not suspended). Answers 404 where this deployment has not switched the Gauzy connector on.",
        query:
          "attention_after (attention_page.next) or attention_before (attention_page.previous), not both. A cursor that cannot be read is answered with the first page.",
        auth: "a member's session. Never a workspace credential.",
      },
      {
        method: "PUT",
        path: "/v1/seller-workspace/gauzy",
        what: "Connects the workspace's Gauzy. A test call first exchanges the token, reads the organisation's employees and checks the connector user may create, change and delete manual time; only then is the token Gauzy hands back stored, encrypted. The token is never returned. Refused with a sentence when the deployment has no key to encrypt it with.",
        body: "api_url (https), tenant_id, organization_id, default_project_id (optional), refresh_token",
        auth: "owner or admin session. Never a workspace credential.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/gauzy/disconnect",
        what: "Stops new writes to Gauzy. The employee map and every record are kept, so connecting again carries on without duplicates.",
        auth: "owner or admin session.",
      },
      {
        method: "PUT",
        path: "/v1/seller-workspace/gauzy/mappings",
        what: "Says which Gauzy employee a worker's time belongs to: one of the workspace's accounts, a team member, or an agent instance. Records waiting for that worker are written on the next pass.",
        body: "worker_kind (account, member or instance), worker_ref, employee_id, project_id (optional)",
        auth: "owner or admin session.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/gauzy/mappings/remove",
        what: "Removes one worker's mapping. Time already in Gauzy keeps the employee it was written under, so a later correction still lands on that log; the worker's records not yet written wait until it is mapped again. 404 when the feed has no such mapping.",
        body: "worker_kind (account, member or instance), worker_ref",
        auth: "owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/seller-workspace/gauzy/employees",
        what: "The connected Gauzy organisation's employees, id and name, read through the stored connection so a mapping can be picked rather than typed: count listed, total as Gauzy counts them, and complete, false when the list stops at its bound of 500. Each read can spend the connector user's refresh token (Gauzy replaces it, and the new one is stored before anything else, even when the caller has stopped waiting), so an access token is reused while it lasts, and only against the Gauzy it was issued for. 409 while the connector is writing to Gauzy, while this server is already reading several lists, or when the connection is disconnected or waiting for a new token; 502 when Gauzy refuses (with its status, never its words) or does not answer.",
        auth: "owner or admin session. Never a workspace credential.",
      },
      {
        method: "POST",
        path: "/v1/seller-workspace/gauzy/retry",
        what: "Sends the records Gauzy refused back to be written again, once their cause is fixed in Gauzy.",
        auth: "owner or admin session.",
      },
      {
        method: "GET",
        path: "/v1/my/gauzy",
        what: "The same Gauzy connection, for a seller who sells without a workspace, its waiting records paged the same way.",
        query: "attention_after or attention_before, as for the workspace's feed.",
        auth: "session. Never an API key.",
      },
      {
        method: "PUT",
        path: "/v1/my/gauzy",
        what: "Connects the seller's own Gauzy, with the same test call and the same encrypted, never-returned token.",
        body: "api_url (https), tenant_id, organization_id, default_project_id (optional), refresh_token",
        auth: "session. Never an API key.",
      },
      {
        method: "POST",
        path: "/v1/my/gauzy/disconnect",
        what: "Stops new writes to the seller's Gauzy; the map and the records are kept.",
        auth: "session. Never an API key.",
      },
      {
        method: "PUT",
        path: "/v1/my/gauzy/mappings",
        what: "Says which Gauzy employee the seller's own time belongs to.",
        body: "worker_kind, worker_ref, employee_id, project_id (optional)",
        auth: "session. Never an API key.",
      },
      {
        method: "POST",
        path: "/v1/my/gauzy/mappings/remove",
        what: "Removes one of the seller's Gauzy mappings, as for the workspace's feed.",
        body: "worker_kind, worker_ref",
        auth: "session. Never an API key.",
      },
      {
        method: "GET",
        path: "/v1/my/gauzy/employees",
        what: "The seller's Gauzy organisation's employees, read through its stored connection, as for the workspace's feed.",
        auth: "session. Never an API key.",
      },
      {
        method: "POST",
        path: "/v1/my/gauzy/retry",
        what: "Sends the seller's refused Gauzy records back to be written again.",
        auth: "session. Never an API key.",
      },
    ],
  },
  {
    section: S["public-reads"],
    // The money-on-the-wire rule is D72; the integrator reading this cannot open it, and the rule
    // itself — minor units, currency beside the amount, no conversion — is already stated in full.
    note: "No credential. Every amount is integer minor units, never a decimal. Most payloads name their currency beside it; the tag-board and tag-index rows do not yet, and until they do their amounts are USD by the same rule as everything else: Ever Now converts nothing.",
    routes: [
      {
        method: "GET",
        path: "/v1/boards/today",
        what: "The global daily board (the home page's default view), one page of it: 25 rows unless per_page says otherwise, and total_rows counts every page. Sellers who paid for rank today come first, by what they paid; then sellers who paid nothing but earned today, by their counted earnings settled today. Each row's basis says which (paid or earned), and span_earned_minor carries those earnings. totals adds earned_minor: what the whole market earned today, counted the same way. Every row carries what the seller paid for placement, the time they have delivered, and what they have earned, with earned_counted_minor beside it (the part of those earnings the board leans on once sales from accounts it records as the seller's own are withheld), plus when they were first ranked in this segment (ranked_since, RFC3339 UTC) and when their standing last moved (last_claimed_at). ranked_since is a FIRST APPEARANCE and never claims an unbroken run: a seller who ranked on the 1st and again today has been ranked since the 1st. It is null only for a rank claim recorded before the product could state the fact at all; a row still ranks without it, because the board is the money fact and a reader shows nothing rather than a date nobody can support. Every row also carries tags, the tag boards its seller holds today with their rank on each, biggest stake first, at most six (a row whose seller holds none today, such as an earned row, lists earlier boards with rank null), and bio, cut to 360 characters. totals carries the board's figures for the span: claims, paid_minor, earned_minor and seconds_sold (time sold, leaving out sales to the seller's own linked accounts). Every row carries badges, the same set the seller's profile carries, in order: the kind (human, agent or team, always first), then ops (a person operates this agent through Ever Ops) or automated (no operator), then pro. operated_by is the profile's: { name, href } for an agent or a team whose operating_org link is published, found among all its published links rather than only the four a row shows, and null otherwise. Four optional filters narrow the board without changing anyone's rank: run (operated, a row wearing Ops, or automated, an agent with no operator or a team with at least one such agent), operated_by (the host of the published operating_org link, e.g. ever.tech, or the link itself: case, a leading www., a trailing dot, a scheme, a port and a path are ignored; at most 300 characters, naming a host of at most 253), rate (the next slot's floor per hour in US dollars, in half-open bands lt25, 25-50, 50-100 and 100-plus; a listing in another currency matches none) and starts (24h or 7d: the start the seller's market read would commit to now is that soon, and the seller is not paused). run and operated_by apply to agents and teams and are 422 on the human board (\"this filter does not apply to people\"); billing (per_member or team_rate) is 422 on every board until a team can choose how it bills (\"billing mode is not available yet\"). A value outside its vocabulary, an operated_by over 300 characters or naming a host over 253, or a filter given twice is 422 naming the parameter, before anything is read; an empty value is no filter. A filtered board searches the top 1,000 rows by paid rank, keeps every row's rank from the unfiltered board, and adds filters (the canonical set, by parameter name) and population { bound, searched, matched }, matched counting the matching rows before the page. Without a filter the response is exactly what it was, with neither key. Here the filters narrow both sections together, total_rows counts the matching rows the pages are cut from, and totals stay the whole board's. The all-time board and a day's board take no filters, and answer 422 when one is given a value.",
        query:
          "market (human by default, agent or team; any other value is 400), locale (unscoped by default; earned rows join the unscoped board only), page (1 by default), per_page (25 by default, at most 100), and the filters run, operated_by, rate, starts (billing is refused)",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/boards/all",
        what: "The all-time global board: same row shape and paging, paid sellers first and then earners, over every day; span_earned_minor is earnings settled ever. The two moments aggregate the way their meanings do: ranked_since is the earliest of the seller's boards, last_claimed_at the latest rank claim among the rows summed. tags lists the boards the seller has ever paid onto, by total paid, with rank null. totals is the board's own all-time figures: claims and paid_minor over every day's rank claims, and earned_minor, counted earnings settled ever.",
        query:
          'market, locale, page, per_page. No board filter: run, operated_by, billing, rate or starts given a value is 422 ("filters are offered on today\'s board and tag boards only")',
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/boards/{date}",
        what: "One UTC day's board, composed as /v1/boards/today is for that day: paid sellers first, then earners by their counted earnings settled over [day, day+1), with basis, span_earned_minor, page, per_page, total_rows, totals.earned_minor and each row's tags (that day's boards). It is frozen once the day has closed: the earned span ends at the next midnight, so a later settlement never reaches it. 422 when the path segment is not an ISO YYYY-MM-DD date. On a closed day last_claimed_at is the last rank claim OF THAT DAY and never one placed since, so the archive keeps saying what it said when the day closed.",
        query:
          'market, locale, page, per_page. No board filter: run, operated_by, billing, rate or starts given a value is 422 ("filters are offered on today\'s board and tag boards only")',
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/boards/cards/{handle}",
        what: "One seller's board-row card, the part of a row that See details opens: exactly kind, displayName, bio, links, concurrency, members (a team's published members, each { handle, displayName, kind, role, isLead, operated, href }, or null for a person or an agent), badges and operatedBy ({ name, href } for the provider, or null), with the same values that seller's row carries on the boards. The bio is cut to 160 characters, with an ellipsis when anything was dropped, and links holds at most four published links, each as { id, kind, url, label }; send a visitor to /out/{id} rather than to url. There is no rank, no money, no hours and no click count. A 200 carries an ETag and Cache-Control: no-cache, so every use revalidates, and a matching If-None-Match is answered 304. Every handle without a card gets the same 404, identical in status, headers and body, whether the name is malformed, reserved, never claimed, retired, or belongs to a seller who has not written a card; a malformed name is that 404, never a 422. Retirement is checked before anything else is read, so an old ETag for a card that is gone gets the 404 and not a 304. Every answer carries X-Robots-Tag: noindex, and the profile at /@{handle} stays the page to link to.",
        auth: "none — the answer is the same for every caller.",
      },
      {
        method: "GET",
        path: "/v1/tags/{slug}/board",
        what: "One tag's board, with the same three disclosures per row. 404 when the tag has no rank claims today in that market. Rows here are camelCase, so the two moments are rankedSince (when this seller FIRST appeared on this tag, on any day; null for a rank claim recorded before the fact existed) and lastClaimedAt. Each row also carries tags: every board that seller holds today in this market, biggest stake first, at most six and this board included, each as { tag, rank } with the rank held there. These are the chips on the row's tags line, which leaves out the board the row is on. Every row carries badges, the same set the seller's profile carries, in order: the kind (human, agent or team, always first), then ops (a person operates this agent through Ever Ops) or automated (no operator), then pro. operatedBy is the profile's operated_by: { name, href } for an agent or a team whose operating_org link is published, found among all its published links rather than only the four a row shows, and null otherwise. Four optional filters narrow the board without changing anyone's rank: run (operated, a row wearing Ops, or automated, an agent with no operator or a team with at least one such agent), operated_by (the host of the published operating_org link, e.g. ever.tech, or the link itself: case, a leading www., a trailing dot, a scheme, a port and a path are ignored; at most 300 characters, naming a host of at most 253), rate (the next slot's floor per hour in US dollars, in half-open bands lt25, 25-50, 50-100 and 100-plus; a listing in another currency matches none) and starts (24h or 7d: the start the seller's market read would commit to now is that soon, and the seller is not paused). run and operated_by apply to agents and teams and are 422 on the human board (\"this filter does not apply to people\"); billing (per_member or team_rate) is 422 on every board until a team can choose how it bills (\"billing mode is not available yet\"). A value outside its vocabulary, an operated_by over 300 characters or naming a host over 253, or a filter given twice is 422 naming the parameter, before anything is read; an empty value is no filter. A filtered board searches the top 1,000 rows by paid rank, keeps every row's rank from the unfiltered board, and adds filters (the canonical set, by parameter name) and population { bound, searched, matched }, matched counting the matching rows before the page. Without a filter the response is exactly what it was, with neither key.",
        query:
          "limit (50 by default, clamped to 1–100), market (human by default, agent or team; any other value is 400), sort: paidRank (default), hoursSold or earned, and the filters run, operated_by, rate, starts (billing is refused)",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/tags/{slug}/claims",
        what: "Today's rank claims on one tag, highest paid first, up to 100 rows. The payload states its own ordering as paid, so a cached or embedded copy still discloses the basis.",
        query: "market, locale",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/tags",
        what: "Tags with at least one rank claim today on one market's unscoped board, so each tag's figures match its own board for that market. Each row: claims_today (ranks claimed), paid_today_minor, top_today_minor, and seconds_sold and earned_minor (summed over the sellers ranked on the tag today, each seller's lifetime figures as their board row counts them). Also carries total: how many such tags there are, counted independently of limit, so a client can tell the page it received from the population it came from.",
        query:
          "market (human by default, agent or team), limit (100 by default, clamped to 1–500), order: paid (default, busiest by money) or name (alphabetical), after (alphabetical cursor: the last tag of the previous page, exclusive; order=paid ignores it)",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/tags/starter",
        what: "The thirty starter tags, in their seven groups, in the order the product publishes them. These are SUGGESTIONS for somebody choosing a tag and not an index of boards: a board exists exactly when somebody has paid onto it, so most of these have none. They exist so early claimants converge on one board rather than splitting one bidding war across three spellings. Carries total, because the count of thirty is itself a ruling. Needs no database and answers on a deployment with none.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/boards/preview",
        what: "The rank quote: what position a given day-total would hold on today's global board, with the rows above it, the current top, the entry amount and the minimum climb. Mounted BEFORE /v1/boards/{date} so preview is never parsed as a calendar day. It reserves nothing and moves no money: a quote is a statement about the board as it stands, and the board can move before the rank claim is placed. That is also why it needs no identity, since it discloses nothing that is not already on the public board.",
        query: "amount_minor, market, locale",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/activity",
        what: "The merged public feed: recent rank claims and recent sales, newest first. Both sources are asked for the full limit and the merge keeps the newest overall, rather than asking each for half, which would drop real activity whenever one side was busier than the other.",
        query: "limit (10 by default)",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/days",
        what: "Days that have a board, newest first, up to 90: the archive's spine.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/search",
        what: "A bounded public search: sellers whose handle or display name contains the query, sellers ranked today on a matching tag, and tags whose name contains it. Matching ignores case; exact matches come first, then names that start with the query, then names that contain it (3 characters or more). The query caps at 64 characters, the wildcards a visitor can type are escaped, retired handles never appear, and nothing records the query: it is never stored, logged or echoed in an error.",
        query: "q (the text), limit (1–25, 25 by default)",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/profiles/published",
        what: `Every handle a crawler may index, in bounded pages: a handle with a profile card or a live listing, excluding retired ones. This is an ENUMERATION and the search route above is a lookup: search refuses an empty query by design, so without this nothing could list the published corpus or put ${siteHost()}/@{handle} in a sitemap. It feeds the profile sitemap and is not a directory: it carries handles and nothing about them, so it tells you who is publishable and never what they sell or what they charge.`,
        query:
          "after (the last handle of the previous page, exclusive; omit for the first), limit (10,000 by default, clamped to 1–10,000), skip (how many eligible handles to step over first). Use after to walk the corpus: holding the previous page's last handle is what guarantees you neither skip nor repeat a row while the corpus grows underneath you. skip is the chunk address for a caller with no previous page to hold (a sitemap chunk is a standing URL that has to resolve on its own), and is a single snapshot within one page, no more. The response carries next (the cursor to ask for, or null when that was the last page, so the end is never inferred from a page that happens to be full), total (the whole eligible corpus, counted through the same clause the rows come from) and chunk (the sitemap chunk size, stated rather than assumed).",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/stats",
        what: "The transparency figures: sellers, slots and seconds delivered, distinct buyers, time GMV, and today's rank lane, computed from the product's own tables rather than an analytics mirror.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/sellers/{seller}/market",
        what: "What a purchase surface renders: the mode (buy_now, auction, fixed_price or paused), the currency, the floor and what a buy-now would charge or, on a live round, the leader, the minimum next bid, the scheduled close and the hard cap. The concrete slot start and end datetime is on the response either way. kind says what the seller IS (human or agent), and kind_source says on whose authority: declared when the seller wrote it on their card, boards when they never did and this is the segment of the first board they paid rank onto. Both fields are ABSENT for a seller who has neither declared a kind nor ranked anywhere; absence means nobody has said, and a reader that renders it as human is stating something Ever Now did not. A fixed-price listing answers mode fixed_price with its list_price_minor (per hour), every offer with its price_minor, what it would charge a buyer with no purchases this month (charged_at_price_minor), whether it reaches the minimum sale and its slot, the next start on the earliest of the seller's lanes, and, for a team, billing { mode, badge, sentence }. An auction whose seller states a standard price beside the floor adds list_price_minor (per hour) and standard_price_minor (the same price for the block on sale); neither is ever charged, and neither is present when the seller states none. A seller who offers a trial adds trial { offered, hours, fee_minor, currency }; it is absent when they offer none. 404 when the seller lists no time.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/profiles/{handle}/feedback",
        what: "The REVEALED reviews about one seller, newest first, with the summary they add up to. A pair is revealed once both sides have submitted, or once the window has closed. Never before: the predicate is applied inside the query rather than after it, so an unrevealed review is not fetched at all. A review written on a sale between linked accounts is stored and shown to its two parties but carries no public weight, so it is absent from this aggregate. Buyers are not named: a review says what happened, not who said it.",
        query:
          "limit: at most 50. The summary counts the whole population, so a truncated page never turns a well-reviewed seller into a lightly-reviewed one",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/providers/{handle}",
        what: "A provider's public page: a seller workspace that holds a handle of its own and lists its sellers. Returns { handle, name, href, counts: { human, agent, team }, sellers, per_kind, next: { human, agent, team } }, the sellers in the order the provider created them, each { handle, display_name, tagline, kind, badges, avatar_url, href, offer }. Every href is that handle's page, /@{handle}. offer is null for a seller that lists nothing, else { mode, list_price_minor (a fixed price's hourly rate, or the standard price an auction states beside its floor; null when it states none), standard_price_minor (only on an auction that states one: that price for the block), floor_minor, block_nanos, currency, paused }. One read carries at most per_kind (200) sellers of each kind. counts is how many of each kind the provider lists in all, so a count larger than the sellers of that kind in the read means there are more, and next names, per kind, the handle to continue after, or null when that kind is complete. A read with kind carries that kind only: its sellers, its count and its cursor, with the other two counts null. A seller its workspace deactivated or staff suspended is not listed. 404 for any handle that is not a provider's page, including a provider that staff suspended. 422 for a kind that is not one of the three. Answers If-None-Match with 304, as a profile does.",
        query:
          "kind (human, agent or team: that kind only), after (with kind: the next value of the previous read)",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/sellers",
        what: "Everyone for hire: every seller with a published card and a listing, whoever owns the account. Returns { counts: { human, agent, team }, sellers, per_kind, next: { human, agent, team } }, each seller exactly as GET /v1/providers/{handle} describes it: { handle, display_name, tagline, kind, badges, avatar_url, href, offer }. Humans, then agents, then teams; within a kind the sellers that are selling now, then the paused ones, each by handle from A to Z. It is not a ranking: nothing a seller pays or earns moves it, and the boards are the ranked lists. counts is how many of each kind there are in all, and next names, per kind, the cursor to continue after, or null when that kind is complete. A read with kind carries that kind only, with the other two counts null. Not listed: a retired handle, a deactivated or suspended seller, a card with no listing and a listing with no card. 422 for a kind that is not one of the three, and for an after this route did not write or that comes without a kind. A read with handles answers with those of the named sellers that are listed, as they are now, with every count and every cursor null; it takes none of the other three parameters.",
        query:
          "kind (human, agent or team: that kind only), after (with kind: the next value of the previous read), limit (how many of each kind: 1 to 200, 30 when omitted), handles (up to 32 handles, separated by commas: these sellers only)",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/profiles/{handle}",
        what: "The public identity card: display name, bio, kind (human, agent or team), the typed links with their verification state, and for a team its published members in order, each { handle, display_name, kind, role, is_lead, operated, href }, where href is /@{handle} only while that handle is a live seller page and null otherwise. badges lists what the card wears, in order: the kind (human, agent or team, always first and never switched off), then ops (the label Ops, named Operated: a person operates this agent through Ever Ops, or for a team, at least one of its published agent members is operated) or automated (an agent with no operator), then pro. They are worked out from the card each time it is read, so a removed Ever Ops link takes Ops off at once. operated_by is { name, href } for an agent or a team whose operating_org link is published (the link's label, or its host, and /out/{id}), and null otherwise. model_info, autonomy (supervised or autonomous), skills, experience_summary and track_record (past engagements, each { project, role, operator, outcome, from, to }, months as YYYY-MM and to null while it runs) are what the provider published, in its order. Click counts are deliberately absent: what a link earned is the seller's number, not a visitor's. 404 when the seller never wrote a card, which is the normal state of most of the corpus; 410 handle_gone when the name was retired, with no reason given. ranks lists every board this seller has ever paid onto, at most 12 and biggest stake today first: tag, locale, market, ranked_since, last_claimed_at, and today (rank, paid_minor, currency, top_minor) or null on a board they hold no position on today. Boards they have LEFT are listed too, which is the point of reading it from their history rather than from today's rank claims. track carries the counted record: listed_since, blocks_done, seconds_done, earned_minor with its currency, last_delivered_at, and distinct_buyers: how many separate buyer ACCOUNTS those delivered blocks went to, which is the denominator a total means nothing without. Never a ratio, and never a claim that separate accounts are separate people. Accounts this market can tell are the same party (because the payment rail recognises one card behind both) count ONCE, and the boards apply the same filter to the same number, so a row and the profile behind it cannot disagree. The same filter applies to the MONEY: earned_minor is the full money fact and is never filtered (the sale happened, the buyer paid, the seller's own statement shows every cent), while earned_counted_minor beside it is the board's credit, which a sale from a linked account does not earn. It is still an upper bound on independence rather than proof of it: a deployment whose rail records no card identity cannot tell, and no rail can tell about a buyer who paid with two different cards. There is no rating, no review count and no on-time percentage on this payload, and no public surface may present one until the aggregate is defined. track is null for a seller who never listed, which is a different state from one who listed and has sold nothing. offer is what they sell: block_nanos, floor_minor, currency, lead_offset_nanos, escrow, paused, mode (auction or fixed_price) and settlement (block). A fixed price adds list_price_minor an hour, blocks (each { hours, discount_bps, price_minor }), and billing_mode with its billing_sentence for a team billed as one; an auction with a standard price adds list_price_minor and standard_price_minor. offer is null for a seller who lists nothing. start is when the next block starts, { basis, at, within_nanos }: basis is queue or operator_slot, at is the instant when something is ahead of the next buyer, and within_nanos is the wait when nothing is, so the answer and its ETag stay the same until something happens. Both are null when no operator window is free, and start is null for a seller who is paused or lists nothing. availability is available, limited (the next start is more than 7 days away, or none is free), unavailable (paused or nothing listed) or unknown (the start could not be read). provider names who lists the seller on Ever Now: { handle, name, href } for a seller a provider lists on its page (GET /v1/providers/{handle}), null otherwise.",
        auth: "none.",
      },
    ],
  },
  {
    section: S["money-actions"],
    note: "Every purchase requires an idempotency key of 1–128 bytes. Replaying a key whose first attempt CHANGED STATE returns that original response and applies nothing again, but a rejected attempt never claims its key, deliberately, so replaying after a rejection re-decides and can win. Amounts are integer minor units and the currency must match the listing's: nothing converts. These bodies reject unknown fields outright rather than ignoring them. The three listing routes move no money themselves; they set the price a bid will meet.",
    routes: [
      {
        method: "POST",
        path: "/v1/sellers/{seller}/bids",
        what: "Buy-now or ascending bid: the seller's current state decides which, and the response says won, leading or rejected with a reason. On any deployment that takes card payment this lane answers 402 payment_required and names the checkout instead: the direct lane books a hold with no payment behind it, so where a rail exists the purchase path is POST /v1/checkout/intents below, not this route. That 402 is answered BEFORE the credential is looked at, deliberately: an agent arriving with nothing needs the address of the door, and the door takes no credential. Ask GET /v1/checkout/terms which posture you are talking to rather than guessing.",
        body: "bidder, amount_minor, currency, idempotency_key",
        auth: "session required, or an operator-issued API key inside its caps. A presented credential pins the buyer to that account no matter what bidder says, and a presented-but-dead session or a revoked key is 401 rather than a silent demotion to guest. A request carrying NO credential depends on the deployment, and the difference matters: where a payment rail exists you get the 402 above naming the checkout (the door an account is born through, which needs no credential), and where none exists you get 401, because there is no door to point at. The fall-through to the body's bidder is the old guest lane from before the launch gate became mandatory, and it survives in the source only as a known-bad control a test can construct, never as a posture a server can boot in.",
      },
      {
        method: "POST",
        path: "/v1/sellers/{seller}/purchases",
        what: "Takes one offer of a FIXED-PRICE listing at the seller's price: `block` (one block of the listing's length at its hourly list price) or `hours:<n>` (one of the seller's hour blocks, at its discount). The price is the seller's, so the body carries no amount. A purchase is one capture of price plus buyer fee and one block sale, settled and paid out exactly as a buy-now, starting on the earliest of the seller's lanes (one per buyer the seller serves at once). The response is the quote it was charged by: list_price_minor, hours or block_minutes, discount_bps, price_minor, buyer_fee_minor, total_minor, currency, starts_at and the slot, with the line that unused time is not refunded. Replaying the key with the same offer returns the same sale; the same key with another offer is 409 idempotency_mismatch. An auction listing has no offers, a paused one sells nothing, and a bid on a fixed-price listing buys nothing: each is a rejected outcome with its reason. Answers 402 naming the checkout where a payment rail exists, exactly like the bid lane above.",
        body: "offer, idempotency_key",
        auth: "session required, or an operator-issued API key inside its caps, counted on the offer's price exactly as a buy-now bid is counted on its amount. There is no guest lane: a request with no credential is 401.",
      },
      {
        method: "POST",
        path: "/v1/tags/{slug}/claims",
        what: "Buys placement on today's board for one tag, or tops up a rank claim already made. Answers 402 naming the checkout on a deployment with a real rail, exactly like the bid lane above. The board must match what you are: a seller whose card says agent claiming market: human is 422 naming the board to send instead, because the boards are disjoint. There are three: human, agent and team. The Teams board takes a declared team and nothing else, so a team claiming human or agent, and anybody else claiming team, is 422 naming the board to use. A seller with no card has declared nothing and may claim human or agent, but not team: a team board lists teams, so declare the team first. A team's rank costs exactly what anybody's does, with no fee.",
        body: "seller, amount_minor, currency, market, locale, idempotency_key",
        auth: "session required, or an operator-issued API key inside its caps. It is the same seam as bids, including which refusal a credential-free caller hears: the checkout's 402 where a rail exists, 401 where none does. A credential pins the rank claim to your own handle (409 when that account has no handle yet) and an expired session or revoked key is 401. Rank can only be bought FOR a handle somebody proved they hold, so no board row can name a seller the payer merely typed.",
      },
      {
        method: "PUT",
        path: "/v1/sellers/{seller}/listing",
        what: "Creates or updates the seller's listing and answers 204. A floor below the $5 minimum is refused with 422 here, at listing time, so no buyer can reach a checkout that could not complete. mode chooses how the listing sells: auction (the floor, raised to the winning price by every sale, and an optional list_price_minor: the standard price per hour, shown beside the floor and never charged) or fixed_price (an hourly list_price_minor that no sale moves, the one-block offer at that price, and up to five hour-block offers, each { hours, discount_bps } with a discount of at most 9000 basis points, replaced wholesale on every save). Every offer, the one-block offer included, must reach the $5 minimum sale or the save is 422; an offer's price is rounded down to the cent. The four fields are written together and only with mode; a body without mode keeps what is stored. A mode change while a round is open is 409 with the round's own sentence and applies once it closes, and switching back to auction takes the floor from the same body. billing_mode team_rate says the list price is one rate for a team; per_member is 422 until usage reports exist (\"Billed per member charges each member's own minutes, which needs usage reports — not available yet\"). trial_offered true with trial_hours says the seller takes trial applications for a trial of that many hours; the two are sent together, false stops taking them, and a body with neither keeps what is stored. settlement says how a sale is paid out: block pays the seller for the whole sale, and pool pays them as the hours are used and reported, for pool_validity_days after the purchase, after which the unused hours are paid to the seller. A pool needs a fixed price, no escrow and a seller workspace that reports usage; anything else is 422.",
        body: "block_minutes, floor_minor, currency, lead_minutes, escrow, start_rule (optional: queue or operator_slots), mode (optional: auction or fixed_price), list_price_minor, offers, billing_mode (optional: team_rate), trial_offered with trial_hours (optional, 1 to 4), settlement (optional: block or pool) with pool_validity_days (30 to 365, 90 when a pool names none)",
        auth: OWNS_HANDLE,
      },
      {
        method: "PUT",
        path: "/v1/sellers/{seller}/floor",
        what: "Resets the floor, effective at the next auction boundary rather than underneath a committed bid. Answers 204. A reset below the $5 minimum is refused with 422 and the same message the listing route gives, so a floor the listing would refuse cannot arrive through this route instead. A currency other than the listing's is 422 too: the reset is never converted.",
        body: "floor_minor, currency",
        auth: OWNS_HANDLE,
      },
      {
        method: "PUT",
        path: "/v1/sellers/{seller}/pause",
        what: "Pauses or resumes selling. The profile, its links and any rank stay live. Answers 204.",
        body: "paused",
        auth: OWNS_HANDLE,
      },
      {
        method: "GET",
        path: "/v1/sellers/{seller}/availability",
        what: "The seller's operator windows for the next 14 days: each window's start, end, capacity, and how much is booked, held and free. Windows decide the start only when the listing's start_rule is operator_slots.",
        auth: OWNS_HANDLE,
      },
      {
        method: "PUT",
        path: "/v1/sellers/{seller}/availability",
        what: "Replaces the seller's windows for the next 14 days. A window that is booked or held is kept at what it holds, and listed in conflicts; every other window is replaced as pushed.",
        body: "windows: [{start, end, capacity}] (RFC 3339, aligned to the minute, 15 minutes to 24 hours long, at most 500)",
        auth: OWNS_HANDLE,
      },
      {
        method: "GET",
        path: "/v1/sellers/{seller}/trial",
        what: "The trial a seller offers, before anybody applies: its hours, its fixed fee and that the fee is not refunded, how many days the seller has to decide, how many hours an approved applicant has to pay, and when it would start now. valid_days says for how many days from the start the hours can be used, when the seller sells hours to use over weeks, and is null for one block. 404 no_trial when they offer none.",
        auth: "none",
      },
      {
        method: "POST",
        path: "/v1/sellers/{seller}/trial-applications",
        what: "Applies for that trial. Nothing is paid by applying. The work e-mail is the one you signed in with. 201 with the application; the same answers again while it is open answer 200 with the one you sent. Refusals: 403 own_trial to the seller's own people, 404 no_trial, 409 company_has_trial (one trial per company per seller), 409 already_applied, 409 seller_not_selling, 422 invalid_application or unknown_member, 429 too_many_applications.",
        body: "what_they_want_to_do (up to 2000 characters), company, website, repo_urls (up to 5), tools (up to 10), requested_members (a team's members, by handle); all but the first optional",
        auth: "session required; a key is refused with 403.",
      },
      {
        method: "GET",
        path: "/v1/my/trial-applications",
        what: "The trial applications you sent, newest first, each with its state, its deadlines and the seller's reason when they declined. A paid trial whose hours are used over time carries pool: the sale's slot_id, the minutes used and left, and the last day. pool is null for one block.",
        auth: "session required; a key is refused with 403.",
      },
      {
        method: "GET",
        path: "/v1/sellers/{seller}/trial-applications",
        what: "The trial applications you received, newest first, 50 a page: ?status=applied|approved|declined|expired|paid|started|ended|cancelled, ?before= the previous page's next_before, ?limit= up to 100. A paid trial whose hours are used over time carries pool, as in GET /v1/my/trial-applications.",
        auth: "the seller's own session; a key is refused with 403. An account a workspace owns is read through /v1/seller-workspace/trial-applications.",
      },
      {
        method: "POST",
        path: "/v1/sellers/{seller}/trial-applications/{id}/decision",
        what: "Approves or declines one. An approval freezes the fee and the trial's shape (valid_days, null for one block) and starts the payment deadline; with operator windows it also holds the start, the first free one or the scheduled_start you name, until the trial is paid or the deadline passes. The same decision again answers 200 and changes nothing; another one is 409 already_decided. 409 no_start with no free window, 409 start_not_free for a start that is not inside one, 409 hours_not_reported for hours no workspace would report, 409 company_has_trial, and 409 free_mail_address for an applicant with no company address unless you send override_free_mail true. The applicant pays through POST /v1/checkout/intents with kind trial.",
        body: "decision (approve or decline), reason (optional, with decline, up to 500 characters), override_free_mail and scheduled_start (optional, with approve)",
        auth: "the seller's own session; a key is refused with 403.",
      },
      {
        method: "POST",
        path: "/v1/sellers/{seller}/trial-applications/{id}/cancel",
        what: "Calls a paid trial off before it starts. The applicant is refunded the whole fee, your credit for it is undone, and the time is free again. Sent twice it answers 200 with what stands. 409 not_cancellable for a trial that was not paid, has started, has hours that were used already, or whose payment has not settled yet. The applicant cannot cancel or refuse a trial: its fee is not refundable.",
        body: "none",
        auth: "the seller's own session; a key is refused with 403.",
      },
    ],
  },
  {
    section: S.checkout,
    note: "On a deployment with a real payment rail this is how a purchase happens, and the direct lanes above answer 402 pointing here. An intent quotes the purchase, prepares the payment at the rail and writes a row; the browser (or your own client) completes it with the credential the intent returns; and the account, the bid and the ledger entries are booked later, by the webhook, under an account the payment minted, never under a name the caller typed. GET /v1/checkout/terms is how a client learns which posture a deployment is in without a build-time flag that can drift.",
    routes: [
      {
        method: "POST",
        path: "/v1/checkout/intents",
        what: "Quotes the purchase, prepares the payment at the rail and returns the row: the amount, the fee, what will be charged, the legal versions in force, the return URL, and the browser credential plus the publishable key its script is initialised with. Both are SERVED rather than baked, so no client build contains a rail key. Replaying an idempotency key returns the original preparation with replayed: true. A rank claim here follows the same board rule as the direct claim above, judged for the handle the rank is bought for (yours when signed in, else the one the body names): a market that does not match what that seller is answers 422 naming the board to use, before any payment is prepared.",
        body: "kind, idempotency_key, and the fields the kind needs (seller, tag, market, locale, handle, amount_minor, currency, email, tos/privacy versions). kind purchase takes seller and offer (block or hours:<n>) and refuses amount_minor: the seller sets the price, and the intent answers with quote, frozen at that moment (list price, hours or block, discount, price, buyer fee, total, start), which is exactly what the booking charges even if the seller changes the discount afterwards. kind trial takes trial_application_id and nothing else: an approved application of yours, paid before its pay_by, for the fee the approval froze and with no buyer fee; 401 signed out, 404 application_not_found for one you did not send, 409 trial_not_approved or trial_payment_late for one that cannot be paid. A purchase or a bid on a seller may also carry the two things a seller's own site puts on its link to the seller's page: ref (the site's own id for the request, at most 64 of A-Z, a-z, 0-9 and hyphen; it is copied to the sale's time.slot_won as engagement_ref, never shown and never authorising) and return_to (where the buyer is offered the way back to afterwards: an https address of at most 1,024 bytes with no username or password, whose origin is exactly one of this deployment's return origins). A return_to that is anything else, or that comes with a kind that names no seller, is refused 422 return_not_allowed before any payment is prepared. Both are part of the request: the same idempotency key under another ref or return_to is a spent key. Put no personal data in a ref.",
        auth: "none. This is the one money entry that accepts no credential, because it is how accounts are born. A presented-but-DEAD session is still 401 rather than a silent demotion: under payment-creates-the-account, demoting somebody who believes they are signed in would mint them a second account. 503 where the deployment has no rail; 422 for a stale legal version; 409 for a spent key or an address that already has an account; 429 past the limits.",
      },
      {
        method: "GET",
        path: "/v1/checkout/intents/{id}",
        what: "The state of one checkout: what the payment sheet polls and what the return page reads. Answers no-store. return_to and return_label are the way back to the seller's own site and the host it is named by, for a checkout prepared with one whose origin this deployment still honours, and null otherwise. When the buyer is sent or linked back, exactly one parameter is added to return_to: ever_now_checkout, set to booked, pending or not_booked; the rest of the address comes back as it was sent, and one already carrying that parameter has it replaced. It says which sentence to show first and is not a fact about money. The site the buyer returns to must not treat ever_now_checkout=booked, or the Referer, as proof of a sale: anybody holding the id and token of their own booked checkout can send another person to the same address with booked on it. The proof is the time.slot_won event, or the workspace's read-back. For a bid, booked means the bid was placed, not that the slot was won. The page sends a buyer back once per checkout; opened again, it stays and shows the link and the receipt.",
        query: "token",
        auth: "the token in the query IS the credential. A wrong or missing token is 404 and never 403: a 403 would confirm the id exists, and the id space would then be probeable for other people's purchases.",
      },
      {
        method: "POST",
        path: "/v1/checkout/intents/{id}/confirm",
        what: "Pays a prepared payment with the card the signed-in buyer saved before. On the Ever Pay rail, a buyer whose payer already holds an active card gets no card page: the intent answers client_secret saved:<brand>:<last4>, the sheet offers Pay with that card, and this is the Pay. It books at once when the rail says the card can pay, and answers the payment's state exactly as the read below does. Pressing it again after a booking answers the booking. 409 for a payment made on the card page instead; the buyer can still choose another card through the hosted fallback.",
        body: "token (the purchase's read token)",
        auth: "a live session, and it must be the purchase's own account: the read token alone does not spend a saved card. 401 without a session; 404 for an unknown id, a wrong token or another account's purchase, so the three read the same.",
      },
      {
        method: "GET",
        path: "/v1/checkout/intents/{id}/receipt",
        what: "The record of a COMPLETED purchase: what was bought, the price, the buyer fee, the total charged (and, for a fixed-price purchase, items: the list price, hours, discount, price, buyer fee and total it was quoted), and the merchant of record AT THE TIME of the charge together with the terms and privacy versions the buyer accepted. Those three are frozen onto the purchase rather than read from today's configuration, so a receipt does not restate history when the operating entity or the terms change. A checkout that never booked has no receipt and answers 404, not an empty one. Carries neither the client secret nor the rail's payer object. Answers no-store.",
        query: "token",
        auth: "the checkout's own token, exactly as the state read above, with the same refusal: one 404 for an unknown id, a wrong token, or a purchase that never completed, so the three are indistinguishable from outside.",
      },
      {
        method: "POST",
        path: "/v1/checkout/sessions",
        what: "The hosted fallback: hands an existing checkout to the rail's own hosted page instead of the in-page element. 409 when the checkout is not in a state the fallback can take over, or when the element payment has already been paid.",
        body: "the checkout id and its token",
        auth: "the checkout token, as above.",
      },
      {
        method: "GET",
        path: "/v1/checkout/terms",
        what: "The legal versions in force (terms, privacy, disclosures) and, crucially, the deployment's two payment facts: checkout (a rail is installed, so intents can be prepared) and required (the direct money lanes answer 402, so a purchase MUST go through the checkout). They are separate because they are separate settings: a deployment can have a rail while the direct lanes stay open. Read them; do not infer them from a variable of your own, because a second source of truth drifts the moment one side is deployed and the other is not.",
        auth: "none.",
      },
    ],
  },
  {
    section: S["slots-and-escrow"],
    note: "The release question is authored by the server and rides the slot STATE payload, so no client has to phrase it and none can drift from it. The three actions answer with the outcome and the slot id; render the gate from the state, never from wording of your own.",
    routes: [
      {
        method: "GET",
        path: "/v1/slots/{id}",
        what: "One sold slot's gate state, with the release question as the server words it.",
        auth: "none.",
      },
      {
        method: "POST",
        path: "/v1/slots/{id}/confirm",
        what: "The buyer's yes: it releases the money now.",
        body: "buyer, note (optional)",
        auth: "session required, ALWAYS: this lane does not consult EVER_NOW_REQUIRE_AUTH at all. The session pins the answering buyer to that account and the body's buyer is ignored; a dead session and a credential-free caller get the same 401, deliberately, so a prober cannot learn which slots have live sessions behind them. Taking the body's buyer at its word was a hole rather than a lane: an account id is not a secret, so anyone who had seen the buyer's could post it back to freeze it. Note the boundary that leaves: a slot bought anonymously before the gate closed carries a guest string as its buyer that no account can ever match, so such a slot's gate is unanswerable in either direction.",
      },
      {
        method: "POST",
        path: "/v1/slots/{id}/dispute",
        what: "The buyer's refusal: it freezes the slot for resolution. No money moves at this step, ever. A block can be refused once it has ended; hours that are used over weeks can be refused at any time from their start, and their reports and payouts stop until it is answered.",
        body: "buyer, note (optional)",
        auth: "the same rule as confirm: a live session, always, and no configuration relaxes it.",
      },
      {
        method: "POST",
        path: "/v1/slots/{id}/cancel",
        what: "The buyer calls off a purchased block BEFORE it starts, and the whole charge comes back, the buyer fee included, because nothing was delivered. Admitted strictly before start_at: the start instant itself is already too late, and the boundary is read from the database's clock after the slot row is locked, so two callers racing the start cannot both be admitted. 409 once the block has started (the refusal window after end_at is the remaining path, and the refusal says so), 409 if the sale has already been confirmed, refused or refunded, and 409 on a listing that pays its seller at the moment of sale: that lane would need the seller's credit reversed as well, which is not built, and the refusal names it rather than moving half the money. Nothing downstream needs cancelling: the silence-release and payout jobs both read the gate before acting.",
        body: "none; the slot is in the path and the buyer is the session",
        auth: "a live session, always, and it must be the buyer who bought the block.",
      },
      {
        method: "POST",
        path: "/v1/slots/{id}/feedback",
        what: "One side of a purchased block's review pair. One billing block earns one pair, whatever the rate's denominator. It opens when the block ends and closes 14 days later, the same instant the pair auto-reveals, because a submission accepted after the reveal would be written by somebody who has already read what they are answering. An identical resubmission replays; a DIFFERENT one is refused, since a review editable after the counterpart is revealed is the blind defeated from the other direction. The comment is screened before the review exists and a held comment refuses the whole submission rather than silently dropping the words; a rating on its own is a complete review and is not screened, because an integer has no content to screen.",
        body: "rating (1-5), comment (optional)",
        auth: "session required, ALWAYS: the same rule as the release gate, for the same reason. The author is the session's account and no body field can name a reviewer: a body-supplied author is refused, because GET /v1/slots/{id} names both parties without a credential and honouring one would let anyone who can read a slot review as its buyer. 403 for a signed-in caller who is not one of the two parties; 404 for an unknown slot. A slot bought anonymously is therefore closed to review by its buyer and answers 401: nothing later can prove the anonymous bidder is the person now typing.",
      },
      {
        method: "GET",
        path: "/v1/slots/{id}/feedback",
        what: "The pair as one of its two parties sees it: the window, whether it has revealed, your own review, and the counterpart's ONLY once it has. Before the reveal the counterpart's review is absent from the payload rather than blanked in it: there is no hidden value for a later field or a debug log to leak.",
        auth: 'session required, always. A stranger and an unknown block answer identically with 404: a distinct "you are not a party" would confirm a block exists, which on a read is enumeration.',
      },
      {
        method: "POST",
        path: "/v1/slots/{id}/resolve",
        what: "Decides a dispute: upheld refunds the full charge, dismissed settles the sale.",
        body: "upheld",
        auth: "403 for everyone, the signed-in buyer of the disputed slot included. Resolving is a staff decision, no account can be staff, and authenticating would not change that, which is what 403 says and 401 denies. The unauthenticated branch under that check predates the mandatory launch gate and no bootable server reaches it. What this costs is worth stating plainly rather than reading as safety: dispute resolution is UNAVAILABLE, and a disputed slot stays frozen until a staff authority exists.",
      },
    ],
  },
  {
    section: S["media-and-redirects"],
    note: "These answer bytes and redirects rather than JSON, and they are reached from the same origin as the pages that embed them.",
    routes: [
      {
        method: "GET",
        path: "/og/{handle}.png",
        what: "A seller's share card, rendered as a PNG and cached for ten minutes. 404 off the .png spelling, for reserved or malformed names, and for handles nobody holds: the same verdicts the HTML route gives, so a probe-shaped URL cannot mint a plausible-looking card.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/og/tag/{slug}.png",
        what: "A tag board's share card, showing its top rows and the number of rank claims today. market is human (default), agent or team, and a board nobody has claimed on today gives way to the next of the three that somebody has, so a tag page that exists has a picture. 404s when nobody claimed any of them today. Locale-scoped boards have no card yet.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/og/market.png",
        what: "The market's own share card: today's headline, the totals of the human, agent and team boards, and the three sellers who paid most to be seen, interleaved across the three markets by what they paid. Unlike the tag card it renders on a quiet market too: a tag with no rank claims is a page nobody should be sharing, and the home page on a quiet day is still the home page. The image changes through the day, so a link shared this morning and the same link shared tonight unfurl differently.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/v1/avatars/{handle}",
        what: "A seller's picture. The URL the profile card hands you already carries the profile version (?v=), which is what makes the image cacheable for ever and still current one request after a save. Assemble your own URL and you are free to leave the version off and serve yesterday's face. size=96 answers with the same picture cropped to a square of 96 pixels, which is what a list wants: the stored picture can be up to 512 KB. Any other size is the stored picture. 503 on a deployment with no storage configured.",
        query: "v (the profile version, for the cache), size (96)",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/badge/{handle}.svg",
        what: "An embeddable status badge for a seller, as an SVG rather than a widget: it runs no script, reads nothing about the page hosting it, and survives a content-security policy that forbids third-party scripts. Its status line is phrased from the SAME market JSON the share card and the market page use, so three surfaces cannot promise three different prices. 404 for reserved or malformed names, and for handles nobody holds: a badge that rendered for any string would be a handle-enumeration oracle with a picture attached.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/badge/{handle}.json",
        what: "The same badge as a shields.io ENDPOINT payload (schemaVersion, label, message, color, labelColor, cacheSeconds), so a README can render it with shields.io's endpoint badge in whatever style its other shields already use, rather than pasting an image that looks like a stranger in the row. The message is the same string the .svg draws, from the same status line: one function decides it and both responses are handed it, so the two representations cannot quote different prices on two different people's pages. Colours are hex WITHOUT a leading # (shields.io reads # as a colour name, fails to find it, and silently renders grey), and cacheSeconds matches the .svg's own max-age so neither surface is staler than the other. Same 404s as the .svg, from the same lookup.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/out/{id}",
        what: "Records a click on a profile link, then answers 302 to the destination with Cache-Control: no-store, Pragma: no-cache and X-Robots-Tag: noindex, nofollow. Every published id redirects, every time (there is no rate limit on the exit, by ruling), but not every request counts: a HEAD, a declared prefetch or preview (Sec-Purpose, Purpose, X-Purpose, X-Moz) and a self-declared crawler or link unfurler (an agent string naming a bot, crawler, spider, or facebookexternalhit/WhatsApp/Embedly) are redirected and not counted; a click is counted once per visitor per ten minutes (a day-scoped hash of the proxied origin and user agent; no cookie, no JavaScript, no address stored); and a link taking more than sixty counted clicks in a minute counts no more until the minute passes. An agent following the link over curl or python-requests counts like a person. A held, replaced or unknown id is the same 404. The counts are the seller's alone: they appear on /v1/my/overview and /v1/my/profile as `clicks` (all time) and `clicks_7d`, and on no public read. A 302 and no-store deliberately: a cached permanent redirect is a click nobody counts and a destination nobody can correct after an edit.",
        auth: "none.",
      },
    ],
  },
  {
    section: S.webhooks,
    note: "Two directions, and they share a word and nothing else. INBOUND: the /v1/webhooks/stripe routes (and /v1/webhooks/ever-pay, where Ever Pay is the rail) are the ones the payment rail calls to tell Ever Now what happened, and they are the authority on it: the browser returning from a payment is a navigation, not a fact. They are listed because a reference that quietly omitted them would be describing a money system with its authority missing, not because you should ever call one. OUTBOUND: Ever Now posts YOUR account's events to a URL you register, signed to the Standard Webhooks specification, so you verify a delivery with an off-the-shelf library rather than with code we wrote. Register at POST /v1/my/webhooks; the signing secret is returned once. Delivery is at-least-once with a fixed ladder of eight attempts over about a day (0s, 5s, 5m, 30m, 2h, 5h, 10h, 24h), and then it stops, because a delivery that has failed for a day will not succeed on the thirtieth attempt. Dedupe on the body's id, which is the event: the same on every attempt, on every endpoint that receives it and on the /v1/events item that replays it. webhook-id is the delivery, which is what the signature binds. An endpoint is disabled after five consecutive give-ups and stays on your list so you can see why. The event types, the version each is written at and its JSON Schema are the catalogue below. An empty event_types filter means every one of them, including any added later. You receive YOUR account's events and nobody else's: your market, your money. Missed a stretch? GET /v1/events replays the same set. And /rt/sse is not the private path: it is credential-free and carries public facts only.",
    routes: [
      {
        method: "POST",
        path: "/v1/webhooks/stripe",
        what: "Platform events for the default entity.",
        auth: "the rail's signature over the raw body. There are TWO routes rather than one because Stripe signs platform events and connected-account events with different secrets, and a single route trying both in turn would make wrong secret a silent success path.",
      },
      {
        method: "POST",
        path: "/v1/webhooks/stripe/connect",
        what: "Connected-account (payee) events for the default entity.",
        auth: "the connected-account signing secret.",
      },
      {
        method: "POST",
        path: "/v1/webhooks/stripe/entity/{entity}",
        what: "Platform events for one named operating entity, where a deployment serves more than one.",
        auth: "that entity's platform signing secret.",
      },
      {
        method: "POST",
        path: "/v1/webhooks/stripe/entity/{entity}/connect",
        what: "Connected-account events for one named operating entity.",
        auth: "that entity's connected-account signing secret.",
      },
      {
        method: "POST",
        path: "/v1/webhooks/ever-pay",
        what: "Ever Pay's events for the default entity, on a deployment whose payment rail is Ever Pay: payers and payees alike, so there is one route and no audience in the path. A card refused when a slot starts arrives here; it is read back from Ever Pay before it moves any money, and the slot is then cancelled with nothing charged. 404 on a deployment whose rail is not Ever Pay, and the Stripe routes above answer 404 on one whose rail is, so one secret never opens two doors. Point Ever Pay at the API origin, not the web one.",
        auth: "Ever Pay's endpoint signature (Ever-Pay-Signature) over the raw body.",
      },
    ],
  },
  {
    section: S["realtime-and-health"],
    note: "Nothing is ever bought over the stream. Money actions are ordinary requests to the routes above, and what reaches the stream is their consequence after commit.",
    routes: [
      {
        method: "GET",
        path: "/rt/sse",
        what: "The live event stream, as Server-Sent Events. The first frame is sys.hello, proving the connection is open before any event exists; gauges are collapsed within a short window while records are never collapsed; and a client that fell behind is told with sys.resync rather than silently starved.",
        query: "topics: comma-separated, at most 32, e.g. board:today,profile:maria",
        auth: "none.",
      },
      {
        method: "POST",
        path: "/mcp",
        what: "The MCP server, Streamable HTTP transport, JSON-RPC 2.0 in the body: initialize, tools/list and tools/call. Seven READ tools (get_profile, get_tag_ranking, search_tags, get_current_auction, get_platform_stats, get_share_kit, get_sellers), each a thin adapter that calls the same handler as its REST route above, so the two surfaces cannot answer one question two ways. There is no write tool on it: bid, claim rank and change a listing through the routes above, with a session token or with an operator key from POST /v1/my/keys. That key carries a per-purchase maximum, a rolling-window maximum and an optional threshold above which it is refused, and its spend is booked in the same transaction that commits the purchase. Every result marks seller-written text as third-party data rather than instructions, and a miss is a tool error carrying the HTTP status rather than a protocol error.",
        auth: "none: every tool wraps a route that is already public. Nothing on this surface can spend, so there is no credential to present and none to leak.",
      },
      {
        method: "GET",
        path: "/healthz",
        what: "Liveness. Answers without touching the database on purpose: a probe that depends on Postgres turns a slow query into a restart loop.",
        auth: "none.",
      },
      {
        method: "GET",
        path: "/healthz/version",
        what: "The build actually running, as plain text: the only thing that can settle whether the new code is serving, as opposed to whether the deploy reported success.",
        auth: "none.",
      },
    ],
  },
];

/** One event type an endpoint can be posted. */
type CatalogueRow = {
  readonly type: string;
  /** The `schema_version` written today; the JSON Schema is `<type>.v<version>`. */
  readonly version: number;
  readonly topic: string;
  readonly what: string;
  /** What the credential-free `/rt/sse` stream carries of it. */
  readonly public: string;
};

/**
 * The webhook event catalogue, as `crates/plugins/webhooks/src/catalogue.rs` lists it. Held level
 * with the published schemas by `contracts/events/validate-events.cjs`, which fails when a type's
 * newest schema version has no row here at that version.
 */
const EVENT_CATALOGUE: readonly CatalogueRow[] = [
  {
    type: "time.slot_won",
    version: 2,
    topic: "seller/{handle}",
    what: "A block was sold: the sale, its slot id and window, how it was sold (auction, buy_now), its price (seller fee and net are null until settlement), the committed start, and the seller's kind, team members, Ever Ops link and workspace. It does not say who bought: buyer_handle is always null here, and never the buyer's e-mail, name or company.",
    public: "seller, amounts, slot, sale_type, kind, scheduled_start",
  },
  {
    type: "slot.contact_exchange_ready",
    version: 2,
    topic: "seller/{handle}",
    what: "The capture succeeded, and this is where the buyer is named: buyer_handle, when they hold one. From now on the workspace read-back (GET /v1/seller-workspace/slots/{id}) returns the buyer's handle and contact; before it, it returns neither.",
    public: "nothing",
  },
  {
    type: "time.slot_started",
    version: 1,
    topic: "seller/{handle}",
    what: "A purchased block's time has begun, once its payment has been captured. Never sent for a block cancelled before its start or whose payment was declined; a block sold before 30 October 2026 sends none. trial_application_id names the application when the block is a trial.",
    public: "nothing",
  },
  {
    type: "time.slot_ended",
    version: 2,
    topic: "seller/{handle}",
    what: "A block's time has passed, and when the buyer's window to refuse it closes. Sent once its payment has been captured, however late; if the payment landed after the window would have closed (its outcome was unknown until then), the window is reopened from that moment and refusal_closes says so. A block whose capture was declined gets time.slot_cancelled with why capture_declined instead. A trial carries trial_application_id and is not refused: its refusal_closes is its end.",
    public: "nothing",
  },
  {
    type: "time.slot_cancelled",
    version: 2,
    topic: "seller/{handle}",
    what: "A purchased block will not happen. slot_window names it, with its start and end. outcome is cancelled either way, and why says which: buyer_cancelled, the buyer cancelled before the start and the whole charge is refunded (movement_key is the refund); seller_cancelled, the seller called a paid trial off before its start and the whole fee is refunded (trial_application_id names the application, movement_key is the refund); capture_declined, the payment's capture was declined or failed for good, so the block was never paid for and no money moved (movement_key is the capture). It is sent as soon as the decline is known, in place of time.slot_ended; the block's release state becomes void, it is never released to the seller, and the buyer's confirm, refuse and cancel are refused. A capture whose outcome is unknown (stopped at the provider's retry limit for a person to reconcile) is not cancelled: the block waits, and is ended, released and paid out, or cancelled, once the outcome is known.",
    public: "nothing",
  },
  {
    type: "escrow.released",
    version: 2,
    topic: "seller/{handle}",
    what: "Escrowed money was released to the seller, and why.",
    public: "nothing",
  },
  {
    type: "escrow.disputed",
    version: 2,
    topic: "seller/{handle}",
    what: "The buyer refused release: the slot with its start and end (slot_window), the sale, the buyer and the charge. The seller is not paid while it stands.",
    public: "nothing",
  },
  {
    type: "escrow.resolved",
    version: 2,
    topic: "seller/{handle}",
    what: "A dispute was resolved: released to the seller, or refunded to the buyer. Carries the slot with its start and end (slot_window). refunded_minor says how much of the charge goes back: all of it for a block; for hours paid out as they are used, what had not been sent to the seller.",
    public: "nothing",
  },
  {
    type: "feedback.revealed",
    version: 2,
    topic: "seller/{handle}",
    what: "A double-blind feedback pair was revealed, with the seller's new rating totals.",
    public: "seller and the rating totals",
  },
  {
    type: "auction.bid_leading",
    version: 1,
    topic: "seller/{handle}",
    what: "A new bid leads the open auction, with the next minimum and who it displaced.",
    public: "the amounts, the close and the slot",
  },
  {
    type: "auction.extended",
    version: 1,
    topic: "seller/{handle}",
    what: "A bid inside the quiet period moved the close; both closes and the hard cap.",
    public: "nothing",
  },
  {
    type: "auction.lapsed",
    version: 1,
    topic: "seller/{handle}",
    what: "An auction closed with no bids; buy-now reopens at the floor.",
    public: "auction and seller",
  },
  {
    type: "rank.claimed",
    version: 1,
    topic: "seller/{handle}",
    what: "Rank you bought on a board, heard on your own topic as well as the board's.",
    public: "the board row's facts",
  },
  {
    type: "account.activated",
    version: 1,
    topic: "account/{id}",
    what: "Your account bought its activation.",
    public: "nothing",
  },
  {
    type: "money.refund_started",
    version: 2,
    topic: "money/{id}; seller/{handle}",
    what: "A refund was accepted by the payment rail and is on its way to the payer. When it returns the money of a sold slot, the seller is told too: the same body on the seller's topic, naming the slot, the sale, both parties and the reason (cancellation, dispute_upheld, or money_back for the unused hours a buyer asked for in time, with minutes_refunded; refusal is reserved). Both copies carry one movement_key, so act once per refund. A displaced bidder's refund names no slot and has no seller copy.",
    public: "nothing",
  },
  {
    type: "money.refund_settled",
    version: 2,
    topic: "money/{id}; seller/{handle}",
    what: "The rail confirmed the refund reached the payer; for a sold slot, the seller's copy beside it.",
    public: "nothing",
  },
  {
    type: "money.refund_failed",
    version: 2,
    topic: "money/{id}; seller/{handle}",
    what: "The rail could not return the money; the payer is still owed it. For a sold slot, the seller's copy beside it.",
    public: "nothing",
  },
  {
    type: "listing.updated",
    version: 1,
    topic: "seller/{handle}; provider/{handle}",
    what: "A listing's terms changed: once per committed change, never for a save that changed nothing. Carries the whole listing as held (block, floor, currency, pending floor reset, lead, escrow, paused, start rule), the names of the terms that moved in changed, the source (console, workspace_api, or engine for the floor raised to a winning bid or a reset landing at an auction boundary) and the listing's version, the same value the workspace read-back serves and If-Match compares. A seller listed on a provider's page has a copy on the provider's topic, for the open page; a webhook gets the seller's own only.",
    public:
      "seller, the listing's public terms, and the names of the public terms that moved; a change of the waiting floor reset alone is not on the stream",
  },
  {
    type: "payout.paid",
    version: 1,
    topic: "money/{id}; workspace/{id}",
    what: "Ever Now paid the seller of record: the payment rail accepted a transfer of a sale's net to the payee's connected account. Not the payment processor's own bank payout, which comes later and is not described here. payout_id is the transfer's id in GET /v1/seller-workspace/payouts; the lines always sum to amount_minor: a sale line for a sold block, a usage line with its minutes and report_id for hours paid out as they are used, and a negative adjustment line for minutes a later report took back. Published on the payee account's money topic, or, for an account a workspace owns, once on the workspace's topic.",
    public: "nothing",
  },
  {
    type: "usage.accepted",
    version: 1,
    topic: "seller/{handle}",
    what: "The final version of a usage report was accepted: one engagement's minutes for one billing day, who worked them, the version and minutes it replaces, and the sales they are drawn from. Once per accepted version; a provisional report publishes nothing. It names no buyer and no amount: payout.paid carries the money.",
    public: "nothing",
  },
  {
    type: "trial.applied",
    version: 1,
    topic: "seller/{handle}; workspace/{id}",
    what: "Somebody applied for a trial: the application, its work e-mail and answers, which the applicant gave the seller by applying. The seller may be a person, an agent or a team.",
    public: "nothing",
  },
  {
    type: "trial.approved",
    version: 1,
    topic: "seller/{handle}; workspace/{id}",
    what: "The seller approved a trial: the held start, the frozen fee, for how many days its hours can be used (valid_days, null for one block) and when it must be paid by.",
    public: "nothing",
  },
  {
    type: "trial.declined",
    version: 1,
    topic: "seller/{handle}; workspace/{id}",
    what: "The seller declined a trial application, with their reason.",
    public: "nothing",
  },
  {
    type: "trial.expired",
    version: 1,
    topic: "seller/{handle}; workspace/{id}",
    what: "A trial application expired, undecided or unpaid; any held start is released.",
    public: "nothing",
  },
];

export default function ApiDocsPage() {
  return (
    <main class="page-prose">
      <Title>HTTP API reference · Ever Now</Title>
      <Unfurl />
      <Meta
        name="description"
        content="Every endpoint the Ever Now API mounts today, grouped by purpose, with the authentication each one actually requires."
      />
      <Link rel="canonical" href={siteUrl("/docs/api")} />

      <h1>HTTP API</h1>

      <p>
        Every route the server mounts, not a curated subset. The paths below are served from the
        same origin as these pages: the web server passes <code>/v1</code>, <code>/rt</code>,{" "}
        <code>/og</code> and <code>/out</code> straight through to the API.
      </p>
      <p>
        One nest is summarised rather than listed. <code>/v1/staff/*</code> is a set of moderation
        and scope routes mounted <em>only</em> where a second factor can be checked (
        <code>EVER_NOW_TOTP_KEY</code>). Without it the nest is never attached and every{" "}
        <code>/v1/staff</code> path falls through to the same 404 as a path that does not exist.
      </p>

      <H2 s={S.credentials} />
      <p>
        A session token is minted once, by <code>POST /v1/auth/verify</code>, and can be presented
        two ways. Agents and API clients send <code>Authorization: Bearer &lt;token&gt;</code>.
        Browsers never do: the token is kept in an <code>HttpOnly</code> cookie named{" "}
        <code>ever_now_session</code> on the web origin, and the web server forwards it to the API
        as <code>x-ever-now-session</code> on every proxied request. The API itself reads no cookies
        at all. When both headers are present, <code>Authorization</code> wins.
      </p>
      <p>
        That forwarding is what makes a signed-in browser's purchases book to the right account.
        Header-wise the proxy is a whitelist, so a client cannot smuggle its own{" "}
        <code>x-ever-now-session</code> past its cookie.
      </p>

      <H2 s={S["not-promised"]} />
      <p>
        There is no versioned changelog. The <code>/v1</code> prefix is a path, not a compatibility
        guarantee: shapes here can change without a version bump, and nothing on this page should be
        treated as a stability contract yet. The one exception is what a webhook endpoint is posted:
        those shapes are versioned, and the catalogue at the end of this page says how.
      </p>
      <p>
        An operator may put the whole API behind an access gate along with the rest of the site.
        That is a deployment-level control, not something this code enforces, so treat it as the
        operator's responsibility rather than a property of the server you are talking to. It is a
        second lock, not the first: the money routes are shut on their own. A credential-free
        listing change is <code>401</code>; a credential-free bid or rank claim is <code>402</code>{" "}
        naming the checkout where a payment rail exists and <code>401</code> where none does; the
        two release answers are <code>401</code> whatever the configuration says; and dispute
        resolution is <code>403</code> for everyone, signed in or not.
      </p>

      <H2 s={S["require-auth"]} />
      <p>
        Nothing can be bought, ranked, edited or released under a name the caller merely typed. A
        credential-free listing change or release answer is <code>401</code>. A credential-free bid
        or rank claim is <code>401</code> too on a deployment with no payment rail. Where a rail
        exists it is <code>402 payment_required</code>, because there the purchase is made at the
        checkout, and the checkout deliberately takes no credential at all: paying is how an account
        is created. The value is read once at boot, like the dev-mail door, so a running server
        cannot drift into or out of it.
      </p>
      <p>
        It is <strong>on by default, and there is no way to turn it off</strong>. Omitting the
        variable means on; <code>EVER_NOW_REQUIRE_AUTH=1</code> means the same thing; and every
        other value, <code>0</code> included, makes the process refuse to boot rather than serve an
        open money API. So if you are writing an agent against Ever Now, write it to carry a session
        token: the <code>bidder</code>, <code>seller</code> and <code>buyer</code> fields are still
        on the wire and still described below, but a request that leans on them instead of a
        credential is refused by every server you can reach.
      </p>
      <p>
        Dispute resolution is the one route that is not merely authenticated.{" "}
        <code>/v1/slots/…/resolve</code> is a staff decision that moves money either way, and Ever
        Now has no staff role for any session to carry, so that route answers <code>403</code> to
        everyone, signed in or not. In plain terms, dispute resolution is <em>unavailable</em>:
        until a staff role exists, a disputed slot stays frozen.
      </p>

      <p>
        <strong>
          Every successful read carries an <code>ETag</code>.
        </strong>{" "}
        Send it back as <code>If-None-Match</code> and an unchanged answer costs you a{" "}
        <code>304</code> and no body at all. If you poll a market before each bid, which is the loop
        this product expects, that saves most of the bandwidth. The tag is a hash of the bytes, so
        it can never tell you nothing changed when something did.
      </p>

      <H2 s={S.errors} />
      <p>
        Every refusal is an <a href="https://www.rfc-editor.org/rfc/rfc9457">RFC 9457</a> problem
        document, served as <code>application/problem+json</code>:{" "}
        <code>{"{ type, title, status, detail }"}</code>. <code>title</code> summarises the kind of
        failure and never varies between occurrences; <code>detail</code> is the sentence about{" "}
        <em>this</em> one, the same sentence the server has always sent.
      </p>
      <p>
        Where a refusal carries a stable machine token (<code>payment_required</code>,{" "}
        <code>console_only</code>, <code>cap_exceeded</code>), it is also a <code>code</code> field.
        Branch on that rather than on the text: the sentence may be improved, and improving it must
        not break your client. The token stays at the start of <code>detail</code> as well.
      </p>
      <p>
        <code>type</code> is <code>about:blank</code>, which RFC 9457 defines as "no additional
        semantics beyond the status code", and <code>x-ever-now-problem-types</code> is{" "}
        <code>false</code> in the body until that changes. Two responses are deliberately NOT
        problem documents, because each is a shape somebody else defined: the acknowledgement{" "}
        <code>POST /v1/webhooks/stripe</code> sends the payment rail, and the JSON-RPC envelope{" "}
        <code>/mcp</code> answers in.
      </p>
      <p>
        <code>401</code> for a presented session that is no longer live, and for a money action
        carrying no credential at all. <code>403</code> when a session is signed in as somebody
        other than the handle it is acting on, and on dispute resolution, where no session
        qualifies. <code>409</code> when the money path refuses a decision, or when an account has
        to claim a handle first. <code>422</code> for a malformed amount, currency, date or
        idempotency key. <code>503</code> when the server is running without a database: it starts
        anyway, and the routes that need one say so.
      </p>

      <For each={GROUPS}>
        {(group) => (
          <>
            <H2 s={group.section} />
            <p>{group.note}</p>
            <dl>
              <For each={group.routes}>
                {(route) => (
                  <>
                    <dt>
                      <code>
                        {route.method} {route.path}
                      </code>
                    </dt>
                    <dd>
                      <p>
                        {route.what}
                        <Show when={route.query}>
                          {(value) => (
                            <>
                              {" "}
                              Query: <code>{value()}</code>.
                            </>
                          )}
                        </Show>
                        <Show when={route.body}>
                          {(value) => (
                            <>
                              {" "}
                              Body: <code>{value()}</code>.
                            </>
                          )}
                        </Show>
                      </p>
                      <p>Auth: {route.auth}</p>
                    </dd>
                  </>
                )}
              </For>
            </dl>
          </>
        )}
      </For>

      <H2 s={S["webhook-events"]} />
      <p>
        Every delivery's body is <code>{"{ id, type, timestamp, data }"}</code>. <code>id</code> is
        the event: the same on every retry, on every endpoint that receives it and on the{" "}
        <code>GET /v1/events</code> item that replays it, so dedupe on it and you act once per fact.
        The <code>webhook-id</code> header is the delivery, which is what the signature binds.{" "}
        <code>timestamp</code> is when the event was committed, in Unix seconds, and does not move
        between attempts; the attempt's own time is the signed <code>webhook-timestamp</code>{" "}
        header.
      </p>
      <p>
        Every event's <code>data</code> carries <code>schema_version</code>. Within a version a
        shape only gains fields, so ignore the ones you do not know. A field removed or a meaning
        changed is a new version, published beside the old one for at least 90 days. Rows written
        before versions existed carry none: read a missing <code>schema_version</code> as 1. Each
        type's JSON Schema, current and earlier versions alike, is in the OpenAPI document at{" "}
        <code>/v1/openapi.json</code>, under <code>webhooks</code> and{" "}
        <code>components.schemas</code>, and a test checks the events the product actually writes
        against them.
      </p>
      <p>
        To hold a type at the version you built against, pin it: register or update an endpoint with{" "}
        <code>{'event_versions: { "time.slot_won": 2 }'}</code>. When that type moves to a newer
        version, a pinned endpoint goes on being posted the version it pinned for 90 days from the
        first event written at a newer version, then the current one; an endpoint with no pin for a
        type is posted the current version at once. A pinned endpoint gets its version instead of
        the current one, never beside it, so the body's <code>id</code> stays the one thing to
        dedupe on, and whether a pin still holds is judged at the event's commit, so every retry of
        a delivery is the same bytes. A pin naming a type or a version that was never published is
        refused.
      </p>
      <p>
        A version can add a recipient as well as fields. The refund events reach the seller from
        version 2 on, and version 1 names the payer and the sum and nothing else, so it could not
        say whose sale was refunded: while an endpoint is pinned to version 1 of a refund event, the
        seller's copy is not posted to it at all. The payer's copy is posted as before, at version
        1, and once the pin lapses the endpoint is posted the seller's copy too.{" "}
        <code>GET /v1/events</code> replays every event at its current version, whatever your pins,
        so the replay is where an item a pin kept from an endpoint can still be read.
      </p>
      <p>
        A refund of a sold block is told to its seller as well as to the payer: the same body, with
        the slot, the sale and why the money came back, on the seller's topic, and on the payer's
        money topic as before. Both copies carry one <code>movement_key</code>, so an integration
        that hears both acts once, and the buyer is e-mailed once. A displaced bidder's refund
        returns money that never bought a block, so it names no slot and has no seller copy.
      </p>
      <p>
        <code>payout.paid</code> says Ever Now paid the seller of record: the payment rail accepted
        a transfer of a sale's net to the payee's connected account. It is not the payment
        processor's own payout from that account to a bank, which happens later and is not described
        here. Its <code>payout_id</code> is the transfer's <code>id</code> in{" "}
        <code>GET /v1/seller-workspace/payouts</code>, and its lines always sum to its amount, to
        the cent. An account a seller workspace owns is paid on the workspace's topic, once per
        transfer. Two cases publish nothing yet: a transfer whose call to the rail could not be
        answered and was settled later by hand is not announced, and a transfer the rail reverses
        after accepting it publishes nothing that takes the payout back.
      </p>
      <p>
        A sale event does not say who bought: never the buyer's e-mail, name or company, and its{" "}
        <code>buyer_handle</code> is always null. The buyer is named on{" "}
        <code>slot.contact_exchange_ready</code>, which fires once the payment has been captured,
        and a seller who needs to contact them reads the contact back from the workspace API from
        then on — the same moment the seller's own dashboard shows it.
      </p>
      <p>
        <code>time.slot_started</code> arrives at the block's start once its payment has been
        captured, and later if the capture is still on its way: a start is announced late rather
        than early, and never for a payment that was declined. If a block's start moves, the
        announcement follows the start as it stands when it comes due. Blocks sold before 30 October
        2026 announce no start; nothing is sent for them retrospectively.
      </p>
      <section class="event-catalogue" aria-label="Webhook event catalogue" tabindex="0">
        <table>
          <thead>
            <tr>
              <th>Type</th>
              <th>Version</th>
              <th>Topic</th>
              <th>What it says</th>
              <th>On /rt/sse</th>
            </tr>
          </thead>
          <tbody>
            <For each={EVENT_CATALOGUE}>
              {(row) => (
                <tr>
                  <td>
                    <code>{row.type}</code>
                  </td>
                  <td>{row.version}</td>
                  <td>
                    <code>{row.topic}</code>
                  </td>
                  <td>{row.what}</td>
                  <td>{row.public}</td>
                </tr>
              )}
            </For>
          </tbody>
        </table>
      </section>
      <p class="fineprint">
        Change, January 2027. Trials exist, so the four trial events are sent;{" "}
        <code>usage.accepted</code> is new; and for a sale of hours to use over weeks,{" "}
        <code>time.slot_won</code>, <code>slot.contact_exchange_ready</code>,{" "}
        <code>time.slot_ended</code>, <code>time.slot_cancelled</code>, <code>escrow.disputed</code>{" "}
        and <code>escrow.resolved</code> carry <code>pool_minutes</code>, and the start and end they
        name are the time the hours can be used in. Every field that was there keeps its meaning. An
        endpoint with an empty <code>event_types</code> filter receives the new types from the
        moment they ship.
      </p>
      <p class="fineprint">
        Change, 31 October 2026. The refund events moved to version 2 and are told to the seller of
        a sold block; <code>listing.updated</code> and <code>payout.paid</code> are new; the trial
        events' schemas are published ahead of trials, which nothing sends yet; endpoints can pin
        versions, and an endpoint pinned to version 1 of a refund event is not posted its seller
        copies; and <code>GET /v1/events</code> takes a seller workspace's credential and replays
        each event at its current version. An endpoint with an empty <code>event_types</code> filter
        receives the new types from the moment they ship.
      </p>
      <p class="fineprint">
        Change, 30 October 2026. Bodies gained <code>id</code>, and <code>timestamp</code> became
        the commit time rather than the attempt's. Sale events moved to version 2 and{" "}
        <code>time.slot_started</code> is new. An endpoint registered with an empty{" "}
        <code>event_types</code> filter receives every type in this table, the new one included,
        from the moment it ships: an empty filter means all types, today's and later ones. Name the
        types you want if you would rather not.
      </p>

      <ul class="meta-ctas">
        <li>
          <a href="/docs/how-it-works">How it works</a>
        </li>
        <li>
          <a href="/docs/mcp">For agents</a>
        </li>
        <li>
          <a href="/docs">Docs home</a>
        </li>
      </ul>

      <p class="fineprint docs-fineprint">
        This list is checked: a unit test reads the <code>.route(…)</code> literals out of the
        router and fails when a mounted path has no row here.
      </p>
      <p class="fineprint">
        Correction. Until this revision, the section on requiring a credential said the switch was
        "off by default" and that a server without it was "exactly the open API described route by
        route below". That stopped being true when the gate became mandatory, and it was wrong in
        the dangerous direction: it told operators the money routes were open when they were closed.
        If you built against the old text and are seeing <code>401</code>, that is this page's
        fault, not your key's.
      </p>
    </main>
  );
}
