# Glossary

| Term | Definition | Source |
| --- | --- | --- |
| normalization | Masking volatile values (timestamps, checksums, session tokens, machine-specific paths) at capture time so fixtures stay byte-stable across runs and machines | D-01 |
| causal-inversion | A dependency edge whose required-by direction opposes the information flow, e.g. an assumption targeting the task whose purpose is to validate that assumption | W-02 |
| thin-adapter | An integration surface (MCP server, desktop bridge) that maps its native operations 1:1 onto the core CLI contract and inherits core guards verbatim instead of reimplementing semantics | Y-03 |
| verify-then-parse | A signed artifact (manifest, bootstrap script) is never parsed before its detached signature verifies against the embedded public key; every check fails closed | Y-04 |
| pinned-origin | A hard-coded HTTPS host allowlist the installer trusts (GitHub Releases + raw.githubusercontent.com); artifact URLs on any other host are rejected | Y-04 |
| dsh | The DeepSeek Harness CLI and agent runtime; everything in it (models, tools, sessions, UI) is a swappable plugin | D-12 |
| cordis | The plugin microkernel under dsh; a plugin is a TS module exporting apply(ctx) whose registrations roll back on unload | D-12 |
| bundle | The dsh distribution format: an npm package with a dsh.bundle.patch entry pointing at a cordis.patch.yml that mounts the plugin into a profile | D-12 |
| url-plain-asset | An embedded asset filename kept free of characters that need URL percent-encoding, because webviews decode such paths inconsistently across platforms | Y-08 |
| uname-shim | A fake `uname` executable prepended to PATH that reports a foreign OS and architecture, so cross-platform shell code takes the target branch during a local run | Q-06 |
| neo4j | A graph database Grove can mirror into as a read-only Cypher projection for ad-hoc analytics and cross-project federation; never the authoritative store | Q-07 |
| dom-free-module | A JS module with no DOM, WebGL, or global dependency that carries pure interaction math, so a plain test runner can exercise it outside a browser | D-17 |
| vendored-esm-pair | Two vendored files where the module entry imports its sibling by a relative specifier, keeping a library loadable without an import map; each file carries its own provenance row and the SBOM deduplicates them by purl | D-18 |
| served-dom-harness | A throwaway HTTP server that mounts the real ui tree behind a minimal DOM skeleton, so the actual view module runs in a real browser and interaction bugs surface as page errors and observable DOM state | W-128 |
| causality-cone | The bounded dependency neighborhood of a work item: backward blocks-predecessors in contraction order, forward blocks-successors as impact, per-goal fragility and relevant discoveries | D-20 |
| rendered-contract | The observable outputs a test may pin: rendered HTML markup, view-model data, pure-function results (never source text, identifiers, or stylesheet internals, which rot on every refactor) | W-165 |
| beam-geometry | Real box instances stretched between node centers to draw a 3D edge thicker than the WebGL one-pixel linewidth cap; thickness is set in world units tuned against the default camera radius | W-168 |
| label-fade | One shared pure curve mapping zoom-out factor to text opacity (smoothstep from full to ghost to gone) fed per frame into every label system, instead of per-view visibility thresholds | W-170 |
| backdrop-ordering | Decorative transparent line layers in a three.js scene draw with an explicit low renderOrder and depthWrite=false, so backdrop grids composite first and can never win the depth test or darken semantic edges at crossings | W-172 |
| natural-id-order | Node ids sort by their numeric suffix (W-99 before W-100), not byte-wise string order; byte-wise order comes from the BTreeMap key set and breaks once a family passes ninety-nine | Y-21 |
| tdqs | The mcp-tdqs rubric (npx mcp-tdqs lint and score) grading MCP server tool descriptions on dimensions such as purpose clarity, usage guidelines, and contextual completeness | Y-23 |
| macos-install-compat | macOS install compatibility adaptations: the launcher icon rides the portable archive as an icns, PATH lines land in created-on-demand zsh startup files, and a local uname shim exercises macos branches in Git Bash | Y-26 |
| frame-budget | Per-frame work on the 3D graph and cone scenes stays inside the validated interaction budget: the quadratic layout at 1000 nodes and fragility rendering hold interactive rates | Y-30 |
| ray-tracing | The experimental graph ray tracing mode is a bespoke GLSL3 brute-force tracer (ray-sphere plus ray-segment tests with shadow rays), adding zero supply-chain surface | Y-33 |
| embedded-skill | docs/skills is the single corpus embedded into the grove binary and packed into the signed grove-skill.tar.gz archive; MCP-only surfaces stay Rust | Y-49 |
| branch-naming | Contributor branches pair a commit type with a work or goal ID, or use work/version-vX.Y.Z for version bumps and work/archive-vX.Y.Z for release distillation and archival | Y-57 |
| markdown-reflow | Tracked markdown prose is reflowed by prettier to a hard 80-column limit via bin/md-format.sh; machine-parsed markdown (vendored PROVENANCE.md) and .grove/ stay excluded | Y-59 |
| terminal-integrity | Closed-state discipline across the lifecycle: terminal nodes refuse user-fired set/field/fitness/evidence (undo, repair, renumber and derivations are sanctioned lanes), a validated assumption stays falsifiable, derived goal status follows the live aggregate, and archiving the last goal retires orphaned shared resources with their goals fields intact | T-12 |
| test-isolation | Preventing ambient user configuration or host privileges from determining a test outcome | W-267 |
| session-lock | Shared reader and exclusive writer leases protected by a bounded mutation lock | W-270 |
| flaky-test-acceptance | Evidence required to demonstrate that a test observes the intended behavior independently of timing and scheduling | D-81 |
| release-version | Version shared by release manifests, workspace lock entries and the running MCP server | W-265 |
