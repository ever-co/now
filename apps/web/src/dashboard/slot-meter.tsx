// SPDX-License-Identifier: Apache-2.0
/**
 * The meter island on a running booking (Ever Pay spec 008 US3): "$1.93 earned", ticking.
 *
 * Server-rendered complete — the value as of the sync Ever Pay handed the server — then patched in
 * place every second from the same sync, by `./meter.ts`'s arithmetic (exact, rounded down,
 * clamped at `stops_at`). It asks for a fresh sync once a minute, which is as often as Ever Pay
 * issues one; a tick is local arithmetic and costs no request.
 *
 * Seller-side it is the row's headline; buyer-side a quiet line. It renders nothing where there is
 * no meter — a deployment on another rail, a slot no flow pays for yet — so a booking row is whole
 * without it. Tabular numerals in a reserved width: the digits change, the layout never does.
 */
import { createAsync, query } from "@solidjs/router";
import { createSignal, onCleanup, onMount, Show } from "solid-js";
import {
  clientNowNs,
  displayMinor,
  earnedNano,
  formatMinor,
  instantNs,
  type Scale,
  type Sync,
  scaled,
  skewOf,
} from "./meter";

const loadMeter = query(async (slot: string) => {
  "use server";
  const { slotMeter } = await import("~/server/my");
  return slotMeter(slot);
}, "my-slot-meter");

/** The same read, uncached, for the once-a-minute resync. */
async function freshMeter(slot: string) {
  "use server";
  const { slotMeter } = await import("~/server/my");
  return slotMeter(slot);
}

/** Ever Pay sends a sync on every state change and at most once a minute otherwise. */
const RESYNC_MS = 60_000;
const TICK_MS = 1_000;

export function SlotMeter(props: { slot: string; side: "seller" | "buyer" }) {
  const first = createAsync(() => loadMeter(props.slot));
  const [fresh, setFresh] = createSignal<{
    sync: Sync;
    scale: Scale | null;
    skew: bigint;
  } | null>(null);
  const [now, setNow] = createSignal<bigint | null>(null);

  onMount(() => {
    const tick = () => setNow(clientNowNs());
    const resync = async () => {
      const meter = await freshMeter(props.slot).catch(() => null);
      // The skew is measured against THIS clock, on arrival, and applied once.
      if (meter?.sync)
        setFresh({
          sync: meter.sync,
          scale: meter.scale ?? null,
          skew: skewOf(meter.sync, clientNowNs()),
        });
    };
    tick();
    // No meter at render (another rail, no flow yet): nothing to keep in sync, and no requests.
    if (!first()?.sync) return;
    void resync();
    const ticking = setInterval(tick, TICK_MS);
    const syncing = setInterval(() => void resync(), RESYNC_MS);
    onCleanup(() => {
      clearInterval(ticking);
      clearInterval(syncing);
    });
  });

  const earned = () => {
    const live = fresh();
    const sync = live?.sync ?? first()?.sync ?? null;
    if (!sync) return null;
    const scale = live ? live.scale : (first()?.scale ?? null);
    // Before the page's clock runs (the server render, and hydration) the value is the one Ever
    // Pay's own `server_now` gives: the same text on both, so nothing shifts on hydration.
    const at = now() ?? instantNs(sync.server_now);
    const share = scaled(earnedNano(sync, at, live?.skew ?? 0n), scale);
    return formatMinor(displayMinor(share), sync.currency);
  };

  return (
    <Show when={earned()}>
      {(value) => (
        <p
          class={props.side === "seller" ? "dash-meter dash-meter-lead" : "dash-meter dash-quiet"}
          data-meter={props.slot}
          data-meter-side={props.side}
        >
          {/* The seller's share net of Ever Now's fee is EARNED; the buyer's figure, fee included, is
              what the time has cost so far — never "earned" from the side that pays. */}
          <span class="dash-meter-value">{value()}</span>{" "}
          {props.side === "seller" ? "earned" : "so far"}
        </p>
      )}
    </Show>
  );
}
