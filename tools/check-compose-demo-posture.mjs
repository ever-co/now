#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Does every service in `docker-compose.yml` that picks a payment rail also carry the demo flag
 * that rail needs to boot?
 *
 * # The failure this exists to stop
 *
 * The API and the worker each compose the checkout rail from `EVER_NOW_RAIL`, and both refuse
 * `EVER_NOW_RAIL=fake` unless `EVER_NOW_DEMO_MODE=1` sits beside it: the in-memory rail is a demo, and a
 * process must say so on purpose. The worker's block in `docker-compose.yml` set both. The API's
 * set only `EVER_NOW_RAIL`, so `docker compose --profile app up` — the self-host quick start — never
 * got an API up: it refused at boot, restarted on failure, and refused again. Nothing in CI boots
 * the compose file, so nothing noticed.
 *
 * # What it checks
 *
 * For every service under `services:` whose `environment` sets `EVER_NOW_RAIL`:
 *
 *  1. `EVER_NOW_DEMO_MODE` is set in the same block.
 *  2. When the rail's default is `fake`, the demo flag's default is `1` — a block that defaults
 *     to the fake rail must boot with nothing in `.env`.
 *
 * Both the mapping form (`KEY: value`) and the list form (`- KEY=value`) are read, and a value's
 * default is what `${NAME:-default}` falls back to (or the literal itself).
 *
 * `--self-test` proves the checker itself can fail: a planted compose file with the API missing
 * its flag must be reported, and the same file with the flag present must be clean.
 */

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const COMPOSE = join(ROOT, "docker-compose.yml");

const RED = process.stdout.isTTY ? "\u001b[31m" : "";
const GREEN = process.stdout.isTTY ? "\u001b[32m" : "";
const OFF = process.stdout.isTTY ? "\u001b[0m" : "";

const indentOf = (line) => line.length - line.trimStart().length;

/** The value a compose variable resolves to when the operator's `.env` says nothing. */
function defaultOf(raw) {
  const value = raw.trim().replace(/^["']|["']$/g, "");
  const interpolated = /^\$\{[A-Za-z_][A-Za-z0-9_]*(?::?-([^}]*))?\}$/.exec(value);
  if (interpolated) return interpolated[1] ?? "";
  return value;
}

/**
 * Every service's environment, as `Map<service, Map<key, default>>`, plus every line the reader
 * could NOT read with certainty.
 *
 * A line-based read of the compose file's own shape rather than a YAML library: the repository
 * has no YAML parser at the root. What a line reader cannot follow — an anchor or merge key
 * (`<<: *env`), an inline `environment: {…}` map, a quoted key, a pass-through `- EVER_NOW_RAIL`, a
 * quoted service name, or the rail named anywhere outside an environment entry — is reported as
 * unreadable rather than skipped, so a compose file this checker does not understand fails it
 * instead of passing it unread.
 */
export function readCompose(text) {
  const services = new Map();
  const unreadable = [];
  const lines = text.split(/\r?\n/);
  let inServices = false;
  let serviceIndent = -1;
  let current = null;
  let envIndent = -1;
  lines.forEach((line, index) => {
    const where = `docker-compose.yml:${index + 1}`;
    if (line.trim() === "" || line.trimStart().startsWith("#")) return;
    const code = line.replace(/\s+#.*$/, "");
    const indent = indentOf(line);
    let consumed = false;
    if (indent === 0) {
      inServices = /^services:\s*$/.test(line);
      current = null;
      serviceIndent = -1;
      envIndent = -1;
    } else if (inServices) {
      if (serviceIndent === -1) serviceIndent = indent;
      if (indent === serviceIndent) {
        const name = /^\s*([A-Za-z0-9_.-]+):\s*$/.exec(code);
        current = name ? name[1] : null;
        if (current && !services.has(current)) services.set(current, new Map());
        if (!name)
          unreadable.push(`${where}: a service key this reader cannot follow: ${line.trim()}`);
        envIndent = -1;
      } else if (current) {
        if (envIndent !== -1 && indent <= envIndent) envIndent = -1;
        if (envIndent === -1) {
          if (/^\s*environment:\s*$/.test(code)) envIndent = indent;
          else if (/^\s*environment:/.test(code) || /^\s*<<\s*:/.test(code)) {
            unreadable.push(`${where}: an environment this reader cannot follow: ${line.trim()}`);
          }
        } else {
          const listed = /^\s*-\s*([A-Za-z_][A-Za-z0-9_]*)=(.*)$/.exec(code);
          const mapped = /^\s*([A-Za-z_][A-Za-z0-9_]*):\s*(.*)$/.exec(code);
          const entry = listed ?? mapped;
          if (entry) {
            services.get(current).set(entry[1], defaultOf(entry[2]));
            consumed = true;
          } else {
            unreadable.push(
              `${where}: an environment entry this reader cannot follow: ${line.trim()}`,
            );
          }
        }
      }
    }
    if (!consumed && /\bEVER_NOW_(RAIL|DEMO_MODE)\b/.test(code)) {
      unreadable.push(
        `${where}: names the rail outside an environment entry this reader can read: ${line.trim()}`,
      );
    }
  });
  return { services, unreadable };
}

/** Every service's environment, as `Map<service, Map<key, default>>`. */
export function serviceEnvironments(text) {
  return readCompose(text).services;
}

/** One sentence per service that would refuse to boot (or boot on a posture nobody chose), and
 * one per line the reader could not follow. */
export function postureFindings(text) {
  const { services, unreadable } = readCompose(text);
  const findings = [...unreadable];
  for (const [service, env] of services) {
    if (!env.has("EVER_NOW_RAIL")) continue;
    const rail = env.get("EVER_NOW_RAIL");
    if (!env.has("EVER_NOW_DEMO_MODE")) {
      findings.push(
        `${service}: sets EVER_NOW_RAIL (default "${rail}") but not EVER_NOW_DEMO_MODE — the rail is composed at boot and "fake" is refused without EVER_NOW_DEMO_MODE=1. Add EVER_NOW_DEMO_MODE: \${EVER_NOW_DEMO_MODE:-1} beside it.`,
      );
      continue;
    }
    const demo = env.get("EVER_NOW_DEMO_MODE");
    if (rail === "fake" && demo !== "1") {
      findings.push(
        `${service}: EVER_NOW_RAIL defaults to "fake" but EVER_NOW_DEMO_MODE defaults to "${demo}" — with an empty .env this service refuses to boot. Default the flag to 1.`,
      );
    }
  }
  return findings;
}

/** `${NAME:-fallback}`, spelled out so no linter mistakes the fixtures for template strings. */
const interp = (name, fallback) => `$\{${name}:-${fallback}}`;

function selfTest() {
  const rail = interp("EVER_NOW_RAIL", "fake");
  const demo = interp("EVER_NOW_DEMO_MODE", "1");
  const planted = [
    "services:",
    "  postgres:",
    "    image: postgres:17",
    "    environment:",
    "      POSTGRES_USER: ever_now",
    "  api:",
    "    profiles: [app]",
    "    environment:",
    `      EVER_NOW_RAIL: ${rail}`,
    "      # a comment inside the block",
    '      EVER_NOW_REQUIRE_AUTH: "1"',
    "    ports:",
    '      - "8080:8080"',
    "  worker:",
    "    environment:",
    `      - EVER_NOW_RAIL=${rail}`,
    `      - EVER_NOW_DEMO_MODE=${demo}`,
    "volumes:",
    "  data: {}",
    "",
  ].join("\n");
  const dirty = postureFindings(planted);
  if (dirty.length !== 1 || !dirty[0].startsWith("api:")) {
    console.error(
      `${RED}self-test FAILED: expected exactly the api block to be reported, got ${JSON.stringify(dirty)}${OFF}`,
    );
    process.exit(1);
  }
  const wrongDefault = planted.replace(
    `      - EVER_NOW_DEMO_MODE=${demo}`,
    `      - EVER_NOW_DEMO_MODE=${interp("EVER_NOW_DEMO_MODE", "0")}`,
  );
  const both = postureFindings(wrongDefault);
  if (both.length !== 2 || !both.some((f) => f.startsWith("worker:"))) {
    console.error(
      `${RED}self-test FAILED: a fake rail with the flag defaulting to 0 was not reported: ${JSON.stringify(both)}${OFF}`,
    );
    process.exit(1);
  }
  const fixed = planted.replace(
    `      EVER_NOW_RAIL: ${rail}\n`,
    `      EVER_NOW_RAIL: ${rail}\n      EVER_NOW_DEMO_MODE: ${demo}\n`,
  );
  const clean = postureFindings(fixed);
  if (clean.length !== 0) {
    console.error(
      `${RED}self-test FAILED: a correct file was reported: ${JSON.stringify(clean)}${OFF}`,
    );
    process.exit(1);
  }
  const seen = [...serviceEnvironments(fixed).keys()].join(",");
  if (seen !== "postgres,api,worker") {
    console.error(
      `${RED}self-test FAILED: the reader saw services "${seen}", not "postgres,api,worker"${OFF}`,
    );
    process.exit(1);
  }
  const shapes = [
    [
      "a merge key",
      `x-env: &env\n  EVER_NOW_RAIL: ${rail}\nservices:\n  api:\n    environment:\n      <<: *env\n`,
    ],
    ["an inline map", `services:\n  api:\n    environment: { EVER_NOW_RAIL: fake }\n`],
    ["a quoted key", `services:\n  api:\n    environment:\n      "EVER_NOW_RAIL": fake\n`],
    ["a pass-through", "services:\n  api:\n    environment:\n      - EVER_NOW_RAIL\n"],
    ["a quoted service", `services:\n  "api":\n    environment:\n      EVER_NOW_RAIL: ${rail}\n`],
  ];
  for (const [shape, file] of shapes) {
    if (postureFindings(file).length === 0) {
      console.error(
        `${RED}self-test FAILED: ${shape} the reader cannot follow passed unread${OFF}`,
      );
      process.exit(1);
    }
  }
  console.log(`${GREEN}check-compose-demo-posture self-test passed${OFF}`);
}

if (process.argv.includes("--self-test")) {
  selfTest();
} else {
  const text = readFileSync(COMPOSE, "utf8");
  const railed = [...serviceEnvironments(text)].filter(([, env]) => env.has("EVER_NOW_RAIL"));
  if (railed.length === 0) {
    console.error(
      `${RED}compose demo posture: no service in docker-compose.yml sets EVER_NOW_RAIL — the reader no longer sees the file's shape${OFF}`,
    );
    process.exit(1);
  }
  const findings = postureFindings(text);
  if (findings.length > 0) {
    for (const finding of findings) console.error(`${RED}${finding}${OFF}`);
    process.exit(1);
  }
  console.log(
    `${GREEN}compose demo posture: ${railed.map(([name]) => name).join(", ")} carry EVER_NOW_DEMO_MODE beside EVER_NOW_RAIL${OFF}`,
  );
}
