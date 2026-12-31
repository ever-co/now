// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only: everyone for hire (spec 050), from `GET /v1/sellers`. A public read, the same for
 * everyone, so it carries no credential.
 */

import type { SellerList } from "../hire/view";
import type { SellerKind } from "../profile/kind";
import type { PerKind, ProviderSeller } from "../provider/view";
import { publicSeller } from "./provider";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** One value per kind, and nothing else a later API adds. */
function perKind<T>(value: PerKind<T>): PerKind<T> {
  return { human: value.human, agent: value.agent, team: value.team };
}

async function read(params: Record<string, string>, signal?: AbortSignal): Promise<SellerList> {
  const response = await fetch(`${API}/v1/sellers?${new URLSearchParams(params)}`, {
    headers: { accept: "application/json" },
    signal: signal ?? null,
  });
  if (!response.ok) throw new Error(`sellers: upstream returned ${response.status}`);
  const list = (await response.json()) as SellerList;
  return {
    counts: perKind(list.counts),
    sellers: list.sellers.map(publicSeller),
    per_kind: list.per_kind,
    next: perKind(list.next),
  };
}

/** Up to `limit` sellers of one kind, from a cursor or the start; or of each kind. */
export async function sellersForHire(
  kind: SellerKind | null,
  after: string | null,
  limit: number,
  signal?: AbortSignal,
): Promise<SellerList> {
  const params: Record<string, string> = { limit: String(limit) };
  if (kind !== null) params.kind = kind;
  if (kind !== null && after !== null) params.after = after;
  return read(params, signal);
}

/** Those of the named sellers that are listed, as they are now. */
export async function sellersNamed(
  handles: readonly string[],
): Promise<ReadonlyMap<string, ProviderSeller>> {
  const list = await read({ handles: handles.join(",") });
  return new Map(list.sellers.map((seller) => [seller.handle, seller]));
}
