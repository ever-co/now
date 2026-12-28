// SPDX-License-Identifier: Apache-2.0
/**
 * The one thing every spec needs: a signed-in holder with a working second factor.
 *
 * Getting there is four real steps and the suite walks all four through the browser, because they
 * are exactly the steps a person walks and the interesting failures live between them (a session
 * that exists but holds nothing; a grant that exists but is inert; a factor that is enrolled but
 * not presented). Short-cutting any of them with a database write would test a state the product
 * cannot actually reach.
 *
 * The one step that is NOT done through the browser is the first grant — deliberately. `scope.grant`
 * is implied by no other capability, so nobody can grant it without already holding it: the first
 * grant has no self-service writer and is a documented hand-written INSERT
 * (`crates/db/bootstrap/staff_scope_bootstrap.sql`). The suite does what the runbook does.
 */

import { createHmac } from "node:crypto";
import type { Page } from "@playwright/test";
import { Client } from "pg";

import { E2E_API, E2E_DB, E2E_TOTP_KEY } from "./global-setup";

/** Runs one statement against the suite's own database. */
export async function sql<T = Record<string, unknown>>(
  text: string,
  values: unknown[] = [],
): Promise<T[]> {
  const client = new Client({ connectionString: E2E_DB });
  await client.connect();
  try {
    const result = await client.query(text, values);
    return result.rows as T[];
  } finally {
    await client.end();
  }
}

/** RFC 4648 base32, for the seed inside an `otpauth://` URI. */
function base32Decode(text: string): Buffer {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let bits = "";
  for (const character of text.replace(/=+$/, "").toUpperCase()) {
    const index = alphabet.indexOf(character);
    if (index >= 0) bits += index.toString(2).padStart(5, "0");
  }
  const bytes: number[] = [];
  for (let i = 0; i + 8 <= bits.length; i += 8)
    bytes.push(Number.parseInt(bits.slice(i, i + 8), 2));
  return Buffer.from(bytes);
}

/**
 * RFC 6238, six digits, 30-second step — the same algorithm `crates/auth/src/totp.rs` implements.
 *
 * Written independently here rather than imported: a test that computed its code with the code
 * under test would agree with it however wrong both were, which is the whole failure mode a second
 * implementation exists to catch.
 */
export function totpCode(secret: Buffer, at: number = Date.now()): string {
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(at / 1000 / 30)));
  const digest = createHmac("sha1", secret).update(counter).digest();
  // `?? 0` rather than `!`: the indices are always in range for a 20-byte HMAC digest, and
  // asserting that to the compiler buys nothing a default does not.
  const byte = (index: number) => digest[index] ?? 0;
  const offset = byte(digest.length - 1) & 0x0f;
  const binary =
    ((byte(offset) & 0x7f) << 24) |
    ((byte(offset + 1) & 0xff) << 16) |
    ((byte(offset + 2) & 0xff) << 8) |
    (byte(offset + 3) & 0xff);
  return String(binary % 1_000_000).padStart(6, "0");
}

/** The suite's TOTP key, decoded — the same bytes the API booted with. */
export const seedKey = Buffer.from(E2E_TOTP_KEY, "base64");

let counter = 0;
export function uniqueEmail(label: string): string {
  counter += 1;
  return `${label}-${Date.now()}-${counter}@example.test`;
}

/**
 * `fetch`, retried on a CONNECT failure.
 *
 * Not papering over a product fault: these calls go to 127.0.0.1 and the failure is always
 * `ETIMEDOUT` at connect, on a Windows host, under a suite that opens many short-lived
 * connections. A response of any status is returned untouched — only a transport failure is
 * retried, so a real 403 or 500 still fails the test it belongs to.
 */
async function connect(url: string, init?: RequestInit): Promise<Response> {
  let last: unknown;
  for (let attempt = 0; attempt < 5; attempt += 1) {
    try {
      return await fetch(url, init);
    } catch (error) {
      last = error;
      await new Promise((resolve) => setTimeout(resolve, 300));
    }
  }
  throw last;
}

/** Requests a staff link and returns the raw token from the dev mailbox. */
export async function magicLinkToken(email: string): Promise<string> {
  const response = await connect(`${E2E_API}/v1/staff/auth/login`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ email }),
  });
  if (!response.ok) throw new Error(`staff login returned ${response.status}`);
  const mail = await (
    await connect(`${E2E_API}/v1/dev/mail?to=${encodeURIComponent(email)}`)
  ).json();
  const token = /login\/verify\?token=([0-9a-f]+)/.exec(JSON.stringify(mail))?.[1];
  if (!token) throw new Error("no magic-link token in the dev mailbox");
  return token;
}

/** Signs in through the browser. The session is real and holds nothing yet. */
export async function signIn(page: Page, email: string): Promise<string> {
  const token = await magicLinkToken(email);
  await page.goto(`/login/verify?token=${token}`);
  const rows = await sql<{ id: string }>("SELECT id FROM account WHERE email = $1", [email]);
  const id = rows[0]?.id;
  if (!id) throw new Error("the sign-in did not create an account");
  return id;
}

/** The hand bootstrap, exactly as the runbook does it: granted_by ITSELF, no prior grantor. */
export async function grantByHand(accountId: string, scopes: string[]): Promise<void> {
  for (const scope of scopes) {
    await sql(
      `INSERT INTO account_scope (account_id, scope, granted_by) VALUES ($1, $2, $1)
       ON CONFLICT (account_id, scope) DO UPDATE SET revoked_at = NULL, revoked_by = NULL`,
      [accountId, scope],
    );
  }
}

/**
 * Enrols a factor and presents it, through the pages that do it.
 *
 * The seed is read from the provisioning URI the page renders — not from the database — because
 * that URI is what a person's authenticator actually receives. If the page rendered the wrong
 * seed, a test that read the database would still pass.
 */
export async function enrolAndPresent(page: Page): Promise<void> {
  await page.goto("/2fa");
  await page.getByRole("button", { name: /mint a seed/i }).click();
  const uri = await page.locator("p.verbatim").first().innerText();
  const secret = base32Decode(new URL(uri.trim()).searchParams.get("secret") ?? "");
  if (secret.length === 0) throw new Error(`no seed in the provisioning URI: ${uri.slice(0, 80)}`);
  await page.getByLabel("Six-digit code").fill(totpCode(secret));
  await page.getByLabel(/stored the ten recovery codes/i).check();
  await page.getByRole("button", { name: /complete enrolment/i }).click();
  await page.getByText(/every capability you hold is now live/i).waitFor();
}

/** The whole ladder: an account, a session, the named grants, and a live factor. */
export async function signedInHolder(
  page: Page,
  label: string,
  scopes: string[],
): Promise<{ id: string; email: string }> {
  const email = uniqueEmail(label);
  const id = await signIn(page, email);
  await grantByHand(id, scopes);
  await enrolAndPresent(page);
  return { id, email };
}
