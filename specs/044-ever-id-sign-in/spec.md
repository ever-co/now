# Feature 044: Sign in with Ever ID, beside the magic link

**Status**: **Approved** and built in the same change. The
change adds a sign-in door; it changes no product rule, and nothing is removed.

**Source**: Ever apps sign in with Ever ID (`auth.ever.co`, Zitadel-based) as one more provider, configured per
deployment and switchable, with no existing door removed. Ever Now's only door was the e-mail magic link (spec
007), so here the switch is between Ever ID and the magic link.

## What changes for a person

- `/login` offers **"Sign in with Ever ID"** first and the e-mail link below it, when the deployment offers both.
  The Get Started page's sign-in panel offers the same two doors.
- Ever ID sends the person back signed in, to the page they came from (the same allowlisted `next` the magic link
  uses). A person new to Ever Now gets an account on their first Ever ID sign-in, exactly as a first magic link
  creates one. Someone who already has an Ever Now account keeps signing in to it with the e-mail link: Ever ID
  never takes over an existing account (FR-006).
- The magic link keeps working everywhere it worked. Links already in an inbox, staff links and workspace
  invitations are untouched.

## Requirements

- **FR-001 — The switch.** `EVER_NOW_SIGN_IN_PROVIDERS` lists the doors in order: `ever_id`, `email`. Unset =
  every configured door, Ever ID first; with no Ever ID client configured that is the magic link alone, which is
  every deployment's behaviour before this feature. An unknown or repeated name, an empty list, or `ever_id`
  without its client refuses to boot. `GET /v1/auth/providers` publishes the doors.
- **FR-002 — Closing the e-mail door** stops `POST /v1/auth/login` from issuing links (404). Redeeming a link
  (`POST /v1/auth/verify`) stays open.
- **FR-003 — The Ever ID client.** `EVER_NOW_EVER_ID_ISSUER` (default `https://auth.ever.co`; dev and stage use
  `https://auth-stage.ever.co`), `EVER_NOW_EVER_ID_CLIENT_ID`, `EVER_NOW_EVER_ID_CLIENT_SECRET` (secret). Half a
  client, or an issuer without one, refuses to boot. The issuer is `https` (plain `http` only on loopback).
- **FR-004 — The flow.** OIDC authorization code flow with PKCE S256 and `client_secret_basic`, scopes
  `openid email profile`, redirect URI `{EVER_NOW_WEB_URL}/login/ever-id/callback`. Discovery must name the
  configured issuer exactly. Redirects from the issuer are never followed; replies over 64 KiB are refused.
- **FR-005 — One attempt, one browser, once.** An attempt has a `state` (in the URLs) and a browser `binding` (in
  an HttpOnly cookie, `ever_now_ever_id`, path `/login/ever-id`, 10 minutes). Both are stored only as SHA-256
  hashes. Redeeming needs both, works once, within 10 minutes, and only for the provider the attempt was minted
  for. The attempt is spent before the issuer is called, so a failed exchange leaves nothing redeemable.
- **FR-006 — Who signs in.** The profile is read from the issuer's userinfo endpoint (the ID token is not
  verified; ZITADEL signs it ES256, and userinfo answers with the same authority over the back channel). A subject
  already bound to an account signs into that account. A new subject needs an address the issuer has verified
  **and that no Ever Now account owns yet**: it creates that account and is bound to it. An unverified address is
  refused (403). An address an account already owns is refused (409), never linked: "verified" is the issuer's
  word, and on a multi-tenant issuer any organisation owner can create a user with any address marked verified
 , so linking on it would hand a stranger the account and its money. Connecting Ever ID to
  an account first made by a magic link needs the person signed in through the magic link, and is not built yet.
  The magic link reaches every account, Ever ID-created ones included: the mailbox is its proof.
- **FR-007 — Nothing secret is logged or rendered**: no code, state, binding, token or client secret.
- **FR-008 — Honest failures.** The callback page answers 401 (expired, cancelled, refused), 403 (unverified),
  409 (the address already has an account: use the e-mail link) or 502 (the issuer is down, or refuses this
  client), each with its own sentence and a way back to either door that keeps where the person was going.

## Out of scope

Rauthy (Rauthy) as a third door: the Rauthy client `ever-now` exists, but Ever Now never used it, and the request keeps what exists rather than adding it. The provider list is built to take one more OIDC door.

## Proof

- `crates/clients/oidc`: unit tests (PKCE vector of RFC 7636 Appendix B, issuer rules, Basic encoding, authorize URL,
  discovery checks, userinfo parsing) and a loopback issuer (exchange as the issuer sees it, refused code, wrong
  verifier, foreign issuer, redirect not followed, oversized reply).
- `crates/auth/tests/oidc_identity.rs` (Postgres): single use, TTL, provider binding, browser binding, the race,
  the sweep, and every identity rule of FR-006 (a magic-link account is never taken by a new subject, of this
  provider or another; an Ever ID-created account still opens with the magic link).
- `crates/api/tests/ever_id_sign_in.rs` (Postgres + loopback issuer): the whole door through the router, each
  refusal, and the switch (FR-001, FR-002).
- `crates/api/src/sign_in.rs` unit tests: the switch's parsing, every boot refusal.
- `apps/web/src/server/sign-in.ssr.test.tsx` and `apps/web/src/login-doors.ssr.test.tsx`: the cookie, the order of
  `Set-Cookie` writes, the off-site redirect guard, each failure, and the page with one or both doors.
