// SPDX-License-Identifier: Apache-2.0
/**
 * The relay panel's one decision (D86 §2): who wrote a message, as a person reads it.
 *
 * # Why this is a module and not three characters of JSX
 *
 * It is the only place the thread turns wire data into a name, and the wrong answer here is a
 * **disclosure**. `RelayMessage` deliberately carries no account id — `crates/plugins/notify/src/
 * relay.rs` projects `from` as a SIDE for the same reason the sales table stopped carrying a buyer
 * (D86 consequence 1: an internal identifier shown to a user is a leak whatever else is displayed
 * beside it) — and a thread is exactly where an "obvious" sender id would be reached for the day
 * somebody wants to distinguish two messages. A function with a test around it is what makes that
 * a visible change rather than an inline edit.
 *
 * `mine` is the API's answer, not this module's: the server knows which side the session is on, and
 * a page that decided it by comparing ids would need the ids.
 */

import type { RelayMessage } from "../server/my";

/** Who wrote one message: the reader, or the side opposite them. Never an identifier. */
export function relayAuthor(message: RelayMessage): string {
  if (message.mine) return "You";
  return message.from === "buyer" ? "The buyer" : "The seller";
}
