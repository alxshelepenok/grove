#!/usr/bin/env bash
set -u
cd "$(dirname "$0")/../.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

pass=0
fail=0
report() {
  if [ "$1" -eq 0 ]; then pass=$((pass+1)); echo "PASS: $2"; else fail=$((fail+1)); echo "FAIL: $2"; fi
}

mkdir -p "$work/repo/bin" "$work/repo/packages/desktop/ui/js/vendor" "$work/tools"
cp bin/sbom.sh "$work/repo/bin/sbom.sh"

cat > "$work/tools/cyclonedx" <<'EOF'
#!/usr/bin/env bash
set -eu
while [ $# -gt 0 ]; do
  if [ "$1" = "--manifest-path" ]; then manifest=$2; break; fi
  shift
done
case "$manifest" in
  packages/core/Cargo.toml) output=packages/core/grove-core.cdx.json ;;
  packages/mcp/Cargo.toml) output=packages/mcp/grove-mcp.cdx.json ;;
  packages/desktop/src-tauri/Cargo.toml) output=packages/desktop/src-tauri/grove-desktop.cdx.json ;;
esac
mkdir -p "$(dirname "$output")"
printf '{"components":[]}\n' > "$output"
EOF

cat > "$work/tools/trivy" <<'EOF'
#!/usr/bin/env bash
set -eu
while [ $# -gt 0 ]; do
  if [ "$1" = "--output" ]; then output=$2; break; fi
  shift
done
printf '{"components":[]}\n' > "$output"
EOF

cat > "$work/tools/julia" <<'EOF'
#!/usr/bin/env bash
set -eu
cp "${@: -1}" "$3"
EOF

chmod +x "$work/tools/cyclonedx" "$work/tools/trivy" "$work/tools/julia"

cat > "$work/expected.tsv" <<'EOF'
d3.js	d3	7.9.0	f2094bbf6141b359722c4fe454eb6c4b0f0e42cc10cc7af921fc158fceb86539
rx.js	rxjs	7.8.2	2152e8a794982170a4c1dae32a74e31a81218fd74781c27b0d628a02bf532413
three.module.min.js	three	0.185.1	86bcee248b64f44bcfc23c331ae74619061957d59cab040171dcb6fb5900beb6
three.core.min.js	three	0.185.1	05b2609338c76cd65daf74f3ac515bc9a5045e1b3b33edc07d8c9bd55250fa90
EOF

validate() {
  python - "$1" "$work/expected.tsv" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as source:
    components = json.load(source)["components"]

actual = [
    (
        component["properties"][0]["value"].removeprefix("js/vendor/"),
        component["name"],
        component["version"],
        component["hashes"][0]["content"],
    )
    for component in components
]

with open(sys.argv[2], encoding="utf-8") as source:
    expected = [tuple(line.rstrip("\n").split("\t")) for line in source]

raise SystemExit(actual != expected)
PY
}

run_sbom() {
  (
    cd "$work/repo"
    PATH="$work/tools:$PATH" bin/sbom.sh --cyclonedx-bin "$work/tools/cyclonedx" --trivy-bin "$work/tools/trivy" --output "$1"
  )
}

cp packages/desktop/ui/js/vendor/PROVENANCE.md "$work/repo/packages/desktop/ui/js/vendor/PROVENANCE.md"
run_sbom "$work/aligned.json" >/dev/null && validate "$work/aligned.json"
report $? "aligned provenance yields all exact vendored tuples"

cat > "$work/repo/packages/desktop/ui/js/vendor/PROVENANCE.md" <<'EOF'
|File|Package|Version|Upstream URL|SHA-256|
|---|---|---|---|---|
|`d3.js`|[d3](https://www.npmjs.com/package/d3) (ISC license)|7.9.0|`https://example.test/d3.js`|`f2094bbf6141b359722c4fe454eb6c4b0f0e42cc10cc7af921fc158fceb86539`|
|`rx.js`|[rxjs](https://www.npmjs.com/package/rxjs) (Apache-2.0 license)|7.8.2|`https://example.test/rx.js`|`2152e8a794982170a4c1dae32a74e31a81218fd74781c27b0d628a02bf532413`|
|`three.module.min.js`|[three](https://www.npmjs.com/package/three) (MIT license)|0.185.1|`https://example.test/three.module.min.js`|`86bcee248b64f44bcfc23c331ae74619061957d59cab040171dcb6fb5900beb6`|
|`three.core.min.js`|[three](https://www.npmjs.com/package/three) (MIT license)|0.185.1|`https://example.test/three.core.min.js`|`05b2609338c76cd65daf74f3ac515bc9a5045e1b3b33edc07d8c9bd55250fa90`|
EOF
run_sbom "$work/compact.json" >/dev/null && validate "$work/compact.json"
report $? "compact provenance yields all exact vendored tuples"

printf '# no table\n' > "$work/repo/packages/desktop/ui/js/vendor/PROVENANCE.md"
if run_sbom "$work/malformed.json" >"$work/malformed.out" 2>&1; then r=1; else r=0; fi
grep -q "no vendored entries parsed" "$work/malformed.out" || r=1
report $r "malformed provenance fails with the no-entry error"

: > "$work/repo/packages/desktop/ui/js/vendor/PROVENANCE.md"
if run_sbom "$work/empty.json" >"$work/empty.out" 2>&1; then r=1; else r=0; fi
grep -q "no vendored entries parsed" "$work/empty.out" || r=1
report $r "empty provenance fails with the no-entry error"

echo "$pass passed, $fail failed"
[ "$fail" -eq 0 ]
