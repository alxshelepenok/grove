---
type: policy
status: stable
---

# Compliance

## Scope

This document records Grove's regulatory posture, release signing coverage,
network egress, and telemetry policy. It is an engineering record of project
decisions, not legal advice.

### CRA applicability analysis

Grove is free and open-source software (AGPL-3.0), developed and distributed by
a single developer outside any commercial activity: no sale, no paid support, no
donations gate, no monetised distribution channel. The EU Cyber Resilience Act
(Regulation (EU) 2024/2847) targets products "made available on the market" in
the course of a commercial activity, and its recitals carve out free and
open-source software developed and supplied outside commercial activity. On that
reading, Grove is very unlikely to fall under the CRA's manufacturer or
open-source software steward obligations today.

This is an analysis, not a ruling. The conclusion is revisited when any of the
following triggers occurs:

- Any form of monetisation: paid support, sponsorship tiers tied to the
  software, paid features, or a hosted offering.
- Distribution through a commercial entity or under a dual-licensing
  arrangement.
- Employment or contracting of the maintainer to work on Grove.
- Publication of ENISA guidance or member-state practice that materially changes
  the treatment of non-commercial OSS under the CRA.
- Grove reaching 1.0, as a scheduled checkpoint.

Until a trigger fires, Grove keeps the lightweight transparency artifacts
described in [annex-vii.md](./annex-vii.md) as good practice, not as CRA
conformity documentation.

## Obligations

### Telemetry policy

Grove collects no telemetry: no analytics, no crash reporting, no usage metrics,
no update check beyond the manifest fetch the user explicitly runs through the
installer. There is no telemetry code in any package; a regression here is a bug
to report via the security policy.

## Implementation

### Versioning and support policy

Grove follows semantic versioning. Compatibility of stored state is defined by
the lock-file generation, not by the release version.

- Only the latest release receives fixes, security or otherwise. Security fixes
  ship as patch releases on the current line. This matches the
  supported-versions table in [SECURITY.md](../../SECURITY.md).
- Older releases receive nothing. The installer enforces forward movement: it
  refuses manifests with a sequence number lower than the installed one
  (anti-rollback state in `~/.grove/.sequence`).

### Network egress allowlist

The installed binaries (`grove`, `grove-mcp`, `grove-desktop`) make no network
calls. `grove-mcp` speaks MCP over stdio only; it does not call LLM provider
APIs - the MCP client (Kimi Code, Claude Desktop, ...) owns that traffic. The
desktop UI is restricted by CSP.

| Host                             | Who contacts it                              | What for                                                                                                     |
| -------------------------------- | -------------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `raw.githubusercontent.com`      | `install.sh`, `install.ps1`                  | Latest `manifest.json` / `manifest.json.sig` and the installers themselves                                   |
| `github.com` (release downloads) | `install.sh`, `install.ps1`, manual installs | Pinned manifests and release artifacts; artifact URLs are pinned to this host and any other host is rejected |
| `ghcr.io`                        | CI only (trivy)                              | Vulnerability database download; never contacted by shipped software                                         |

The installers refuse artifact URLs outside the GitHub release host (see the
allowlist check in `install.sh` / `install.ps1`). The `GROVE_ARTIFACT_URL`
break-glass mode bypasses all verification by explicit opt-in and is documented
as such.

### Release signing coverage

Signatures are RSA-2048/PSS with the dedicated release key.

| Artifact                                                       | Signed                         | Notes                                                                                                    |
| -------------------------------------------------------------- | ------------------------------ | -------------------------------------------------------------------------------------------------------- |
| `manifest.json`                                                | Yes (`manifest.json.sig`)      | Root of trust: version, sequence, expiry, per-artifact SHA-256 and size                                  |
| `SHA256SUMS`                                                   | Yes (`SHA256SUMS.sig`)         | Hashes of all release binaries and bundles                                                               |
| `sbom.cdx.json`                                                | Yes                            | CycloneDX 1.6 SBOM, mirrored under `documents/security/artifacts/`                                       |
| `vex.json`                                                     | Yes                            | VEX statements, mirrored under `documents/security/artifacts/`                                           |
| `grove-skill.tar.gz`                                           | Yes (`grove-skill.tar.gz.sig`) | Agent skill archive                                                                                      |
| `install.sh` / `install.ps1`                                   | Yes (`.sig`)                   | Re-signed only when the committed copy fails verification                                                |
| CLI / desktop portable `tar.gz`                                | Indirectly                     | Covered by the signed manifest hashes and `SHA256SUMS.sig`; GitHub build-provenance attestation attached |
| OS bundles (`msi`, `nsis setup.exe`, `dmg`, `deb`, `AppImage`) | Indirectly                     | Same coverage as above; no Authenticode signature or Apple notarization                                  |
