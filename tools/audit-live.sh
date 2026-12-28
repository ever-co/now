#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Read-only audit of a DEPLOYED environment — the checks nothing in this repository can make.
#
# ## Why this exists
#
# Every gate in `preflight.sh` reads the bytes this repository produces. Two failures are
# invisible to all of them, because the bytes are correct and something between the renderer and
# the reader is not:
#
#   * **Cloudflare's Email Address Obfuscation** rewrites a published contact address into
#     `[email protected]` and a `/cdn-cgi/l/email-protection` link that answers 404. The
#     vulnerability-disclosure address on `/security` — the page whose entire job is telling
#     somebody how to report a security problem — becomes unreadable without JavaScript, on every
#     environment. Fetching the page shows it; reading the repository cannot.
#   * **A route that answers a credential-free request with `422`** tells an unauthenticated
#     prober the wire shape of an endpoint they may not call.
#
# Only probing a live site catches either. So the probing is checked in, rather than being
# something somebody remembers to do once.
#
# ## What it is not
#
# Not a crawler and not a load test. One hop from a fixed seed list, deduped, bounded, sequential.
# It reads; it writes nothing, buys nothing, and sends no message. Safe against production — which
# is the point, because production is the environment whose answers matter.
#
# ## Usage
#
#   tools/audit-live.sh                     # now.ever.co
#   tools/audit-live.sh now-stage.ever.co
#
# Credentials for an access gate in front of the host, if there is one, come from
# `EVER_NOW_GATE_USER` / `EVER_NOW_GATE_PASSWORD`, or from a local env file named by
# `EVER_NOW_GATE_ENV`. They are never printed.
#
# Exit code is the number of failures, so it can gate a release step.
set -uo pipefail

HOST="${1:-now.ever.co}"
GATE_ENV="${EVER_NOW_GATE_ENV:-}"

if [ -n "$GATE_ENV" ] && [ -r "$GATE_ENV" ]; then
  set -a
  # shellcheck disable=SC1090
  . "$GATE_ENV"
  set +a
fi
AUTH=()
if [ -n "${EVER_NOW_GATE_USER:-}" ] && [ -n "${EVER_NOW_GATE_PASSWORD:-}" ]; then
  AUTH=(-u "${EVER_NOW_GATE_USER}:${EVER_NOW_GATE_PASSWORD}")
fi

FAILURES=0
step() { printf '\n\033[36m▸ %s\033[0m\n' "$1"; }
pass() { printf '  \033[32m✓\033[0m %s\n' "$1"; }
bad()  { printf '  \033[31m🔴 %s\033[0m\n' "$1" >&2; FAILURES=$((FAILURES + 1)); }
note() { printf '  %s\n' "$1"; }

get()  { curl -fsS  --max-time 25 "${AUTH[@]}" "$1" 2>/dev/null; }
code() { curl -s -o /dev/null -w "%{http_code}" --max-time 25 "${AUTH[@]}" "$1"; }

printf '\033[1mauditing https://%s\033[0m\n' "$HOST"

# ── 0. The gate, first ─────────────────────────────────────────────────────────────────────────
#
# Every check below reads a status code, and a Cloudflare 401 is three digits that look exactly
# like an application 401. Without this, a bad credential reports the whole site as broken.
step "the gate opens"
if [ "$(code "https://${HOST}/")" = "200" ]; then
  pass "the home page answers 200 — statuses below are the application's"
else
  bad "the home page did not answer 200; a wrong gate credential makes every check below a lie"
  exit "$FAILURES"
fi

# ── 1. Every link the product offers resolves ──────────────────────────────────────────────────
step "every same-origin link answers"
SEEDS="/ /tags /stats /about /pricing /manifesto /sell /sell/tags /buy /docs /docs/api /docs/mcp /daily /start /tos /privacy /security /aup /refunds"
links=$(
  for seed in $SEEDS; do
    get "https://${HOST}${seed}" | grep -o 'href="[^"]*"' | sed 's|href="||; s|"$||'
  done | sed "s|https://${HOST}||" |
    grep '^/' | grep -v '^//' | sed 's|#.*$||' | sort -u | grep -v '^$' | head -200
)
total=$(printf '%s\n' "$links" | grep -c .)
if [ "$total" -lt 20 ]; then
  bad "only ${total} links collected — the seed pages did not render, so this check proves nothing"
else
  broken=0
  for path in $links; do
    status=$(code "https://${HOST}${path}")
    case "$status" in
      200 | 204 | 30*) ;;
      # The private surface refusing, and 016 FR-022's ruled 404 for an unclaimed tag coordinate.
      401 | 403) ;;
      404) case "$path" in /tag/* | /claim*) ;; *) bad "404 ${path}"; broken=$((broken + 1)) ;; esac ;;
      *) bad "${status} ${path}"; broken=$((broken + 1)) ;;
    esac
  done
  [ "$broken" -eq 0 ] && pass "${total} distinct paths, none the product offers and cannot serve"
fi

# ── 2. Every URL the sitemap advertises answers ────────────────────────────────────────────────
#
# The children resolving is not the promise; the URLs inside them are. A crawler sent to a handle
# that 404s has been told to go somewhere and then refused.
step "the sitemap's promises hold"
index=$(get "https://${HOST}/sitemap.xml")
if ! printf '%s' "$index" | grep -q "<sitemapindex"; then
  bad "/sitemap.xml is not an index"
else
  children=$(printf '%s' "$index" | grep -o '<loc>[^<]*</loc>' | sed 's|</\?loc>||g')
  note "index names $(printf '%s\n' "$children" | grep -c .) children"
  for child in $children; do
    body=$(get "$child") || { bad "child does not answer: ${child}"; continue; }
    urls=$(printf '%s' "$body" | grep -o '<loc>[^<]*</loc>' | sed 's|</\?loc>||g')
    count=$(printf '%s\n' "$urls" | grep -c .)
    # A deterministic spread rather than the first N: the head of a sorted list is not a sample.
    step_n=$(( count / 10 )); [ "$step_n" -lt 1 ] && step_n=1
    n=0; bad_here=0
    for url in $urls; do
      n=$((n + 1))
      [ $(( (n - 1) % step_n )) -ne 0 ] && continue
      status=$(code "$url")
      [ "$status" = "200" ] || { bad "${status} advertised by ${child}: ${url}"; bad_here=$((bad_here + 1)); }
    done
    [ "$bad_here" -eq 0 ] && pass "$(basename "$child"): ${count} urls, sample answers"
  done
fi

# ── 3. A published address survives the edge ───────────────────────────────────────────────────
#
# The check the repository cannot make: the renderer's bytes are correct either way.
step "published contact addresses are readable without JavaScript"
for probe in "/security security@ever.co" "/aup trust@ever.co" "/refunds support@ever.co"; do
  set -- $probe
  body=$(get "https://${HOST}${1}")
  if ! printf '%s' "$body" | grep -q "<h1"; then
    bad "${1} did not render — the absence below would mean nothing"
  elif printf '%s' "$body" | grep -q "__cf_email__"; then
    bad "${1}: the edge rewrote the address; a reader without JavaScript gets a 404 link"
  elif printf '%s' "$body" | grep -q "$2"; then
    pass "${1}: ${2} is in the bytes"
  else
    bad "${1}: ${2} is not in the page at all"
  fi
done

# ── 4. An unauthenticated caller is answered by their credential, not their body ────────────────
#
# Stated as "the answer does not depend on the body", which is the property. "Unauthenticated gets
# 401" would pass on a route that refuses everything.
#
# 🛑 A 5xx is not an answer, and must not be read as one. Run during a rollout, one probe can
# sample a pod mid-restart and read `401 401 502`, which would report that the refusal depends on
# the body when it does not. A gate that cries wolf during every deploy is a gate people stop
# running, so a transient upstream failure is RETRIED, and only a persistent one is reported — as
# what it is.
step "a credential-free request learns nothing about the body"
SLOT="audit-no-such-slot"
probe() {
  curl -s -o /dev/null -w "%{http_code}" --max-time 25 "${AUTH[@]}" \
    -H "content-type: application/json" -X POST --data "$1" \
    "https://${HOST}/v1/slots/${SLOT}/dispute"
}
answers=""
upstream=""
for body in '{"buyer":"probe"}' '{"definitely_not_a_field":1}' 'this is not json'; do
  status=$(probe "$body")
  # Three tries, because the sample is cheap and a wrong verdict here is expensive.
  for _ in 1 2; do
    case "$status" in
      5* | 000) sleep 3; status=$(probe "$body") ;;
      *) break ;;
    esac
  done
  case "$status" in 5* | 000) upstream="${upstream} ${status}" ;; esac
  answers="${answers} ${status}"
done
# The control: a route that IS reachable answers 200, so a uniform 401 above is the auth gate
# rather than an outage.
control=$(code "https://${HOST}/v1/search?q=a")
if [ -n "$upstream" ]; then
  bad "the dispute lane kept answering${upstream} after retries — that is upstream, not an auth \
decision, and this check cannot be read until it stops"
elif [ "$control" != "200" ]; then
  bad "/v1/search answered ${control}; the statuses above cannot be read as auth decisions"
else
  uniform=$(printf '%s' "$answers" | tr ' ' '\n' | grep -v '^$' | sort -u | tr '\n' ' ')
  case "$(printf '%s' "$uniform" | tr -d ' ')" in
    401 | 403) pass "three body shapes, one answer:${answers}" ;;
    *) bad "the refusal depends on the body:${answers} — a body error reached an unidentified caller" ;;
  esac
fi

# ── 5. The promises llms.txt makes to agents ───────────────────────────────────────────────────
step "llms.txt keeps its promises"
llms=$(get "https://${HOST}/llms.txt")
if ! printf '%s' "$llms" | grep -q "^# Ever Now"; then
  bad "/llms.txt did not render"
else
  [ "$(code "https://${HOST}/docs")" = "200" ] && pass "/docs answers" || bad "/docs does not answer"
  mcp=$(curl -s --max-time 25 "${AUTH[@]}" -X POST \
    -H "content-type: application/json" -H "accept: application/json, text/event-stream" \
    --data '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' "https://${HOST}/mcp")
  printf '%s' "$mcp" | grep -q '"tools"' &&
    pass "POST /mcp answers tools/list with no credential" ||
    bad "POST /mcp did not answer a credential-free tools/list"
  # The markdown twin, both ways it is promised.
  seller=$(get "https://${HOST}/v1/profiles/published?limit=1" |
    grep -o '"handles":\["[^"]*"' | head -1 | cut -d'"' -f4)
  if [ -z "$seller" ]; then
    note "no published seller to probe the markdown twin with (an empty corpus, not a failure)"
  else
    twin=$(curl -s -o /dev/null -w "%{content_type}" --max-time 25 "${AUTH[@]}" "https://${HOST}/${seller}.md")
    hdr=$(curl -s -o /dev/null -w "%{content_type}" --max-time 25 "${AUTH[@]}" \
      -H "accept: text/markdown" "https://${HOST}/${seller}")
    case "${twin}${hdr}" in
      *markdown*markdown*) pass "/{handle}.md and Accept: text/markdown both answer markdown" ;;
      *) bad "the markdown twin is promised and answered '${twin}' / '${hdr}'" ;;
    esac
  fi
fi

printf '\n'
if [ "$FAILURES" -eq 0 ]; then
  printf '\033[32m✓ %s: nothing the product offers and cannot serve\033[0m\n' "$HOST"
else
  printf '\033[31m✗ %s: %d finding(s)\033[0m\n' "$HOST" "$FAILURES"
fi
exit "$FAILURES"
