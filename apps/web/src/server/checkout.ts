// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only checkout posture: does this deployment take payment at a checkout, and which legal
 * versions must a payment page display?
 *
 * # Why the answer comes from the API and not from this process's environment
 *
 * Every purchase control on the site has to be rendered one of two ways — hand off to Stripe's
 * Payment Element, or POST the direct money lane — and **only the API knows which one it will
 * accept**. An environment variable here answering the same question is a second source of truth,
 * and the moment one of the two deployments is updated without the other it produces the exact
 * failure this module exists to prevent: a buyer clicking "Place bid" and meeting a `402` from a
 * lane the page still believed was open. So the page asks the process that holds the fact.
 *
 * # The cache, and what happens when the API is down
 *
 * One fetch per process per {@link TTL_MS}, because this is consulted while rendering the busiest
 * pages on the site and the answer changes only when a deployment changes. Two failure rules, and
 * the difference between them matters:
 *
 * - **The first read failing yields `direct`** — today's behaviour, the one every existing e2e
 *   holds. A page that cannot reach the API is already broken; it must not additionally offer a
 *   card form it cannot prepare a payment for.
 * - **A later read failing keeps the last known answer** rather than silently falling back to
 *   `direct`. A blip must not flip live payment pages into a mode where the purchase control
 *   POSTs a lane that is answering `402`. Stale-but-known beats freshly-wrong.
 */

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** How long one answer is reused. Short enough that a deploy is picked up within a minute. */
const TTL_MS = 30_000;

/** How long the fetch may take before the page gives up on it and renders. */
const TIMEOUT_MS = 2_000;

/**
 * What a payment surface needs to know before it renders.
 *
 * `element` and `required` are deliberately separate, because they are separate settings on the
 * API: a deployment can have a rail while the direct lanes stay open (demo), and one that has no
 * rail can still be shutting its direct lanes during a cutover. The page renders differently for
 * each combination and must not have to guess one from the other.
 */
export type CheckoutPosture = {
  /** A checkout rail is installed: `POST /v1/checkout/intents` can prepare a payment. */
  readonly element: boolean;
  /** The direct money lanes answer `402`: a purchase must go through the checkout. */
  readonly required: boolean;
  /** The Terms version a payment page must display and echo back. */
  readonly tos: string;
  /** The Privacy Policy version, same contract. */
  readonly privacy: string;
  /** The disclosures version the API stamps on the row. */
  readonly disclosures: string;
};

/**
 * The posture a page falls back to when the API has never answered.
 *
 * Empty version strings rather than invented ones: a page that displays a version it did not read
 * from the API would be claiming to have shown legal text it never received. Element mode is off,
 * so nothing here is ever echoed back into a payment.
 */
const UNKNOWN: CheckoutPosture = {
  element: false,
  required: false,
  tos: "",
  privacy: "",
  disclosures: "",
};

let cached: CheckoutPosture | null = null;
let cachedAt = 0;
/** In-flight read, shared so a burst of concurrent renders makes one request, not one each. */
let inFlight: Promise<CheckoutPosture> | null = null;

/** Only the fields this module promises, and only when they are the shape they must be. */
function parse(body: unknown): CheckoutPosture | null {
  if (typeof body !== "object" || body === null) return null;
  const raw = body as Record<string, unknown>;
  const text = (key: string) => (typeof raw[key] === "string" ? (raw[key] as string) : "");
  const tos = text("tos");
  const privacy = text("privacy");
  // A rail with no legal versions to display is not a usable element posture: the API refuses any
  // `accept` other than the current pair, so a page that cannot state them cannot pay.
  const element = raw.checkout === true && tos !== "" && privacy !== "";
  return {
    element,
    required: raw.required === true,
    tos,
    privacy,
    disclosures: text("disclosures"),
  };
}

async function read(): Promise<CheckoutPosture> {
  try {
    const response = await fetch(`${API}/v1/checkout/terms`, {
      headers: { accept: "application/json" },
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    if (!response.ok) throw new Error(`terms: upstream returned ${response.status}`);
    const posture = parse(await response.json());
    if (posture === null) throw new Error("terms: unrecognised body");
    cached = posture;
    cachedAt = Date.now();
    return posture;
  } catch {
    // Keep the last known answer if there is one — see the module doc on why a blip must not flip
    // a live payment page's mode.
    return cached ?? UNKNOWN;
  } finally {
    inFlight = null;
  }
}

/**
 * The current posture, cached.
 *
 * Never throws: every caller is rendering a page that has to exist either way, and the two
 * fallbacks above are both honest states rather than errors.
 */
export async function checkoutPosture(): Promise<CheckoutPosture> {
  if (cached !== null && Date.now() - cachedAt < TTL_MS) return cached;
  inFlight ??= read();
  return inFlight;
}

/** Drops the cache. Exported for tests, which must not inherit another test's answer. */
export function resetCheckoutPosture(): void {
  cached = null;
  cachedAt = 0;
  inFlight = null;
}
