#!/bin/bash
# Publish one Mac app of AI Suite (or several, or AI Suite itself) without touching the others: its zip goes into the one
# release AI Suite reads, and only its entry in suite-mac.json changes (../SUITE-FORMAT.md, section 4). The Windows files
# are never touched, and nothing is ever deleted. publish_mac.py does the work; README.md says it step by step.
#
#   bash adzim/suite-mac/publish-mac.sh PhotoAI              what would change; publishes nothing
#   bash adzim/suite-mac/publish-mac.sh PhotoAI --publish
#   bash adzim/suite-mac/publish-mac.sh --launcher [--publish]
#   bash adzim/suite-mac/publish-mac.sh PhotoAI --text-only  only its name, texts and icon (../apps.json)
#
# It needs git, gh (signed in: gh auth status) and python3, which comes with Apple's Command Line Tools.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
for t in git gh curl python3; do command -v "$t" >/dev/null || { echo "$t is missing (README.md, Before you start)" >&2; exit 1; }; done
exec python3 "$HERE/publish_mac.py" "$@"
