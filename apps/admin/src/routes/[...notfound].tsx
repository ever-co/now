// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { HttpStatusCode } from "@solidjs/start";

/**
 * The 404, and it is a real one.
 *
 * `HttpStatusCode` makes the SSR response an actual 404 rather than a 200 that says "not found" in
 * body text. A soft 404 lies to everything that reads a status instead of the words — a monitor, a
 * log, a script — and this origin is watched by all three.
 */
export default function NotFound() {
  return (
    <main class="narrow">
      <HttpStatusCode code={404} />
      <Title>Not found — Ever Now admin</Title>
      <h1>Not found</h1>
      <p class="lede">
        There is no page at this address on the staff desk. If you followed a link from a queue row
        or an audit entry, the object it named may have been settled since.
      </p>
      <p>
        <a href="/">Back to the desk</a>
      </p>
    </main>
  );
}
