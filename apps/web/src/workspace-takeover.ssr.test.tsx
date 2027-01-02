// SPDX-License-Identifier: Apache-2.0
/**
 * Taking a workspace over, as the server sends it to a browser with JavaScript off (spec 047).
 *
 * The REAL route — `/dashboard/workspace` — rendered through `renderToStringAsync` with its real
 * server module (`~/server/workspace`); only the network is faked, answering as the Rust API does,
 * and every request is recorded so the forms the page draws can be posted through the server
 * functions the actions call.
 *
 * Held here, each with its control:
 *
 *  - a workspace set up for its owner is offered with the Terms of Service linked, a box that must
 *    be ticked and one button — and "Open a workspace" is not offered beside it; an ordinary
 *    invitation gets a plain accept and no box; with nothing pending there is no such panel;
 *  - the accept posts `accept_seller_terms` for the owner and an empty body for anyone else;
 *  - an owner who has taken over is shown what is left, in order, each step with where it is done;
 *    an admin is shown none of it;
 *  - the second factor is enrolled here: the setup key and the recovery codes are on the page that
 *    answered the form, and on no page rendered without that answer;
 *  - "route all" and "resume all" are offered only when there is something to route or resume;
 *  - the three things the forms DO — the accept's tick-box refusal, routing every unrouted account
 *    and resuming every paused one — run here against the API's answers: what is sent, what is
 *    not, and what is reported when the API refuses one account, or the list does not arrive.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { Window } from "happy-dom";
import { Suspense } from "solid-js";
import { type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { SESSION } = vi.hoisted(() => ({ SESSION: "sess-takeover" }));

// `@solidjs/start/http` pulls `server-only`, which this workspace does not install (see
// `meta-coverage.ssr.test.tsx`). The session cookie is the one thing read from it here.
vi.mock("@solidjs/start/http", () => ({
  getCookie: (name: string) => (name === "ever_now_session" ? SESSION : undefined),
  setCookie: () => {},
  deleteCookie: () => {},
  setHeader: () => {},
  getRequestEvent: () => undefined,
}));

import {
  factorConfirmAction,
  factorEnrolAction,
  factorRecoverAction,
} from "./dashboard/factor-panel";
import WorkspacePage from "./routes/dashboard/workspace";
import {
  acceptFromForm,
  acceptInvitation,
  confirmSecondFactor,
  enrolSecondFactor,
  recoverSecondFactor,
  resumeAll,
  routeAll,
} from "./server/workspace";

const SEED = "JBSWY3DPEHPK3PXPTAKEOVER";
const URI = `otpauth://totp/Ever%20Now:owner?secret=${SEED}&issuer=Ever%20Now`;
const CODES = Array.from({ length: 10 }, (_, index) => `rc-${index}-9f3k2`);

type Recorded = {
  method: string;
  path: string;
  query: string;
  headers: Record<string, string>;
  body: string;
};

let requests: Recorded[] = [];
let workspaces: unknown[] = [];
let invitations: unknown[] = [];
let role = "owner";
let factor: {
  staff?: boolean;
  available: boolean;
  enrolled: boolean;
  recovery_codes_left?: number;
} = {
  available: true,
  enrolled: false,
};
let termsAccepted = true;
let payees: unknown[] = [];
let accounts: Row[] = [];
/** The accounts list answers 503. */
let accountsFail = false;
/** How many accounts the list answers with per page. */
let pageSize = 200;
/** What the overview counts, when that is not the length of the list. */
let overviewCount: number | null = null;
/** Accounts the API refuses to resume for a reason of their own: id to sentence. */
let refusedResume: Record<string, string> = {};

type Row = {
  id: string;
  handle: string | null;
  paused: boolean;
  deactivated: boolean;
  payee: string | null;
  [key: string]: unknown;
};

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });

/** A refusal as the API sends one: a problem document with the code lifted out of the sentence. */
const problem = (status: number, code: string, sentence: string) =>
  json(status, {
    code,
    detail: `${code}: ${sentence}`,
    status,
    title: "Refused",
    type: "about:blank",
  });

const account = (id: string, over: Record<string, unknown> = {}): Row => ({
  id,
  handle: id,
  kind: "agent",
  paused: true,
  deactivated: false,
  suspended: false,
  payee: null,
  listing_version: "v1",
  ...over,
});

const PAYEE = {
  id: "payee_1",
  kind: "own",
  label: "Northwind Studio payouts",
  kyc: { can_receive: true, onboarding_complete: true, blocked_reason: null, requirements_due: [] },
  accounts_routed: 0,
  held_by_owner: true,
};

/** The Rust API, as far as this page asks it anything. */
async function fakeApi(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const url = new URL(String(input));
  const method = init?.method ?? "GET";
  requests.push({
    method,
    path: url.pathname,
    query: url.search,
    headers: Object.fromEntries(new Headers(init?.headers).entries()),
    body: typeof init?.body === "string" ? init.body : "",
  });
  const path = url.pathname;
  if (method === "GET") {
    if (path === "/v1/me") return json(200, { id: "acc-1", email: "o@example.test", handle: null });
    if (path === "/v1/my/workspaces") return json(200, { workspaces, invitations });
    if (path === "/v1/seller-workspace") {
      return json(200, {
        workspace: {
          id: "ws-1",
          name: "Northwind Studio",
          platform_entity: "ever-technologies-ltd",
          suspended: false,
          seller_terms_accepted: termsAccepted,
        },
        accounts: overviewCount ?? accounts.length,
        limits: { accounts: 1000 },
        payees,
        caller: { kind: "session", role, second_factor: factor },
      });
    }
    if (path === "/v1/seller-workspace/accounts") {
      if (accountsFail) return problem(503, "upstream", "the database did not answer");
      // Paged as the API pages: by the last id of the page before.
      const cursor = url.searchParams.get("cursor");
      const from = cursor ? accounts.findIndex((row) => row.id === cursor) + 1 : 0;
      const slice = accounts.slice(from, from + pageSize);
      const more = from + pageSize < accounts.length;
      return json(200, {
        accounts: slice,
        next_cursor: more ? (slice[slice.length - 1]?.id ?? null) : null,
      });
    }
    if (path === "/v1/seller-workspace/payees") return json(200, { payees });
    return json(404, { detail: "not found" });
  }
  if (path === "/v1/my/workspaces/ws-1/accept") {
    return json(200, { ok: true, workspace_id: "ws-1", role });
  }
  // The two writes the bulk forms make, answering as the API does.
  const routed = /^\/v1\/seller-workspace\/accounts\/([^/]+)\/payee$/.exec(path);
  if (routed && method === "PUT") {
    const row = accounts.find((candidate) => candidate.id === routed[1]);
    if (!row) return problem(404, "not_found", "no such account");
    row.payee = (JSON.parse(String(init?.body)) as { payee_id: string }).payee_id;
    return json(200, { ok: true });
  }
  const patched = /^\/v1\/seller-workspace\/accounts\/([^/]+)$/.exec(path);
  if (patched && method === "PATCH") {
    const row = accounts.find((candidate) => candidate.id === patched[1]);
    if (!row) return problem(404, "not_found", "no such account");
    const reason = refusedResume[row.id];
    if (reason) return problem(409, "account_suspended", reason);
    if (row.payee === null) {
      return problem(
        409,
        "payee_required",
        "route this account to a payee before putting it on sale: a sale needs somewhere to be paid",
      );
    }
    const routedTo = (payees as { id: string; kyc: { can_receive: boolean } }[]).find(
      (payee) => payee.id === row.payee,
    );
    if (!routedTo?.kyc.can_receive) {
      return problem(
        409,
        "payee_cannot_receive",
        "this account's payee cannot receive payouts yet: finish its onboarding before putting the account on sale",
      );
    }
    row.paused = false;
    return json(200, row);
  }
  if (path === "/v1/my/second-factor/enrol") {
    return json(200, { provisioning_uri: URI, recovery_codes: CODES, notice: "shown once" });
  }
  if (path === "/v1/my/second-factor/confirm") return json(200, { ok: true, enrolled: true });
  if (path === "/v1/my/second-factor/recover") {
    const sent = JSON.parse(String(init?.body)) as { code: string };
    if (sent.code !== CODES[3]) {
      return problem(
        403,
        "recovery_code_invalid",
        "that recovery code is not usable: it is wrong, already used, or from before your last enrolment",
      );
    }
    return json(200, { ok: true, enrolled: false, recovery_codes_left: 0, sessions_signed_out: 1 });
  }
  return json(404, { detail: "not found" });
}

beforeEach(() => {
  requests = [];
  workspaces = [{ id: "ws-1", name: "Northwind Studio", role: "owner" }];
  invitations = [];
  role = "owner";
  factor = { available: true, enrolled: false };
  termsAccepted = true;
  payees = [];
  accounts = [account("quill-archer"), account("mara-l")];
  accountsFail = false;
  pageSize = 200;
  overviewCount = null;
  refusedResume = {};
  vi.stubGlobal("fetch", fakeApi);
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** The flash submission SolidStart's server builds from its cookie (`initFromFlash`). */
type Flash = { input: unknown[]; url: string; pending: false; result: unknown };

async function page(flash?: Flash): Promise<Document> {
  const path = "/dashboard/workspace";
  const event = {
    request: new Request(`http://ever.test${path}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
    ...(flash ? { router: { submission: flash } } : {}),
  } as unknown as RequestEvent;
  const html = await provideRequestEvent(event, () =>
    renderToStringAsync(() => (
      <MetaProvider>
        <Suspense>
          <Router url={path}>
            <Route path={path} component={WorkspacePage} />
          </Router>
        </Suspense>
      </MetaProvider>
    )),
  );
  const window = new Window();
  // The hydration payload carries what the loaders returned; the tests below read the markup a
  // person sees, and one of them reads the payload on purpose.
  window.document.body.innerHTML = html;
  return window.document as unknown as Document;
}

const panel = (document: Document, testid: string) =>
  document.querySelector(`[data-testid="${testid}"]`);

const textOf = (node: Element | null) =>
  (node?.innerHTML ?? "")
    .replace(/<script[\s\S]*?<\/script>/g, " ")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ")
    .trim();

describe("a workspace that was set up for its owner", () => {
  beforeEach(() => {
    workspaces = [];
    invitations = [
      { id: "ws-1", name: "Northwind Studio", role: "owner", seller_terms_accepted: false },
    ];
  });

  it("is offered with the terms linked, a box to tick, and one button", async () => {
    const document = await page();
    const offer = panel(document, "workspace-invitation");
    expect(offer?.getAttribute("data-invitation")).toBe("ws-1");
    expect(offer?.querySelector("h2")?.textContent).toBe("Northwind Studio is yours to take over");
    const text = textOf(offer);
    expect(text).toContain("Until you accept, you see nothing of it here");
    expect(text).toContain(
      "Accepting makes you its owner and accepts the Terms of Service for every seller account it holds.",
    );
    expect(offer?.querySelector('a[href="/tos"]')?.textContent).toBe("Terms of Service");
    const form = offer?.querySelector("form");
    expect(form?.getAttribute("method")).toBe("post");
    expect(form?.querySelector('input[name="w"]')?.getAttribute("value")).toBe("ws-1");
    expect(form?.querySelector('input[name="takeover"]')?.getAttribute("value")).toBe("1");
    const box = form?.querySelector('input[type="checkbox"][name="terms"]');
    expect(box?.hasAttribute("required")).toBe(true);
    // Not ticked for them: accepting is the owner's act.
    expect(box?.hasAttribute("checked")).toBe(false);
    expect(form?.querySelector("button")?.textContent).toBe("Accept and take over");
  });

  it("does not offer to open a second workspace beside it", async () => {
    const document = await page();
    expect(panel(document, "workspace-create")?.hasAttribute("hidden")).toBe(true);
    // The control: with nothing pending, the same person is offered "Open a workspace".
    invitations = [];
    const empty = await page();
    expect(panel(empty, "workspace-invitation")).toBeNull();
    expect(panel(empty, "workspace-create")?.hasAttribute("hidden")).toBe(false);
  });

  it("shows nothing of the workspace before the accept", async () => {
    const document = await page();
    for (const hidden of ["workspace-overview", "workspace-accounts", "workspace-setup"]) {
      expect(panel(document, hidden)).toBeNull();
    }
    expect(requests.some((request) => request.path === "/v1/seller-workspace")).toBe(false);
  });
});

describe("an ordinary invitation", () => {
  it("is a plain accept, with no terms to tick", async () => {
    workspaces = [];
    invitations = [{ id: "ws-1", name: "Atlas Works", role: "admin" }];
    const offer = panel(await page(), "workspace-invitation");
    expect(offer?.querySelector("h2")?.textContent).toBe("You are invited to Atlas Works");
    expect(textOf(offer)).toContain("As an admin.");
    expect(offer?.querySelector('input[name="terms"]')).toBeNull();
    expect(offer?.querySelector('input[name="takeover"]')).toBeNull();
    expect(offer?.querySelector("button")?.textContent).toBe("Accept the invitation");
  });

  it("does not take 'Open a workspace' away: joining the inviter is not the only way on", async () => {
    // Anybody can be invited by anybody, and there is no way to decline. Hiding the form behind
    // somebody else's invitation would leave the invitee one button: theirs.
    workspaces = [];
    invitations = [{ id: "ws-9", name: "Atlas Works", role: "member" }];
    const document = await page();
    expect(panel(document, "workspace-invitation")).not.toBeNull();
    expect(panel(document, "workspace-create")?.hasAttribute("hidden")).toBe(false);
    // The control: a workspace set up FOR them, beside the same invitation, does hide it.
    invitations = [
      { id: "ws-9", name: "Atlas Works", role: "member" },
      { id: "ws-1", name: "Northwind Studio", role: "owner", seller_terms_accepted: false },
    ];
    expect(panel(await page(), "workspace-create")?.hasAttribute("hidden")).toBe(true);
  });
});

describe("the accept as the API receives it", () => {
  it("carries the owner's acceptance of the terms, and nothing for anyone else", async () => {
    await acceptInvitation("ws-1", true);
    await acceptInvitation("ws-1", false);
    const sent = requests.filter((request) => request.path === "/v1/my/workspaces/ws-1/accept");
    expect(sent.map((request) => [request.method, request.body])).toEqual([
      ["POST", '{"accept_seller_terms":true}'],
      ["POST", "{}"],
    ]);
    expect(sent[0]?.headers["x-ever-now-session"]).toBe(SESSION);
  });

  it("is refused by the form's own check when the owner's box is not ticked, with no call made", async () => {
    const refused = await acceptFromForm("ws-1", true, false);
    expect(refused).toEqual({ ok: false, error: "Tick the box to accept the Terms of Service." });
    expect(requests).toEqual([]);

    // The controls: ticked, it is sent with the acceptance; an ordinary invitation has no box.
    expect((await acceptFromForm("ws-1", true, true)).ok).toBe(true);
    expect((await acceptFromForm("ws-1", false, false)).ok).toBe(true);
    expect(requests.map((request) => request.body)).toEqual(['{"accept_seller_terms":true}', "{}"]);
  });
});

describe("what an owner has left after taking over", () => {
  it("is listed in order, each unfinished step with where it is done", async () => {
    const setup = panel(await page(), "workspace-setup");
    const steps = [...(setup?.querySelectorAll("[data-step]") ?? [])];
    expect(
      steps.map((step) => [step.getAttribute("data-step"), step.getAttribute("data-done")]),
    ).toEqual([
      ["terms", "yes"],
      ["payee", "no"],
      ["route", "no"],
      ["resume", "no"],
    ]);
    expect(steps[1]?.querySelector("a")?.getAttribute("href")).toBe("#workspace-payees");
    expect(steps[0]?.querySelector("a")).toBeNull();
    expect(textOf(setup)).toContain("2 accounts have no payee.");
  });

  it("is gone once nothing is left even with 2FA off", async () => {
    factor = { available: true, enrolled: false };
    payees = [PAYEE];
    accounts = [account("quill-archer", { paused: false, payee: "payee_1" })];
    expect(panel(await page(), "workspace-setup")).toBeNull();
  });

  it("keeps unavailable sections separate from empty results and offers members a read-only view", async () => {
    const owner = await page();
    expect(textOf(panel(owner, "workspace-sales"))).toContain("could not be loaded");
    expect(textOf(panel(owner, "workspace-payees"))).toContain("No payees attached yet.");
    expect(panel(owner, "workspace-members")?.querySelector("form")).not.toBeNull();
    role = "member";
    const member = await page();
    expect(panel(member, "workspace-members")?.querySelector("form")).toBeNull();
    expect(panel(member, "workspace-credentials")).toBeNull();
    expect(panel(member, "workspace-audit")).toBeNull();
    expect(
      panel(member, "workspace-accounts")?.querySelector("tr[data-account] a")?.textContent,
    ).toBe("View");
  });

  it("is not shown to an admin, who can do none of it", async () => {
    role = "admin";
    workspaces = [{ id: "ws-1", name: "Northwind Studio", role: "admin" }];
    const document = await page();
    expect(panel(document, "workspace-setup")).toBeNull();
    expect(panel(document, "workspace-factor")).toBeNull();
    // The control: the same page for the owner has both.
    role = "owner";
    workspaces = [{ id: "ws-1", name: "Northwind Studio", role: "owner" }];
    const owner = await page();
    expect(panel(owner, "workspace-setup")).not.toBeNull();
    expect(panel(owner, "workspace-factor")).not.toBeNull();
  });
});

describe("the second factor, enrolled on this page", () => {
  it("only requests codes for protected actions and keeps staff setup on the admin site", async () => {
    const fields = (doc: Document) =>
      doc.querySelectorAll('section:not(#workspace-factor) input[name="code"][required]');
    expect(fields(await page())).toHaveLength(0);
    factor = { available: true, enrolled: true };
    expect(fields(await page()).length).toBeGreaterThan(0);
    factor = { available: false, enrolled: true };
    expect(panel(await page(), "workspace-credentials")?.querySelector("form")).toBeNull();
    factor = { available: true, enrolled: false, staff: true };
    const staff = await page();
    expect(textOf(panel(staff, "workspace-factor"))).toContain("admin site");
    expect(panel(staff, "workspace-factor")?.querySelector("form")).toBeNull();
  });

  it("offers to set one up, and asks for the current code only to replace one", async () => {
    const fresh = panel(await page(), "workspace-factor");
    expect(fresh?.querySelector("button")?.textContent).toBe("Set up a second factor");
    expect(fresh?.querySelector('input[name="code"]')).toBeNull();
    factor = { available: true, enrolled: true };
    const has = panel(await page(), "workspace-factor");
    expect(has?.querySelector("button")?.textContent).toBe("Replace your second factor");
    expect(has?.querySelector('input[name="code"]')?.hasAttribute("required")).toBe(true);
  });

  it("says so, and offers no form, where the deployment has none", async () => {
    factor = { available: false, enrolled: false };
    const none = panel(await page(), "workspace-factor");
    expect(none?.querySelector("[data-factor-unavailable]")).not.toBeNull();
    expect(none?.querySelector("form")).toBeNull();
  });

  it("shows the setup key and the recovery codes on the page that answered the form", async () => {
    const result = await enrolSecondFactor("");
    expect(result.ok).toBe(true);
    const answered = panel(
      await page({ input: [[]], url: factorEnrolAction.url, pending: false, result }),
      "workspace-factor",
    );
    const qr = answered?.querySelector('[data-testid="workspace-factor-qr"]');
    expect(qr?.getAttribute("src")).toMatch(/^data:image\/gif;base64,/);
    expect(qr?.getAttribute("alt")).toContain("authenticator");
    expect(answered?.querySelector('[data-testid="workspace-factor-key"]')?.textContent).toBe(SEED);
    const codes = [
      ...(answered?.querySelectorAll('[data-testid="workspace-factor-codes"] code') ?? []),
    ];
    expect(codes.map((code) => code.textContent)).toEqual(CODES);
    // The link is the provisioning URI itself, whole: found by its words, held to its address.
    const open = [...(answered?.querySelectorAll("a") ?? [])].find(
      (link) => link.textContent === "Open it in an authenticator on this device",
    );
    expect(open?.getAttribute("href")).toBe(URI);
    const confirm = answered?.querySelector("form[data-factor-confirm]");
    expect(confirm?.querySelector('input[name="code"]')?.hasAttribute("required")).toBe(true);
    expect(confirm?.querySelector('input[name="saved"]')?.hasAttribute("required")).toBe(true);
    // No current code was sent: there was no factor to replace.
    const enrol = requests.find((request) => request.path === "/v1/my/second-factor/enrol");
    expect(enrol?.headers["ever-now-second-factor"]).toBeUndefined();
  });

  it("shows neither on any page rendered without that answer (the control)", async () => {
    const document = await page();
    expect(document.querySelector('[data-testid="workspace-factor-qr"]')).toBeNull();
    expect(document.body.innerHTML).not.toContain(SEED);
    expect(document.body.innerHTML).not.toContain(CODES[0]);
  });

  it("confirms with a live code and the person's word that the codes are saved", async () => {
    const result = await confirmSecondFactor("123456", true);
    const sent = requests.find((request) => request.path === "/v1/my/second-factor/confirm");
    expect(sent?.body).toBe('{"code":"123456","codes_acknowledged":true}');
    const done = panel(
      await page({ input: [[]], url: factorConfirmAction.url, pending: false, result }),
      "workspace-factor",
    );
    expect(done?.querySelector('[data-testid="workspace-factor-done"]')?.textContent).toBe(
      "Your second factor is set up.",
    );
  });

  it("replaces a live factor only with its current code in the header", async () => {
    await enrolSecondFactor("654321");
    const enrol = requests.find((request) => request.path === "/v1/my/second-factor/enrol");
    expect(enrol?.headers["ever-now-second-factor"]).toBe("654321");
  });

  it("says, before the button, that the current one works until the new one is confirmed", async () => {
    factor = { available: true, enrolled: true };
    const has = textOf(panel(await page(), "workspace-factor"));
    expect(has).toContain(
      "Your current app and recovery codes keep working until you confirm the new app",
    );
  });

  it("says that the current one still works when a replacement's confirm lost its key", async () => {
    factor = { available: true, enrolled: true };
    const result = { ok: false as const, error: "the code is not valid" };
    const refused = panel(
      await page({ input: [[]], url: factorConfirmAction.url, pending: false, result }),
      "workspace-factor",
    );
    const restart = refused?.querySelector("[data-factor-restart]")?.textContent;
    expect(restart).toContain("Your current authenticator and its recovery codes still work");
    expect(restart).toContain("Replace it again to get a new key");
  });

  it("says to set up again when a confirm fails on a page that no longer has the key", async () => {
    // JavaScript off: the page that answers a mistyped code is a new page, and the key that was
    // shown once is not on it. The refusal alone would leave nothing to press.
    const result = { ok: false as const, error: "the code is not valid" };
    const refused = panel(
      await page({ input: [[]], url: factorConfirmAction.url, pending: false, result }),
      "workspace-factor",
    );
    expect(textOf(refused)).toContain("the code is not valid");
    expect(refused?.querySelector("[data-factor-restart]")?.textContent).toContain(
      "Set up again to get a new key",
    );
    expect(refused?.querySelector("form[data-factor-enrol] button")?.textContent).toBe(
      "Set up a second factor",
    );
    expect(refused?.querySelector('[data-testid="workspace-factor-done"]')).toBeNull();
  });
});

describe("thirty-eight accounts are one form, not thirty-eight", () => {
  const buttonsOf = (element: Element | null | undefined) =>
    [...(element?.querySelectorAll("button") ?? [])].map((button) => button.textContent);

  it("offers to route every unrouted account once a payee exists, and to resume only the routed ones", async () => {
    // Two paused accounts and no payee: nothing can be resumed in one go, and the page says why
    // instead of offering a button that would put listings on sale with nowhere to be paid.
    const without = await page();
    const accountsPanel = panel(without, "workspace-accounts");
    expect(buttonsOf(accountsPanel).join("|")).not.toContain("Resume selling on");
    expect(textOf(accountsPanel)).toContain("2 listed and paused");
    expect(accountsPanel?.querySelector("[data-resume-waiting]")?.textContent).toContain(
      "2 need a payee before sales can resume.",
    );
    // No payee yet: nothing to route to, so no such form.
    expect(textOf(panel(without, "workspace-payees"))).not.toContain("Route all");

    payees = [PAYEE];
    const withPayee = panel(await page(), "workspace-payees");
    expect(buttonsOf(withPayee)).toContain("Route all 2");
    expect(textOf(withPayee)).toContain("Pay the 2 accounts that have no payee to");

    // One of the two routed: the button is for that one, and the other is said to wait.
    accounts = [
      account("quill-archer", { payee: "payee_1" }),
      account("mara-l", { kind: "human" }),
    ];
    const mixed = panel(await page(), "workspace-accounts");
    expect(buttonsOf(mixed)).toContain("Resume selling on the 1 with a payee");
    expect(mixed?.querySelector("[data-resume-waiting]")?.textContent).toContain(
      "1 needs a payee before sales can resume.",
    );

    // Both routed: one form for all of them, and nothing is said to wait.
    accounts = [
      account("quill-archer", { payee: "payee_1" }),
      account("mara-l", { kind: "human", payee: "payee_1" }),
    ];
    const routed = panel(await page(), "workspace-accounts");
    expect(buttonsOf(routed)).toContain("Resume selling on all 2");
    expect(routed?.querySelector("[data-resume-waiting]")).toBeNull();
  });

  it("does not offer to resume an account whose payee is still onboarding", async () => {
    // Attached is not payable: the API refuses the resume until the payee can receive, so the
    // page does not offer it and says what the listing waits for.
    payees = [{ ...PAYEE, kyc: { ...PAYEE.kyc, can_receive: false, onboarding_complete: false } }];
    accounts = [
      account("quill-archer", { payee: "payee_1" }),
      account("mara-l", { payee: "payee_1" }),
    ];
    const accountsPanel = panel(await page(), "workspace-accounts");
    expect(buttonsOf(accountsPanel).join("|")).not.toContain("Resume selling on");
    expect(accountsPanel?.querySelector("[data-resume-waiting]")?.textContent).toContain(
      "2 need a payee before sales can resume.",
    );
  });

  it("offers one account's route form only a payee that can be paid", async () => {
    const pending = {
      ...PAYEE,
      id: "payee_pending",
      label: "Not onboarded yet",
      kyc: { ...PAYEE.kyc, can_receive: false, onboarding_complete: false },
    };
    const editorOf = async () => {
      const path = "/dashboard/workspace";
      const event = {
        request: new Request(`http://ever.test${path}?w=ws-1&account=quill-archer`),
        response: { status: 200, headers: new Headers() },
        locals: {},
      } as unknown as RequestEvent;
      const html = await provideRequestEvent(event, () =>
        renderToStringAsync(() => (
          <MetaProvider>
            <Suspense>
              <Router url={`${path}?w=ws-1&account=quill-archer`}>
                <Route path={path} component={WorkspacePage} />
              </Router>
            </Suspense>
          </MetaProvider>
        )),
      );
      const window = new Window();
      window.document.body.innerHTML = html;
      return panel(window.document as unknown as Document, "workspace-account-editor");
    };
    payees = [pending, PAYEE];
    const editor = await editorOf();
    const offered = [...(editor?.querySelectorAll('select[name="payee"] option') ?? [])].map(
      (option) => option.textContent,
    );
    expect(offered).toEqual(["Northwind Studio payouts"]);
    expect(editor?.querySelector("[data-route-none]")).toBeNull();

    // None can receive: nothing to choose, the button is off, and the page says where to go.
    payees = [pending];
    const none = await editorOf();
    expect(none?.querySelectorAll('select[name="payee"] option').length).toBe(0);
    expect(none?.querySelector("[data-route-none]")?.textContent).toContain(
      "No payee here can receive payouts yet",
    );
    const route = [...(none?.querySelectorAll("button") ?? [])].find(
      (button) => button.textContent === "Route payouts",
    );
    expect(route?.hasAttribute("disabled")).toBe(true);
  });

  it("offers 'Route all' only a payee that can be paid, and says so when none can", async () => {
    const pending = {
      ...PAYEE,
      id: "payee_pending",
      label: "Not onboarded yet",
      kyc: { ...PAYEE.kyc, can_receive: false, onboarding_complete: false },
    };
    payees = [pending, PAYEE];
    const both = panel(await page(), "workspace-payees");
    // The first `select[name="payee"]` in this panel is the bulk form's.
    const bulk = both?.querySelector('form.dash-form select[name="payee"]');
    expect(
      [...(bulk?.querySelectorAll("option") ?? [])].map((option) => option.textContent),
    ).toEqual(["Northwind Studio payouts"]);
    expect(both?.querySelector("[data-route-waiting]")).toBeNull();

    payees = [pending];
    const none = panel(await page(), "workspace-payees");
    expect(buttonsOf(none).join("|")).not.toContain("Route all");
    expect(none?.querySelector("[data-route-waiting]")?.textContent).toContain(
      "no payee here can receive payouts yet",
    );
  });

  it("offers neither when every account is routed and on sale (the control)", async () => {
    payees = [PAYEE];
    accounts = [account("quill-archer", { paused: false, payee: "payee_1" })];
    const document = await page();
    expect(textOf(panel(document, "workspace-accounts"))).not.toContain("Resume selling on");
    expect(textOf(panel(document, "workspace-payees"))).not.toContain("Route all");
  });

  it("offers neither to a member, who reads", async () => {
    role = "member";
    workspaces = [{ id: "ws-1", name: "Northwind Studio", role: "member" }];
    payees = [PAYEE];
    accounts = [
      account("quill-archer", { payee: "payee_1" }),
      account("mara-l", { payee: "payee_1" }),
    ];
    const document = await page();
    expect(textOf(panel(document, "workspace-accounts"))).not.toContain("Resume selling on");
    expect(textOf(panel(document, "workspace-payees"))).not.toContain("Route all");
  });
});

describe("the accounts, when they could not all be read", () => {
  const stepsOf = (document: Document) =>
    Object.fromEntries(
      [...(panel(document, "workspace-setup")?.querySelectorAll("[data-step]") ?? [])].map(
        (step) => [step.getAttribute("data-step"), step.getAttribute("data-done")],
      ),
    );

  it("are a failure the page shows, never an empty workspace with nothing left to do", async () => {
    factor = { available: true, enrolled: true };
    payees = [PAYEE];
    accountsFail = true;
    const document = await page();
    expect(
      panel(document, "workspace-accounts")?.querySelector("[data-accounts-unread]"),
    ).not.toBeNull();
    // An owner with everything else done is NOT told the accounts are routed and on sale.
    expect(stepsOf(document)).toMatchObject({ route: "no", resume: "no" });
    expect(textOf(panel(document, "workspace-setup"))).toContain("could not be read just now");
    expect(textOf(panel(document, "workspace-accounts"))).not.toContain("Resume selling on");
    expect(textOf(panel(document, "workspace-payees"))).not.toContain("Route all");

    // The control: the same owner, the list arriving, every account routed and on sale.
    accountsFail = false;
    accounts = [account("quill-archer", { paused: false, payee: "payee_1" })];
    const whole = await page();
    expect(panel(whole, "workspace-accounts")?.querySelector("[data-accounts-unread]")).toBeNull();
    expect(panel(whole, "workspace-setup")).toBeNull();
  });

  it("are read page by page, and a list shorter than the overview's count is not trusted", async () => {
    factor = { available: true, enrolled: true };
    payees = [PAYEE];
    accounts = ["a", "b", "c", "d", "e"].map((id) => account(id, { payee: "payee_1" }));
    pageSize = 2;
    const paged = await page();
    // Three pages, by cursor, and all five accounts are on the page.
    const cursors = requests
      .filter((request) => request.path === "/v1/seller-workspace/accounts")
      .map((request) => request.query);
    expect(cursors.slice(0, 3)).toEqual([
      "?limit=200",
      "?limit=200&cursor=b",
      "?limit=200&cursor=d",
    ]);
    expect(panel(paged, "workspace-accounts")?.querySelectorAll("tr[data-account]").length).toBe(5);
    expect(textOf(panel(paged, "workspace-accounts"))).toContain("Resume selling on all 5");

    // The overview counts more than arrived: the list is not the whole of it.
    overviewCount = 7;
    const short = await page();
    expect(
      panel(short, "workspace-accounts")?.querySelector("[data-accounts-unread]"),
    ).not.toBeNull();
    expect(stepsOf(short)).toMatchObject({ route: "no", resume: "no" });
  });
});

describe("routing every unrouted account", () => {
  const puts = () =>
    requests.filter((request) => request.method === "PUT").map((request) => request.path);

  it("routes the accounts with no payee, each once, and no other", async () => {
    payees = [PAYEE];
    accounts = [
      account("a"),
      account("b", { payee: "payee_other" }),
      account("c", { deactivated: true }),
      account("d", { handle: null }),
      account("e"),
    ];
    pageSize = 2;
    const done = await routeAll("ws-1", "payee_1");
    expect(done).toEqual({ ok: true, value: { changed: 2 } });
    expect(puts()).toEqual([
      "/v1/seller-workspace/accounts/a/payee",
      "/v1/seller-workspace/accounts/e/payee",
    ]);
    expect(accounts.map((row) => row.payee)).toEqual([
      "payee_1",
      "payee_other",
      null,
      null,
      "payee_1",
    ]);
  });

  it("refuses a payee that cannot be paid yet, and one the workspace does not hold, writing nothing", async () => {
    payees = [{ ...PAYEE, kyc: { ...PAYEE.kyc, can_receive: false } }];
    const pending = await routeAll("ws-1", "payee_1");
    expect(pending.ok).toBe(false);
    expect(pending.ok ? "" : pending.error).toContain("cannot receive payouts yet");
    const stranger = await routeAll("ws-1", "payee_someone_elses");
    expect(stranger.ok ? "" : stranger.error).toBe("Choose one of this workspace's payees.");
    expect(puts()).toEqual([]);
  });

  it("says the accounts could not be read, instead of '0 routed'", async () => {
    payees = [PAYEE];
    accountsFail = true;
    const done = await routeAll("ws-1", "payee_1");
    expect(done.ok).toBe(false);
    expect(done.ok ? "" : done.error).toContain("could not be read");
    expect(puts()).toEqual([]);
  });
});

describe("resuming every paused account", () => {
  const patches = () =>
    requests.filter((request) => request.method === "PATCH").map((request) => request.path);

  it("reports what the API answered for each, and does not stop at a refusal", async () => {
    accounts = [
      account("a"), // no payee: the API wants one first
      account("b", { payee: "payee_1" }),
      account("c", { payee: "payee_1" }), // refused for a reason of its own
      account("d", { payee: "payee_1" }),
      account("e", { payee: "payee_1", paused: false }), // already on sale: not asked
      account("f", { payee: "payee_1", deactivated: true }), // deactivated: not asked
    ];
    accounts.push(account("g", { payee: "payee_pending" })); // its payee is still onboarding
    payees = [PAYEE, { ...PAYEE, id: "payee_pending", kyc: { ...PAYEE.kyc, can_receive: false } }];
    refusedResume = { c: "this account is suspended by Ever Now" };
    const done = await resumeAll("ws-1");
    expect(done).toEqual({
      ok: true,
      value: {
        changed: 2,
        // One with no payee and one whose payee cannot receive: both wait, under their own codes.
        waiting: 2,
        failed: ["@c: this account is suspended by Ever Now"],
      },
    });
    // Every paused account was asked, in order, the ones after a refusal included.
    expect(patches()).toEqual(
      ["a", "b", "c", "d", "g"].map((id) => `/v1/seller-workspace/accounts/${id}`),
    );
    expect(
      requests.filter((request) => request.method === "PATCH").map((request) => request.body),
    ).toEqual(Array.from({ length: 5 }, () => '{"paused":false}'));
    expect(accounts.map((row) => row.paused)).toEqual([
      true,
      false,
      true,
      false,
      false,
      true,
      true,
    ]);
  });

  it("asks the API for an account the page would have called waiting: the API decides, not the page", async () => {
    // The page's own list says "no payee" for both. The action does not filter by it: it asks,
    // and reports the API's two refusals as waiting.
    const done = await resumeAll("ws-1");
    expect(done).toEqual({ ok: true, value: { changed: 0, waiting: 2, failed: [] } });
    expect(patches()).toHaveLength(2);
    expect(accounts.every((row) => row.paused)).toBe(true);
  });

  it("reads every page before it acts", async () => {
    payees = [PAYEE];
    accounts = ["a", "b", "c", "d", "e"].map((id) => account(id, { payee: "payee_1" }));
    pageSize = 2;
    const done = await resumeAll("ws-1");
    expect(done.ok && done.value.changed).toBe(5);
  });

  it("says the accounts could not be read, instead of '0 resumed'", async () => {
    accountsFail = true;
    const done = await resumeAll("ws-1");
    expect(done.ok).toBe(false);
    expect(done.ok ? "" : done.error).toContain("could not be read");
    expect(patches()).toEqual([]);
    // And a list shorter than the overview's count is the same failure.
    accountsFail = false;
    overviewCount = 9;
    expect((await resumeAll("ws-1")).ok).toBe(false);
    expect(patches()).toEqual([]);
  });
});

describe("getting back in without the authenticator", () => {
  it("offers a recovery code only to an owner who has a factor, and says how many are left", async () => {
    // No factor yet: there is nothing to recover from, and no such form.
    const fresh = panel(await page(), "workspace-factor");
    expect(fresh?.querySelector("form[data-factor-recover]")).toBeNull();

    factor = { available: true, enrolled: true, recovery_codes_left: 10 };
    const has = panel(await page(), "workspace-factor");
    const form = has?.querySelector("form[data-factor-recover]");
    expect(form?.getAttribute("method")).toBe("post");
    expect(form?.querySelector('input[name="recovery"]')?.hasAttribute("required")).toBe(true);
    expect(form?.querySelector("button")?.textContent).toBe("Use a recovery code");
    // What the code does is said before it is spent: it ends the factor, it does not replace a code.
    expect(textOf(form ?? null)).toContain("turns this second factor off");
    expect(textOf(form ?? null)).toContain("signs every other session of your account out");
    expect(textOf(form ?? null)).toContain("It does not stand in for a code from the app.");
    expect(form?.querySelector("[data-factor-codes-left]")?.textContent).toBe(
      "You have 10 recovery codes left.",
    );
    // One left reads in the singular; an API that sends no count gets no sentence about it.
    factor = { available: true, enrolled: true, recovery_codes_left: 1 };
    expect(
      panel(await page(), "workspace-factor")?.querySelector("[data-factor-codes-left]")
        ?.textContent,
    ).toBe("You have 1 recovery code left.");
    factor = { available: true, enrolled: true };
    expect(
      panel(await page(), "workspace-factor")?.querySelector("[data-factor-codes-left]"),
    ).toBeNull();
  });

  it("sends the code once, in the body, and shows what the API answered", async () => {
    const result = await recoverSecondFactor(CODES[3] ?? "");
    const sent = requests.filter((request) => request.path === "/v1/my/second-factor/recover");
    expect(sent.map((request) => [request.method, request.body])).toEqual([
      ["POST", JSON.stringify({ code: CODES[3] })],
    ]);
    // In the body, never in a header or the address.
    expect(JSON.stringify(sent[0]?.headers)).not.toContain(CODES[3]);
    expect(sent[0]?.query).toBe("");
    expect(result).toEqual({
      ok: true,
      value: { ok: true, enrolled: false, recovery_codes_left: 0, sessions_signed_out: 1 },
    });

    // The page that answers the form: the factor is off, the count is said, and the way on is
    // "Set up a second factor", with no old code asked for.
    factor = { available: true, enrolled: false, recovery_codes_left: 0 };
    const answered = panel(
      await page({ input: [[]], url: factorRecoverAction.url, pending: false, result }),
      "workspace-factor",
    );
    const said = answered?.querySelector('[data-testid="workspace-factor-recovered"]');
    expect(textOf(said ?? null)).toContain(
      "That recovery code is spent and your second factor is off.",
    );
    expect(textOf(said ?? null)).toContain("the 1 other session of your account was signed out.");
    expect(textOf(said ?? null)).toContain("The other recovery codes of that set no longer work");
    expect(textOf(said ?? null)).toContain("We sent a notification to your email");
    expect(answered?.querySelector("form[data-factor-enrol] button")?.textContent).toBe(
      "Set up a second factor",
    );
    expect(answered?.querySelector('form[data-factor-enrol] input[name="code"]')).toBeNull();
    // The spent code is on no page.
    expect(answered?.innerHTML).not.toContain(CODES[3]);
  });

  it("shows the API's refusal for a code that is not usable, and keeps the form", async () => {
    const result = await recoverSecondFactor("not-one-of-mine");
    expect(result.ok).toBe(false);
    factor = { available: true, enrolled: true, recovery_codes_left: 10 };
    const refused = panel(
      await page({ input: [[]], url: factorRecoverAction.url, pending: false, result }),
      "workspace-factor",
    );
    expect(refused?.querySelector("[data-factor-recover-refused]")?.textContent).toContain(
      "that recovery code is not usable",
    );
    expect(refused?.querySelector("form[data-factor-recover]")).not.toBeNull();
    expect(refused?.querySelector('[data-testid="workspace-factor-recovered"]')).toBeNull();
  });
});
