// SPDX-License-Identifier: Apache-2.0
// The staff desk. Its OWN origin — now-admin.ever.co — not a path on now.ever.co (D26).
//
// Not "same domain, behind staff auth": D26 explicitly WITHDREW that design, and D82 §4 flags
// it as a trap for the next builder: a public route that "just happens" to return more for staff
// is the pattern that leaks.
//
// The application itself is a SolidStart 2 app with file routes under `src/routes/`, served in
// production by `serve.mjs`. There is no library entry point here and nothing imports this module.
export {};
