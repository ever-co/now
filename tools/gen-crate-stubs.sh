#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# One-shot scaffolder for the workspace's crate stubs (build order C03).
# Idempotent: skips any crate that already has a Cargo.toml.
set -euo pipefail
cd "$(dirname "$0")/.."

# path|crate-name|one-line purpose
CRATES="
crates/core|ever-now-core|Domain types, money, the event envelope and the port traits every tier above depends on.
crates/test-utils|ever-now-test-utils|Fixtures, the deterministic test clock and fake ports.
crates/plugin-api|ever-now-plugin-api|The plugin contract: Plugin, PluginContext, capabilities, Gate/Filter/Fact.
crates/contracts/payments|ever-now-payments-api|Payment-provider contract — the seam that makes the gateway swappable (D21).
crates/contracts/notifier|ever-now-notifier-api|Notification-provider contract (Novu and anything after it).
crates/contracts/model-gateway|ever-now-model-gateway-api|Model-gateway contract (OpenRouter and anything after it).
crates/contracts/storage|ever-now-storage-api|Object-storage contract (S3 and the self-host filesystem default).
crates/contracts/moderation|ever-now-moderation-api|Moderation contract — the AI screen and the policy ruleset behind one seam.
crates/db|ever-now-db|Postgres pool, migrations under an advisory lock, and the job table.
crates/auth|ever-now-auth|Sessions, magic-link login, API keys and capability scopes (D12: Rust-native, in-house).
crates/ledger|ever-now-ledger|The double-entry, hash-chained money ledger and settlement.
crates/realtime|ever-now-realtime|The hub: topics, bounded fan-out, the outbox dispatcher and SSE.
crates/plugin-host|ever-now-plugin-host|The plugin registry, lifecycle and topological activation.
crates/plugins/hello|ever-now-plugin-hello|The reference plugin. Kept forever: it is the executable example of the contract.
crates/plugins/auction|ever-now-plugin-auction|The auction engine. A plugin by ruling D21.1.
crates/plugins/ranks|ever-now-plugin-ranks|Rank claims and the paid boards.
crates/plugins/profiles|ever-now-plugin-profiles|Profiles and handles.
crates/plugins/tags|ever-now-plugin-tags|Tags: atomic, canonicalised, free-form (D7).
crates/plugins/feedback|ever-now-plugin-feedback|Two-sided post-slot feedback (D5).
crates/plugins/trials|ever-now-plugin-trials|Trial applications: who asked, what the seller decided, and by when (D124).
crates/plugins/assistant|ever-now-plugin-assistant|The embedded assistant, over the model-gateway contract.
crates/plugins/wallet|ever-now-plugin-wallet|Seller earnings and withdrawal UX over the gateway balance (D2).
crates/plugins/share|ever-now-plugin-share|Sharing surfaces and OG-card rendering.
crates/plugins/payments-stripe|ever-now-plugin-payments-stripe|Stripe provider for the payments contract.
crates/plugins/payments-fake|ever-now-plugin-payments-fake|In-memory payments provider. The seam is not a seam until a second one exists.
crates/plugins/notifications-novu|ever-now-plugin-notifications-novu|Novu provider for the notifier contract (D13).
crates/plugins/model-openrouter|ever-now-plugin-model-openrouter|OpenRouter provider for the model-gateway contract.
crates/plugins/storage-s3|ever-now-plugin-storage-s3|S3-compatible provider for the storage contract.
crates/plugins/storage-fs|ever-now-plugin-storage-fs|Filesystem provider — the self-host default.
crates/plugins/moderation-ai|ever-now-plugin-moderation-ai|The AI moderation screen (D14).
crates/plugins/moderation-policy|ever-now-plugin-moderation-policy|The moderation ruleset and prompts.
crates/plugins/risk|ever-now-plugin-risk|Wash-trade defences and agent spend caps, expressed as Gates (D10, D4).
crates/api|ever-now-api|The axum server binary and the composition root.
crates/worker|ever-now-worker|The job and outbox-dispatcher binary.
crates/cli|ever-now-admin|migrate | healthcheck | openapi | plugins dump | verify-ledger.
crates/integration-tests|ever-now-integration-tests|Cross-crate integration tests. Nothing depends on this crate.
"

echo "$CRATES" | while IFS='|' read -r path name purpose; do
  [ -z "$path" ] && continue
  mkdir -p "$path/src"
  if [ ! -f "$path/Cargo.toml" ]; then
    {
      printf '[package]\nname = "%s"\ndescription = "%s"\n' "$name" "$purpose"
      printf 'version.workspace = true\nedition.workspace = true\nrust-version.workspace = true\n'
      printf 'license.workspace = true\nrepository.workspace = true\nauthors.workspace = true\npublish = false\n\n'
      printf '[lints]\nworkspace = true\n\n[dependencies]\n'
    } > "$path/Cargo.toml"
    echo "  + $name"
  fi
  if [ ! -f "$path/src/lib.rs" ] && [ ! -f "$path/src/main.rs" ]; then
    printf '// SPDX-License-Identifier: Apache-2.0\n//! %s\n//!\n//! Scaffolded by `tools/gen-crate-stubs.sh` (build order C03). Empty by design:\n//! the workspace must compile green before any behaviour lands.\n' "$purpose" > "$path/src/lib.rs"
  fi
done

# The three binaries also get a main.rs so `cargo run -p …` works from day one.
for bin in api worker cli; do
  f="crates/$bin/src/main.rs"
  if [ ! -f "$f" ]; then
    cat > "$f" <<RS
//! Binary entry point. Empty by design until the composition root lands.
fn main() {
    // Intentionally empty until the composition root exists.
}
RS
  fi
done
echo "done."
