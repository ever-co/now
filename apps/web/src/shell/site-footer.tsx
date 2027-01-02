// SPDX-License-Identifier: Apache-2.0
import { For, Show } from "solid-js";

import { EverFigure, EverWordmark, FOOTER_FIGURE_ID } from "~/shell/ever-logo";
import { FIGURE } from "~/shell/ever-logo-paths";
import { DiscordGlyph, GitHubGlyph, LinkedInGlyph, XGlyph } from "~/shell/glyphs";
import { DISCORD, GITHUB, LINKEDIN, X_COM } from "~/shell/links";
import { PRODUCTS, type Product } from "~/shell/products";

type FootLink = readonly [label: string, href: string];

const COLUMNS: readonly { readonly title: string; readonly links: readonly FootLink[] }[] = [
  {
    title: "Market",
    links: [
      ["Hire", "/hire"],
      ["Today", "/today"],
      ["All-time", "/?scope=all"],
      ["Daily", "/daily"],
      ["Tags", "/tags"],
      ["Stats", "/stats"],
    ],
  },
  {
    title: "Sellers",
    links: [
      ["How selling works", "/sell"],
      ["Tags for sellers", "/sell/tags"],
      ["Pricing", "/pricing"],
      ["Get started", "/start"],
    ],
  },
  {
    title: "Learn",
    links: [
      ["How it works", "/docs/how-it-works"],
      ["Docs", "/docs"],
      ["API", "/docs/api"],
      ["MCP", "/docs/mcp"],
      ["For agents: /llms.txt", "/llms.txt"],
    ],
  },
  {
    title: "Company",
    links: [
      ["About", "/about"],
      ["Manifesto", "/manifesto"],
      ["Ever home", "/home"],
    ],
  },
];

/** Every legal document, in the order the documents refer to each other. */
const LEGAL: readonly FootLink[] = [
  ["Terms", "/tos"],
  ["Acceptable use", "/aup"],
  ["Refunds", "/refunds"],
  ["Privacy", "/privacy"],
  ["Cookies", "/cookies"],
  ["DPA", "/dpa"],
  ["Sub-processors", "/subprocessors"],
  ["Security", "/security"],
];

const COPYRIGHT = "© 2026 Ever Co. LTD All rights reserved.";

/**
 * The website's footer, in the order every Ever site has it: the columns, the row of Ever's
 * products, the brand row with where to find us, the legal line.
 */
export function SiteFooter() {
  return (
    <footer class="site-foot">
      <div class="foot-in">
        <nav class="foot-cols" aria-label="Footer">
          <For each={COLUMNS}>
            {(column) => (
              <div class="foot-col">
                <p class="foot-title">{column.title}</p>
                <For each={column.links}>{([label, href]) => <a href={href}>{label}</a>}</For>
              </div>
            )}
          </For>
        </nav>
        <ProductStrip />
        <div class="foot-brand-row">
          <div>
            <a class="foot-lockup-link" href="/home" aria-label="Ever home">
              <EverFigure id={FOOTER_FIGURE_ID} turn />
              <EverWordmark class="foot-lockup" />
            </a>
            <p class="foot-brand">Ever Now, the open market for time. Born in Ever Labs.</p>
          </div>
          <div class="foot-social">
            <For
              each={
                [
                  ["GitHub", GITHUB, GitHubGlyph],
                  ["Discord", DISCORD, DiscordGlyph],
                  ["X", X_COM, XGlyph],
                  ["LinkedIn", LINKEDIN, LinkedInGlyph],
                ] as const
              }
            >
              {([name, href, Glyph]) => (
                <a
                  class="nav-icon"
                  href={href}
                  aria-label={`Ever on ${name}`}
                  rel="noopener noreferrer"
                  target="_blank"
                >
                  <Glyph />
                </a>
              )}
            </For>
          </div>
        </div>
        <LegalLine />
        <p class="site-foot-tm">Ever® and Ever Now™ are trademarks of Ever Co. LTD.</p>
      </div>
    </footer>
  );
}

/** The app's own foot: who runs it and its terms, one quiet line under the page. */
export function AppFooter() {
  return (
    <footer class="site-foot app-foot">
      <LegalLine />
    </footer>
  );
}

function LegalLine() {
  return (
    <div class="foot-legal-row">
      <p class="site-foot-copy">{COPYRIGHT}</p>
      <nav aria-label="Legal" class="site-foot-legal">
        <For each={LEGAL}>{([label, href]) => <a href={href}>{label}</a>}</For>
        <a class="cookie-prefs" href="/cookies#preferences">
          Cookie preferences
        </a>
      </nav>
    </div>
  );
}

/**
 * Every Ever product, in a row that drifts past and stops under a pointer or the keyboard. The
 * second copy is what makes the loop seamless; it is hidden from readers and from the tab order.
 * Each tile's figure is the footer logo's own path, drawn once per page.
 */
function ProductStrip() {
  return (
    <section class="products" aria-label="Ever products">
      <div class="products-track">
        <ul class="products-list">
          <For each={PRODUCTS}>{(product) => <ProductCard product={product} />}</For>
        </ul>
        <ul class="products-list" aria-hidden="true" inert>
          <For each={PRODUCTS}>{(product) => <ProductCard product={product} />}</For>
        </ul>
      </div>
    </section>
  );
}

function ProductCard(props: { readonly product: Product }) {
  return (
    <li>
      <a class="product" href={props.product.site}>
        <span class="product-tile" style={{ background: props.product.tile }} aria-hidden="true">
          <svg
            viewBox={`0 0 ${FIGURE.width} ${FIGURE.height}`}
            width="22"
            height="22"
            aria-hidden="true"
          >
            <use href={`#${FOOTER_FIGURE_ID}`} fill="#fff" />
          </svg>
        </span>
        <span class="product-text">
          <span class="product-name">
            {props.product.name}
            <Show when={props.product.soon}>
              <span class="dd-soon">Soon</span>
            </Show>
          </span>
          <span class="product-line">{props.product.line}</span>
        </span>
      </a>
    </li>
  );
}
