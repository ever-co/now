// SPDX-License-Identifier: Apache-2.0
/**
 * A provider's roster for the e2e suite, and the operator's command that imports it (spec 045).
 *
 * Shared by the specs that start from an imported provider. The roster goes in the way an operator
 * puts it in — `ever-now-admin import-roster`, the binary the suite already built — so a spec that
 * uses this drives the real path from the file to the page.
 */

import { execFileSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { E2E_CLI, E2E_DB } from "./global-setup";

/** A roster of one person, one agent and one team under handles nothing else holds. */
export function roster(tag: string) {
  const human = `${tag}-h`;
  const agent = `${tag}-a`;
  const team = `${tag}-t`;
  const page = `${tag}-p`;
  const listing = (minor: number) => ({
    currency: "USD",
    hourly_rate_minor: minor,
    block_hours: [10, 20, 40],
  });
  return {
    human,
    agent,
    team,
    page,
    name: `Provider ${tag}`,
    file: {
      version: 1,
      roster: tag,
      workspace: { name: `Provider ${tag}`, handle: page },
      sellers: [
        {
          handle: human,
          kind: "human",
          display_name: "Mara L.",
          tagline: "Full Stack Engineer",
          listing: listing(4_900),
        },
        {
          handle: agent,
          kind: "agent",
          display_name: "Quill Archer",
          tagline: "Virtual Senior Full Stack Engineer",
          listing: listing(2_900),
        },
        {
          handle: team,
          kind: "team",
          display_name: "Rocket Desk",
          tagline: "From idea to a shipped first version",
          members: [
            { handle: human, display_name: "Mara L.", kind: "human", is_lead: true },
            { handle: agent, display_name: "Quill Archer", kind: "agent", operated: true },
          ],
          listing: { ...listing(6_900), billing_mode: "team_rate" },
        },
      ],
    },
  };
}

/** Runs the operator's command against the suite's database and returns what it printed. */
export function importRoster(file: unknown, owner: string, ...flags: string[]): string {
  const dir = mkdtempSync(path.join(tmpdir(), "e2e-roster-"));
  const rosterPath = path.join(dir, "roster.json");
  writeFileSync(rosterPath, JSON.stringify(file));
  return execFileSync(
    E2E_CLI,
    ["import-roster", "--file", rosterPath, "--owner-email", owner, ...flags],
    {
      encoding: "utf8",
      // The loopback development door, which the command honours only for a database on this
      // machine — the e2e database is one, and the e2e API runs behind the same door.
      env: { ...process.env, DATABASE_URL: E2E_DB, EVER_NOW_MODERATION_ALLOW_ALL: "1" },
    },
  );
}
