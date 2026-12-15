---
type: reference
status: stable
---

# Commit and branch naming

Naming conventions for commits and branches.

## Surface

### Commit subjects

| Kind           | Subject form         | Example                                                |
| -------------- | -------------------- | ------------------------------------------------------ |
| Grove-anchored | `type: N-NN (title)` | `fix: W-155 (add a code formatting example to a post)` |
| Non-grove      | `type: title`        | `work: bump dependencies`                              |

Rules:

- The node id `N-NN` takes `N` from `W` or `G` and uses the id exactly as grove
  allocated it.
- No scope after the type tag: `feat: W-12 (…)` is valid,
  `feat(parser): W-12 (…)` is not.
- Every subject stays a single line without a body.

Additional examples (non-grove work):

| Commit                                                 |
| ------------------------------------------------------ |
| `work: distill and archive verified goals`             |
| `docs: update the branch and commit naming convention` |

### Branches convention

| Branch                | Purpose                                                                 |
| --------------------- | ----------------------------------------------------------------------- |
| `release/vX.Y.Z`      | Release line work, including the post-release transparency commit-back. |
| `feat/(W\|G)-NNN`     | Features carried by a work item or a goal.                              |
| `fix/(W\|G)-NNN`      | Bug fixes carried by a work item or a goal.                             |
| `refactor/(W\|G)-NNN` | Behavior-preserving refactors.                                          |
| `docs/(W\|G)-NNN`     | Documentation work carried by a node.                                   |
| `work/(W\|G)-NNN`     | Tracked chores, maintenance with a node.                                |
| `work/version-vX.Y.Z` | Version bumps preparing a release.                                      |
| `work/archive-vX.Y.Z` | Distilling and archiving goals as part of the work on a release.        |
| `dependabot/*`        | Dependabot's own format, never renamed.                                 |
