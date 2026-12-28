// SPDX-License-Identifier: Apache-2.0
// @refresh reload
import { mount, StartClient } from "@solidjs/start/client";

const root = document.getElementById("app");
if (!root) {
  // Asserting the element away would turn a missing mount point into a blank page with no error,
  // which is the hardest kind of failure to diagnose. Fail loudly instead.
  throw new Error("#app is missing from the document shell — the client cannot mount");
}

mount(() => <StartClient />, root);
