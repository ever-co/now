# Trademarks

The code in this repository is licensed under the [Apache License, Version 2.0](LICENSE). **The
names "Ever" and "Ever Now", the Ever logos and mark, and the names of Ever's products and services
are not.** Ever® and Ever Now™ are trademarks of Ever Co. LTD.

Apache-2.0 says so itself, in section 6: *"This License does not grant permission to use the trade
names, trademarks, service marks, or product names of the Licensor, except as required for
reasonable and customary use in describing the origin of the Work and reproducing the content of
the NOTICE file."*

## What that means in practice

- **You may** say truthfully that your software is based on, or derived from, Ever Now, and keep
  the `NOTICE` file and the `SPDX-License-Identifier` lines as Apache-2.0 asks.
- **You may not** run a public deployment, a fork, or a product under the name "Ever Now", or in a
  way that suggests it is operated, endorsed or supported by Ever Co. LTD.
- **A public self-hosted deployment uses its own name.** Set `EVER_NOW_BRAND_NAME` (and, with the
  self-host edition, the logo, statement descriptor and legal-page keys) to your own brand. The
  `"Ever Now"` default exists so that development and the hosted service stay unchanged when the key
  is unset; the self-host `.env.example` sets a placeholder you must replace.
- The `ever.co` domain and its subdomains belong to Ever Co. LTD, and a self-hosted instance
  serves its own origin (`EVER_NOW_WEB_URL`).

## Third-party marks

The bundled fonts carry their own reserved names: *Bitstream Vera* is a trademark of Bitstream,
Inc. (see `crates/plugins/share/assets/LICENSE-DejaVu.txt`), and the SIL Open Font License that
covers Geist restricts the use of its Reserved Font Names in modified versions (see
`apps/web/public/fonts/LICENSE-Geist.txt`).

## Questions

Ask before using an Ever Now mark in a way this page does not cover: write to
<mailto:ever@ever.co>.
