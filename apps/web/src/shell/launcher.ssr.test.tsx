// SPDX-License-Identifier: Apache-2.0

import { triggerHtml } from "@ever-co/ui/app-switcher/dom";
import { EVER_APPS } from "@ever-co/ui/catalog";
import { renderToString } from "solid-js/web";
import { describe, expect, it } from "vitest";

import { Launcher, type LauncherPlace } from "./launcher";

/** A tag soup reduced to what a browser would build from it: tags with their attributes sorted. */
function shape(html: string): string[] {
  return [...html.matchAll(/<(\/?)([a-zA-Z]+)([^>]*?)\/?>/g)]
    .filter((tag) => tag[1] !== "/")
    .map((tag) => {
      const attributes = [...(tag[3] ?? "").matchAll(/([\w:-]+)="([^"]*)"/g)]
        .filter(([, name]) => name !== "data-hk" && name !== "xmlns")
        .map(([, name, value]) => `${name}=${(value ?? "").trim()}`)
        .sort();
      return `${tag[2]} ${attributes.join(" ")}`;
    });
}

describe("the launcher's button", () => {
  it.each<[LauncherPlace, "site" | "app"]>([
    ["site", "site"],
    ["sidebar", "app"],
    ["header", "app"],
  ])("is the shared package's own markup (%s)", (place, context) => {
    const drawn = shape(renderToString(() => <Launcher place={place} />));
    // The wrapping <span> is ours: the host the script mounts on.
    expect(drawn.slice(1)).toEqual(
      shape(
        triggerHtml({ apps: EVER_APPS, current: "now", context, idPrefix: `ever-sw-${place}` }),
      ),
    );
  });
});
