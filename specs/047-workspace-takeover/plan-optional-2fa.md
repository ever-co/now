<!-- SPDX-License-Identifier: Apache-2.0 -->
# Optional workspace protection and console polish

Keep the existing owner and session checks. Decide whether to ask for a code from the account's
confirmed factor and staff grants. Leave replacement, confirmation, replay protection, recovery
and staff access checks in place. Keep the one-time QR on the setup screen.

## Tasks and acceptance checks

- Exercise unenrolled, enrolled, recovery, staff and missing-key paths against Postgres.
- Check the server-rendered QR, same-device link, manual key and one-time recovery codes.
- Separate protection from payout readiness. Render forms for the caller's role and show failures.
- Use dashboard controls and tables throughout the console. Retain URL filters when editing and
  distinguish empty results from unavailable data. Check narrow and wide layouts in both themes.
- Keep bulk actions in sync with the rows shown, and check that the sidebar toggle is only
  enabled after the app script can handle its first click.
