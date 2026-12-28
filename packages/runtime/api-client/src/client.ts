// SPDX-License-Identifier: Apache-2.0
import { OPERATIONS, type Operation } from "./generated.ts";
import { problemFrom } from "./problem.ts";

/** The `{name}` segments of a path template, as a union of their names. */
type ParamNames<Path extends string> = Path extends `${string}{${infer Name}}${infer Rest}`
  ? Name | ParamNames<Rest>
  : never;

type PathOf<O extends Operation> = (typeof OPERATIONS)[O]["path"];

/** The path parameters one operation needs, each a string. */
export type PathParams<O extends Operation> = {
  readonly [Name in ParamNames<PathOf<O>>]: string;
};

/** Query-string values. `undefined` and `null` are left out of the URL, never sent as text. */
export type Query = Readonly<Record<string, string | number | boolean | null | undefined>>;

type Common = {
  readonly query?: Query;
  /**
   * A JSON body, serialised with `JSON.stringify`. Money is integer minor units beside its
   * currency, exactly as the API sends it — never divide by 100 without reading the currency.
   */
  readonly body?: unknown;
  readonly signal?: AbortSignal;
};

/** What one call takes. `path` is required exactly when the operation's path has parameters. */
export type RequestOptions<O extends Operation> = [ParamNames<PathOf<O>>] extends [never]
  ? Common
  : Common & { readonly path: PathParams<O> };

/** The rest-argument form, so an operation with no parameters can be called with nothing. */
export type RequestArgs<O extends Operation> = [ParamNames<PathOf<O>>] extends [never]
  ? [options?: RequestOptions<O>]
  : [options: RequestOptions<O>];

export type ClientOptions = {
  /** The deployment's origin, e.g. `https://now.ever.co`. Every route sits on the site's origin. */
  readonly baseUrl: string;
  /**
   * An operator API key (`ever_now_live_…`), sent as `Authorization: Bearer`. Omit it for the public
   * reads. The API refuses a request that presents two credentials, so this client presents one.
   */
  readonly apiKey?: string;
  /** The `fetch` to call. Defaults to the global one, which Node 20+, Deno, Bun and edge runtimes carry. */
  readonly fetch?: typeof fetch;
};

export type EverNowClient = {
  /** The origin every call goes to, without a trailing slash. */
  readonly baseUrl: string;
  /** The absolute URL an operation would be called at. Throws on a missing path parameter. */
  url<O extends Operation>(operation: O, ...args: RequestArgs<O>): string;
  /**
   * Calls an operation and hands back the `Response` whatever its status — for the routes that
   * answer an image, a redirect or a stream rather than JSON.
   */
  raw<O extends Operation>(operation: O, ...args: RequestArgs<O>): Promise<Response>;
  /**
   * Calls an operation and returns its decoded body: parsed JSON for a JSON response, the text
   * otherwise, `undefined` for an empty one. Any non-2xx throws a `EverNowProblem`.
   *
   * **It never retries.** A retried write that the API already applied is a second purchase, and
   * whether a failed call is safe to repeat is the caller's decision, made with the idempotency
   * key the caller holds (`idempotencyKey()`).
   */
  request<O extends Operation>(operation: O, ...args: RequestArgs<O>): Promise<unknown>;
};

/** The options of one call with its generic shape erased — what the implementation reads. */
type Loose = {
  readonly path?: Readonly<Record<string, string>>;
  readonly query?: Query;
  readonly body?: unknown;
  readonly signal?: AbortSignal;
};

/**
 * An Ever Now API client.
 *
 * Zero dependencies: `fetch` and nothing else, so it runs wherever `fetch` does.
 */
export function createClient(options: ClientOptions): EverNowClient {
  const baseUrl = options.baseUrl.replace(/\/+$/, "");
  if (!/^https?:\/\/[^/]/.test(baseUrl)) {
    throw new TypeError(
      `baseUrl must be an http(s) origin, not ${JSON.stringify(options.baseUrl)}`,
    );
  }
  const send: typeof fetch = options.fetch ?? ((input, init) => fetch(input, init));

  const specOf = (operation: Operation) => {
    if (!Object.hasOwn(OPERATIONS, operation)) {
      throw new TypeError(`unknown operation ${JSON.stringify(operation)}`);
    }
    return OPERATIONS[operation];
  };

  const urlOf = (operation: Operation, loose: Loose | undefined): string => {
    const path = specOf(operation).path.replace(/\{([^}]+)\}/g, (_segment, name: string) => {
      const value = loose?.path?.[name];
      if (value === undefined || value === "") {
        throw new TypeError(`${operation} needs the path parameter "${name}"`);
      }
      return encodeURIComponent(value);
    });
    const params = new URLSearchParams();
    for (const [key, value] of Object.entries(loose?.query ?? {})) {
      if (value !== undefined && value !== null) params.set(key, String(value));
    }
    const search = params.toString();
    return `${baseUrl}${path}${search ? `?${search}` : ""}`;
  };

  const rawOf = (operation: Operation, loose: Loose | undefined): Promise<Response> => {
    const url = urlOf(operation, loose);
    const headers: Record<string, string> = { accept: "application/json" };
    if (options.apiKey) headers.authorization = `Bearer ${options.apiKey}`;
    const init: RequestInit = { method: specOf(operation).method, headers };
    if (loose?.body !== undefined) {
      headers["content-type"] = "application/json";
      init.body = JSON.stringify(loose.body);
    }
    if (loose?.signal) init.signal = loose.signal;
    return send(url, init);
  };

  const requestOf = async (operation: Operation, loose: Loose | undefined): Promise<unknown> => {
    const response = await rawOf(operation, loose);
    if (!response.ok) throw await problemFrom(response);
    const text = await response.text();
    if (text === "") return undefined;
    const type = response.headers.get("content-type") ?? "";
    return /[/+]json\b/.test(type) ? JSON.parse(text) : text;
  };

  return {
    baseUrl,
    url: (operation, ...args) => urlOf(operation, args[0] as unknown as Loose | undefined),
    raw: (operation, ...args) => rawOf(operation, args[0] as unknown as Loose | undefined),
    request: (operation, ...args) => requestOf(operation, args[0] as unknown as Loose | undefined),
  };
}
