#!/usr/bin/env bash
# Privacy / branding scan — fails CI if secrets or foreign branding slip in.
# MIT (c) Gaurav Kumar Yadav, urmate.tech
# Usage: scripts/privacy-scan.sh [path ...]   (default: whole repo, minus
# .git, node_modules, target, dist and binary/design assets)
set -uo pipefail
cd "$(dirname "$0")/.."

# Patterns are assembled so this script does not itself contain the literals.
BRAND1='opencode[x]'
BRAND2='lidg[e]'
SECRET_PATTERNS=(
  'sk-[A-Za-z0-9_-]{20,}'                      # provider-style secret keys
  'ghp_[A-Za-z0-9]{30,}'                       # GitHub personal tokens
  'github_pat_[A-Za-z0-9_]{30,}'
  'AKIA[0-9A-Z]{16}'                           # AWS access key ids
  'xox[baprs]-[A-Za-z0-9-]{10,}'               # Slack tokens
  '-----BEGIN (RSA |EC |OPENSSH )?PRIVATE KEY-----'
  '(api[_-]?key|secret|password|token)["'"'"']?[[:space:]]*[:=][[:space:]]*["'"'"'][A-Za-z0-9_\-]{24,}["'"'"']'
)
# Lines that are obviously placeholders/examples are exempt from secret rules.
ALLOW='(example|placeholder|your[-_]|<[^>]+>|\.\.\.|xxxx|REPLACE|CHANGE_ME|test|fake|dummy)'

TARGETS=("$@"); [ ${#TARGETS[@]} -eq 0 ] && TARGETS=(.)
FILES=()
while IFS= read -r line; do FILES+=("$line"); done < <(grep -rIl --exclude-dir=.git --exclude-dir=node_modules \
  --exclude-dir=target --exclude-dir=dist --exclude-dir=dist-release \
  --exclude='*.webp' --exclude='*.png' --exclude='*.jpg' --exclude='*.ico' \
  --exclude='*.lock' --exclude='package-lock.json' \
  -e . "${TARGETS[@]}" 2>/dev/null | sort -u)

FAIL=0
for f in "${FILES[@]}"; do
  # 1. Foreign branding must never appear (this file is exempt by construction:
  #    it holds only the regex forms above, which do not match themselves).
  if grep -qiE "$BRAND1|$BRAND2" "$f"; then
    echo "BRANDING: $f"; grep -niE "$BRAND1|$BRAND2" "$f" | head -3; FAIL=1
  fi
  # 2. Secret-shaped strings (placeholder lines exempt).
  for pat in "${SECRET_PATTERNS[@]}"; do
    hits="$(grep -nE "$pat" "$f" 2>/dev/null | grep -vEi "$ALLOW" || true)"
    if [ -n "$hits" ]; then echo "SECRET?: $f  [$pat]"; echo "$hits" | head -3; FAIL=1; fi
  done
  # 3. Personal filesystem paths / private emails other than the author's.
  if grep -nE '/(home|Users)/[A-Za-z0-9._-]+/' "$f" | grep -vE '(/home/hatch|/home/ulg|example|/Users/you)' >/dev/null; then
    echo "PERSONAL-PATH?: $f"; grep -nE '/(home|Users)/[A-Za-z0-9._-]+/' "$f" | head -3; FAIL=1
  fi
done

if [ "$FAIL" -ne 0 ]; then echo "privacy-scan: FAILED" >&2; exit 1; fi
echo "privacy-scan: OK (${#FILES[@]} text files scanned)"
