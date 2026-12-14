use crate::cli::{run_cli, HELP, SESSION_MUTATE_COMMANDS};
use crate::command_result::{JsonResultRenderer, NestedTextResultRenderer};
use crate::diagnostic::Diagnostic;
use crate::diagnostic_code::Code;
use crate::json_emit::emit_jval;
use crate::json_number::julia_num_repr;
use crate::json_parse::{parse_json, Json};
use crate::json_value::JVal;
use crate::ops::{command_result, OpResult, EXIT_ERR, EXIT_OK};
use crate::toml::{
    bare_key, line_bracket_delta, line_without_comment, parse_line, Line, TomlVal,
    CONFIG_LINE_POLICY,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
pub const MCP_PROTOCOL_VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];
pub const MCP_SERVER_NAME: &str = "grove-mcp";
pub const MCP_SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

pub const ERR_PARSE: i64 = -32700;
pub const ERR_INVALID_REQUEST: i64 = -32600;
pub const ERR_METHOD_NOT_FOUND: i64 = -32601;
pub const ERR_INVALID_PARAMS: i64 = -32602;
pub const ERR_SERVER_NOT_INITIALIZED: i64 = -32002;

pub struct McpServer {
    pub root: String,
    pub session: String,
    pub protocol_version: String,
    pub initialized: bool,
    pub role: Option<String>,
    pub scope: ToolConfig,
}

impl McpServer {
    pub fn new(root: String, session: String) -> McpServer {
        McpServer {
            root,
            session,
            protocol_version: MCP_PROTOCOL_VERSIONS[MCP_PROTOCOL_VERSIONS.len() - 1].to_string(),
            initialized: false,
            role: None,
            scope: ToolConfig::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum PropType {
    Str,
    Int,
    Bool,
}

struct Prop {
    key: &'static str,
    cli: &'static str,
    typ: PropType,
    desc: &'static str,
    choices: &'static [&'static str],
}

#[derive(Clone, Copy)]
struct Annotations {
    read_only: bool,
    destructive: bool,
    idempotent: bool,
}

const RO: Annotations = Annotations {
    read_only: true,
    destructive: false,
    idempotent: true,
};
const MUT: Annotations = Annotations {
    read_only: false,
    destructive: false,
    idempotent: false,
};
const DES: Annotations = Annotations {
    read_only: false,
    destructive: true,
    idempotent: false,
};
const IDEM: Annotations = Annotations {
    read_only: false,
    destructive: false,
    idempotent: true,
};

struct ToolSpec {
    cmd: &'static str,
    title: &'static str,
    desc: &'static str,
    ann: Annotations,
    props: &'static [Prop],
    required: &'static [&'static str],
}

const CYNEFIN: [&str; 4] = ["clear", "complicated", "complex", "chaotic"];
const KINDS: [&str; 8] = ["g", "w", "d", "q", "b", "t", "y", "a"];
const LABELS: [&str; 9] = [
    "blocks",
    "implements",
    "asks",
    "tests",
    "targets",
    "produces",
    "causes",
    "supersedes",
    "distills",
];

const TOOL_SPECS: &[ToolSpec] = &[
    ToolSpec {
        cmd: "init",
        title: "Initialise project",
        desc: "Initialise a grove project: create .grove/state.lock, index.md and glossary.md under the project root. Run once per project; every other tool fails until the lock exists, and a second run refuses rather than overwrites. id-stride, id-offset and id-width tune numeric id allocation for new nodes. Canonical data is null and diagnostics identify the initialised path; text content is canonical NestedText.",
        ann: MUT,
        props: &[
            Prop { key: "id_stride", cli: "id-stride", typ: PropType::Int, desc: "additive gap between successive numeric id suffixes", choices: &[] },
            Prop { key: "id_offset", cli: "id-offset", typ: PropType::Int, desc: "first suffix when a family allocator is empty", choices: &[] },
            Prop { key: "id_width", cli: "id-width", typ: PropType::Int, desc: "minimum digit padding for new ids", choices: &[] },
        ],
        required: &[],
    },
    ToolSpec {
        cmd: "add",
        title: "Add node",
        desc: "Create one node of the given kind. Only kind and title are always required; other fields apply per kind (goals and theme for w, surface or why for y, fitness for g, supersedes for d, targets for q and b) and invalid combinations are rejected on write. Canonical data contains id and kind; text content is canonical NestedText. To modify an existing node use set or field; to connect nodes use link.",
        ann: MUT,
        props: &[
            Prop { key: "kind", cli: "", typ: PropType::Str, desc: "node kind", choices: &KINDS },
            Prop { key: "title", cli: "title", typ: PropType::Str, desc: "short node title, stamped verbatim", choices: &[] },
            Prop { key: "area", cli: "area", typ: PropType::Str, desc: "owning area A-NN (required for kind g)", choices: &[] },
            Prop { key: "type", cli: "type", typ: PropType::Str, desc: "work item type (w)", choices: &["feature", "refactor", "bug", "spike"] },
            Prop { key: "cynefin", cli: "cynefin", typ: PropType::Str, desc: "cynefin class (w, q, b)", choices: &CYNEFIN },
            Prop { key: "goals", cli: "goals", typ: PropType::Str, desc: "comma-separated goal ids (w)", choices: &[] },
            Prop { key: "theme", cli: "theme", typ: PropType::Str, desc: "theme id T-NN (w)", choices: &[] },
            Prop { key: "surface", cli: "surface", typ: PropType::Str, desc: "comma-separated paths (w, y, a)", choices: &[] },
            Prop { key: "from", cli: "from", typ: PropType::Str, desc: "comma-separated provenance ids (y)", choices: &[] },
            Prop { key: "tags", cli: "tags", typ: PropType::Str, desc: "comma-separated glossary terms (y)", choices: &[] },
            Prop { key: "why", cli: "why", typ: PropType::Str, desc: "anchor rationale (y; xor surface)", choices: &[] },
            Prop { key: "status", cli: "status", typ: PropType::Str, desc: "initial status override", choices: &[] },
            Prop { key: "fitness", cli: "fitness", typ: PropType::Str, desc: "retired legacy fitness label (g; writes are rejected, use fitness_kind + fitness_target)", choices: &[] },
            Prop { key: "fitness_kind", cli: "fitness-kind", typ: PropType::Str, desc: "structured fitness kind (g; some fitness value is required for kind g)", choices: &["count", "ratio", "boolean", "metric", "manual"] },
            Prop { key: "fitness_target", cli: "fitness-target", typ: PropType::Str, desc: "structured fitness target (g)", choices: &[] },
            Prop { key: "supersedes", cli: "supersedes", typ: PropType::Str, desc: "comma-separated superseded decision ids (d)", choices: &[] },
            Prop { key: "targets", cli: "targets", typ: PropType::Str, desc: "comma-separated target ids (q, b)", choices: &[] },
            Prop { key: "tests", cli: "tests", typ: PropType::Str, desc: "comma-separated question ids (b)", choices: &[] },
        ],
        required: &["kind", "title"],
    },
    ToolSpec {
        cmd: "set",
        title: "Set node attribute",
        desc: "Apply one guarded transition of a scalar attribute on a node: status, cynefin, type, title, fitness_kind, fitness_target, area or requires_coverage. Illegal transitions (a status skip, a work item whose DoR is not met) are rejected with the reason and a pointer to dor. Canonical data contains id, key and value; text content is canonical NestedText. For list-valued fields such as ac or evidence use field.",
        ann: MUT,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "target node id, e.g. W-12, G-03 or D-40", choices: &[] },
            Prop { key: "key", cli: "", typ: PropType::Str, desc: "attribute key: status|cynefin|type|title|fitness_kind|fitness_target|area|requires_coverage", choices: &[] },
            Prop { key: "value", cli: "", typ: PropType::Str, desc: "new value for the attribute key", choices: &[] },
        ],
        required: &["id", "key", "value"],
    },
    ToolSpec {
        cmd: "field",
        title: "Edit node field",
        desc: "Edit one list-valued field of a node (ac, hypothesis, evidence_strategy, evidence, outcome, goals, surface, and so on): op add appends value, rm removes the entry at the 1-based index given in value, clear empties the field. Canonical data contains id, field, operation and value; text content is canonical NestedText. For scalar attributes use set; for done-work proof on a work item prefer evidence.",
        ann: MUT,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "target node id, e.g. W-12, G-03 or D-40", choices: &[] },
            Prop { key: "field", cli: "", typ: PropType::Str, desc: "field name (ac, hypothesis, evidence_strategy, evidence, outcome, goals, surface, ...)", choices: &[] },
            Prop { key: "op", cli: "", typ: PropType::Str, desc: "field operation", choices: &["add", "rm", "clear"] },
            Prop { key: "value", cli: "", typ: PropType::Str, desc: "entry text (add) or 1-based index (rm)", choices: &[] },
        ],
        required: &["id", "field", "op"],
    },
    ToolSpec {
        cmd: "link",
        title: "Link nodes",
        desc: "Create a directed edge from one node to another with a label: blocks, implements, asks, tests, targets, produces, causes, supersedes or distills. Edges feed the ready, next, path, deps and impact analytics and are checked by invariants, so invalid combinations are rejected. Canonical data contains from, label and to; text content is canonical NestedText. To remove an edge use unlink.",
        ann: MUT,
        props: &[
            Prop { key: "from", cli: "", typ: PropType::Str, desc: "source node id", choices: &[] },
            Prop { key: "label", cli: "", typ: PropType::Str, desc: "edge label", choices: &LABELS },
            Prop { key: "to", cli: "", typ: PropType::Str, desc: "target node id", choices: &[] },
        ],
        required: &["from", "label", "to"],
    },
    ToolSpec {
        cmd: "unlink",
        title: "Unlink nodes",
        desc: "Remove one directed edge identified by its from node, label and to node. Refuses when the removal would break graph invariants. Canonical data contains from, label and to; text content is canonical NestedText. To create an edge use link.",
        ann: MUT,
        props: &[
            Prop { key: "from", cli: "", typ: PropType::Str, desc: "source node id", choices: &[] },
            Prop { key: "label", cli: "", typ: PropType::Str, desc: "edge label", choices: &LABELS },
            Prop { key: "to", cli: "", typ: PropType::Str, desc: "target node id", choices: &[] },
        ],
        required: &["from", "label", "to"],
    },
    ToolSpec {
        cmd: "evidence",
        title: "Append evidence",
        desc: "Append one evidence entry to a work item's evidence field: the canonical way to record done-work proof, which dor, gate and distill read. Canonical data contains work and text; text content is canonical NestedText. Equivalent to field with field=evidence and op=add, but self-documenting.",
        ann: MUT,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "work item id W-NN", choices: &[] },
            Prop { key: "text", cli: "", typ: PropType::Str, desc: "evidence line to append", choices: &[] },
        ],
        required: &["id", "text"],
    },
    ToolSpec {
        cmd: "fitness",
        title: "Set fitness delta",
        desc: "Record how much one work item contributes toward one goal: the per-goal delta, where +N advances the goal, 0 is neutral and -N regresses it. Typically set at creation and re-set when scope changes (the last write wins); the deltas surface in dor breakdowns and execution packets. Canonical data contains work, goal and delta; text content is canonical NestedText. An unknown work item or goal id fails with `missing: <id>` (exit 5). Use set for scalar attributes and field for list fields; this tool only edits the delta.",
        ann: MUT,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "work item id W-NN", choices: &[] },
            Prop { key: "goal", cli: "", typ: PropType::Str, desc: "goal id G-NN", choices: &[] },
            Prop { key: "delta", cli: "", typ: PropType::Int, desc: "per-goal delta (+N, 0, or -N)", choices: &[] },
        ],
        required: &["id", "goal", "delta"],
    },
    ToolSpec {
        cmd: "archive",
        title: "Archive goal",
        desc: "Archive a verified goal together with its exclusive subgraph (w, d, q, b, t) by setting their archived flag; archived nodes stay in the lock but leave active views, so this is a soft removal, not a deletion, and hard to reverse. Requires distillation first: a linked Discovery or a null-distill attestation from distill; gate reports whether the goal is due. Canonical data contains goal and archived; text content is canonical NestedText.",
        ann: DES,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "goal id G-NN", choices: &[] },
        ],
        required: &["id"],
    },
    ToolSpec {
        cmd: "distill",
        title: "Distillation worksheet",
        desc: "Derive distillation candidates for a verified goal: what its subgraph produced and what should survive in Discoveries before archive. Refuses with the current status when the goal is not verified. Read-only unless null=true, which appends a null-distill attestation to the audit journal; state.lock itself is not mutated. Canonical data contains goal, precondition_met, linked_das, null_attested and candidates, or the null attestation result; text content is canonical NestedText. Run this before archive when no Discovery captures the goal.",
        ann: MUT,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "goal id G-NN", choices: &[] },
            Prop { key: "null", cli: "null", typ: PropType::Bool, desc: "write a null-distill attestation", choices: &[] },
        ],
        required: &["id"],
    },
    ToolSpec {
        cmd: "render",
        title: "Render index",
        desc: "Regenerate index.md from the current state.lock. Idempotent and safe to re-run; most mutating tools already auto-render, so use it after out-of-band edits or when index.md looks stale. Canonical data is null and diagnostics report transaction findings; text content is canonical NestedText.",
        ann: IDEM,
        props: &[],
        required: &[],
    },
    ToolSpec {
        cmd: "repair",
        title: "Repair lock checksum",
        desc: "Accept whatever is currently in state.lock and recompute its checksum; confirm=true is required. Last resort when check reports a checksum mismatch after a manual edit or merge: it blesses the file as-is, so inspect the contents first. Canonical data is null and diagnostics identify the repaired path; text content is canonical NestedText.",
        ann: IDEM,
        props: &[
            Prop { key: "confirm", cli: "confirm", typ: PropType::Bool, desc: "accept current lock contents", choices: &[] },
        ],
        required: &["confirm"],
    },
    ToolSpec {
        cmd: "ready",
        title: "List ready work items",
        desc: "List work items in status ready, critical-path first. Canonical data contains rows with id, title and critical; text content is canonical NestedText. Use this for the whole queue; use next when you want a single recommendation, or packet for one item's full context.",
        ann: RO,
        props: &[],
        required: &[],
    },
    ToolSpec {
        cmd: "next",
        title: "Propose next work item",
        desc: "Propose the single next work item to execute. Canonical data contains the same execution-packet fields as packet, or null with a diagnostic when no work is ready; text content is canonical NestedText. The start-of-session default; ready shows the whole queue instead, and packet fetches an arbitrary work item.",
        ann: RO,
        props: &[],
        required: &[],
    },
    ToolSpec {
        cmd: "packet",
        title: "Execution packet",
        desc: "Fetch the full execution context for one work item. Canonical data contains work, goals, fitness, rationale, reproduction, hypothesis, exit and acceptance criteria, evidence strategy, plan, evidence, linked decisions, dependencies and readiness; text content is canonical NestedText. Fetch this before starting or resuming any work item; next returns the same context only for its single proposal, and show returns the node record without execution context. cone=true adds multi-hop structural context over blocks edges (cone-depth default 4, cone-max default 50 nodes); deps returns just the blocker ids. An unknown id fails with `not found` (exit 5).",
        ann: RO,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "work item id W-NN", choices: &[] },
            Prop { key: "cone", cli: "cone", typ: PropType::Bool, desc: "append multi-hop structural context on blocks", choices: &[] },
            Prop { key: "cone_depth", cli: "cone-depth", typ: PropType::Int, desc: "cone BFS hops (default 4)", choices: &[] },
            Prop { key: "cone_max", cli: "cone-max", typ: PropType::Int, desc: "cone node cap (default 50)", choices: &[] },
        ],
        required: &["id"],
    },
    ToolSpec {
        cmd: "deps",
        title: "Upstream blockers",
        desc: "Find transitive predecessors over blocks edges: every node that must finish before the given node can start. Canonical data contains id and predecessors in dependency order; text content is canonical NestedText. impact is the downstream mirror; path shows the whole critical chain.",
        ann: RO,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "target node id, e.g. W-12, G-03 or D-40", choices: &[] },
        ],
        required: &["id"],
    },
    ToolSpec {
        cmd: "impact",
        title: "Downstream impact",
        desc: "Find transitive successors over blocks edges: every node the given node blocks from starting. Canonical data contains id and successors; text content is canonical NestedText. deps is the upstream mirror.",
        ann: RO,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "target node id, e.g. W-12, G-03 or D-40", choices: &[] },
        ],
        required: &["id"],
    },
    ToolSpec {
        cmd: "path",
        title: "Critical path",
        desc: "Find the critical path: the longest chain of unfinished blocks edges. Canonical data contains chain in dependency order; text content is canonical NestedText. Use it to see the current bottleneck end to end; deps and impact cover a single node's neighborhood.",
        ann: RO,
        props: &[],
        required: &[],
    },
    ToolSpec {
        cmd: "triage",
        title: "Triage discovery need",
        desc: "Rank open work items by discovery need. Canonical data contains rows with work, title, coverage, declared, uncertainty, fragile and suggestion; text content is canonical NestedText. Read-only advisory input for deciding which work item needs a Discovery next; gate is the pass-or-fail check on the project.",
        ann: RO,
        props: &[],
        required: &[],
    },
    ToolSpec {
        cmd: "dor",
        title: "DoR breakdown",
        desc: "Evaluate Definition of Ready for one work item. Canonical data contains work, conjuncts with label, ok and detail, and the final ready value; text content is canonical NestedText. Run it before resume to confirm a work item can start; set status=progress consults the same conjuncts.",
        ann: RO,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "work item id W-NN", choices: &[] },
        ],
        required: &["id"],
    },
    ToolSpec {
        cmd: "show",
        title: "Show node record",
        desc: "Fetch one node's full record. Canonical data contains record with kind, status, timestamps, populated fields and incident edges; text content is canonical NestedText. An unknown id returns null data and a diagnostic (exit code 5). list filters many nodes by kind or status; packet adds a work item's execution context.",
        ann: RO,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "target node id, e.g. W-12, G-03 or D-40", choices: &[] },
        ],
        required: &["id"],
    },
    ToolSpec {
        cmd: "list",
        title: "List nodes",
        desc: "List nodes filtered by required kind (g, w, d, q, b, t, y or a). Canonical data contains kind and rows with id, status, title and optional cynefin, plus applied filters; text content is canonical NestedText. Optional status and cynefin filters (cynefin = the clear/complicated/complex/chaotic complexity class) narrow the set. show returns one record in full; status summarises the whole project.",
        ann: RO,
        props: &[
            Prop { key: "kind", cli: "", typ: PropType::Str, desc: "node kind", choices: &KINDS },
            Prop { key: "status", cli: "status", typ: PropType::Str, desc: "status filter", choices: &[] },
            Prop { key: "cynefin", cli: "cynefin", typ: PropType::Str, desc: "cynefin filter", choices: &CYNEFIN },
        ],
        required: &["kind"],
    },
    ToolSpec {
        cmd: "check",
        title: "Check invariants",
        desc: "Verify the state.lock checksum and all structural invariants. Canonical data contains ok and diagnostic details; text content is canonical NestedText. On a checksum mismatch after a deliberate edit see repair.",
        ann: RO,
        props: &[],
        required: &[],
    },
    ToolSpec {
        cmd: "validate",
        title: "Run external validators",
        desc: "Run every configured external validator in file order over the complete current state, including archived records. Read-only and refuses pending transaction recovery. Canonical data contains ordered validators with name, status and details; text content is canonical NestedText. Exit 0 means all allow, exit 3 means at least one denial, and exit 1 means a configuration, runner, or protocol failure.",
        ann: RO,
        props: &[],
        required: &[],
    },
    ToolSpec {
        cmd: "status",
        title: "Status summary",
        desc: "Summarise the current project. Canonical data contains progress, alignment_triggers and invariants; text content is canonical NestedText. stats is the historical counterpart; check is pass-or-fail on invariants.",
        ann: RO,
        props: &[],
        required: &[],
    },
    ToolSpec {
        cmd: "stats",
        title: "Workflow statistics",
        desc: "Compute read-only telemetry from the journal and the lock: record and mutation counts, cycle time, DoR first-pass rate, bets, discovery, undo and surprise. Canonical data contains the metric groups; text content is canonical NestedText. status summarises current state instead.",
        ann: RO,
        props: &[],
        required: &[],
    },
    ToolSpec {
        cmd: "diff",
        title: "Structural diff",
        desc: "Compute a structural diff of nodes and edges against a git ref (since, default HEAD). Canonical data contains since, nodes and edges; text content is canonical NestedText. Requires the project root to be a git repository; outside one it fails with a `not a git repository` error naming the root. log shows who changed what and when.",
        ann: RO,
        props: &[
            Prop { key: "since", cli: "since", typ: PropType::Str, desc: "git ref to diff against (default HEAD)", choices: &[] },
        ],
        required: &[],
    },
    ToolSpec {
        cmd: "log",
        title: "Journal timeline",
        desc: "Build a timeline of node and edge timestamps plus journal records, newest first. Canonical data contains limit, rows and an optional id_filter; each row contains date, source, action, subject and details. Text content is canonical NestedText. The limit defaults to 200 and 0 means unlimited; stats aggregates the same history into metrics.",
        ann: RO,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "optional node id filter", choices: &[] },
            Prop { key: "limit", cli: "limit", typ: PropType::Int, desc: "row cap (default 200; 0 = unlimited)", choices: &[] },
        ],
        required: &[],
    },
    ToolSpec {
        cmd: "renumber",
        title: "Renumber node",
        desc: "Change a node's id and rewrite every reference to it across the graph. Refuses while the old id appears in done-work evidence. Canonical data contains from and to; text content is canonical NestedText. Journal-recorded, but ids quoted in external documents will dangle.",
        ann: MUT,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "current node id", choices: &[] },
            Prop { key: "to", cli: "to", typ: PropType::Str, desc: "new id", choices: &[] },
        ],
        required: &["id", "to"],
    },
    ToolSpec {
        cmd: "resume",
        title: "Resume work item",
        desc: "Adopt this session's token on a progress work item, taking ownership of it: on success the item stays in progress with the session id and timestamp stamped on it. Canonical data contains work and session; text content is canonical NestedText. Refuses when the item is not in progress. handoff transfers ownership to another session; revert drops the claim and returns the work item to ready.",
        ann: MUT,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "work item id W-NN", choices: &[] },
        ],
        required: &["id"],
    },
    ToolSpec {
        cmd: "handoff",
        title: "Hand off work item",
        desc: "Transfer ownership of a progress work item to another session token; only the current holder can. Canonical data contains work and session; text content is canonical NestedText. resume is how the receiving session picks the item up.",
        ann: MUT,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "work item id W-NN", choices: &[] },
            Prop { key: "to", cli: "to", typ: PropType::Str, desc: "new owner session token", choices: &[] },
        ],
        required: &["id", "to"],
    },
    ToolSpec {
        cmd: "revert",
        title: "Revert to ready",
        desc: "Return a progress work item to ready and clear its session claim (holder or stale claim only); refuses when the item is not in progress. Canonical data contains work and status; text content is canonical NestedText. For rolling back graph mutations use undo.",
        ann: MUT,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "work item id W-NN", choices: &[] },
        ],
        required: &["id"],
    },
    ToolSpec {
        cmd: "undo",
        title: "Undo mutations",
        desc: "Roll back the last N mutations (steps, default 1) by truncating the journal and replaying it. Destructive to audit history: the undone journal records are gone for good. Canonical data contains steps; text content is canonical NestedText. For session claims use revert instead.",
        ann: DES,
        props: &[
            Prop { key: "steps", cli: "steps", typ: PropType::Int, desc: "number of mutations to revert (default 1)", choices: &[] },
        ],
        required: &[],
    },
    ToolSpec {
        cmd: "gate",
        title: "Distillation gate",
        desc: "Evaluate whether the project passes the distillation gate: baseline, treewidth delta, work items done since baseline and what would distill (thresholds theta default 0 and n default 5). Canonical data contains the gate measurements and due result; text content is canonical NestedText. Appends a gate record to the audit journal but never mutates state.lock; distill derives the candidates and archive is the action.",
        ann: MUT,
        props: &[
            Prop { key: "theta", cli: "theta", typ: PropType::Int, desc: "surface overflow threshold (default 0)", choices: &[] },
            Prop { key: "n", cli: "n", typ: PropType::Int, desc: "done-count threshold (default 5)", choices: &[] },
        ],
        required: &[],
    },
    ToolSpec {
        cmd: "revalidate",
        title: "Revalidate discovery",
        desc: "Move a stale Discovery back to active by paying a fresh anchor: new surface paths and/or provenance ids. Canonical data contains id, status, line, surface and from; text content is canonical NestedText. The Discovery's new status and revalidation log are visible via show. An unknown id fails with `not found` (exit 5). To copy a Discovery into another project use promote.",
        ann: MUT,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "discovery id Y-NN", choices: &[] },
            Prop { key: "surface", cli: "surface", typ: PropType::Str, desc: "comma-separated fresh anchor paths", choices: &[] },
            Prop { key: "from", cli: "from", typ: PropType::Str, desc: "comma-separated provenance ids", choices: &[] },
        ],
        required: &["id"],
    },
    ToolSpec {
        cmd: "glossary",
        title: "Rename glossary term",
        desc: "Atomically rename one glossary term in glossary.md and rewrite the Discovery tags that reference it: both halves change together or not at all. Refuses when the term is unknown. Canonical data contains old and new; text content is canonical NestedText.",
        ann: MUT,
        props: &[
            Prop { key: "old", cli: "", typ: PropType::Str, desc: "existing glossary term", choices: &[] },
            Prop { key: "new", cli: "", typ: PropType::Str, desc: "replacement term", choices: &[] },
        ],
        required: &["old", "new"],
    },
    ToolSpec {
        cmd: "projects",
        title: "List projects",
        desc: "List the project registry. Canonical data contains rows with name, path, created and last_opened; text content is canonical NestedText. Entries are created and refreshed automatically as grove commands run inside a project; this server is bound to a single root at startup.",
        ann: RO,
        props: &[],
        required: &[],
    },
    ToolSpec {
        cmd: "promote",
        title: "Promote discovery",
        desc: "Copy a Discovery into another project (registry name or directory) with origin provenance; the copy arrives as proposed and the target project's state is written, unlike revalidate, which refreshes in place. Canonical data contains id, origin_project and origin_id; text content is canonical NestedText.",
        ann: MUT,
        props: &[
            Prop { key: "id", cli: "", typ: PropType::Str, desc: "discovery id Y-NN", choices: &[] },
            Prop { key: "to", cli: "to", typ: PropType::Str, desc: "target project (directory or registry name)", choices: &[] },
        ],
        required: &["id", "to"],
    },
];

fn spec_for(cmd: &str) -> Option<&'static ToolSpec> {
    TOOL_SPECS.iter().find(|s| s.cmd == cmd)
}

fn jstr(s: &str) -> String {
    emit_jval(&JVal::Str(s.to_string()))
}

fn emit_id(id: &Json) -> String {
    match id {
        Json::Int(i) => i.to_string(),
        Json::Float(f) => julia_num_repr(*f),
        Json::Str(s) => jstr(s),
        _ => "null".to_string(),
    }
}

fn result_response(id: &Json, result: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{}}}",
        emit_id(id),
        result
    )
}

fn protocol_error_response(id: &Json, code: i64, diag: Diagnostic) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":{},\"message\":{},\"data\":{{\"diagnostics\":[{}]}}}}}}",
        emit_id(id),
        code,
        jstr(&diag.render()),
        diag.to_json()
    )
}

fn error_response(id: &Json, code: i64, message: &str) -> String {
    protocol_error_response(id, code, Diagnostic::error(Code::Interface, message))
}

fn help_description(cmd: &str) -> String {
    for raw in HELP.lines() {
        let line = raw.trim_start();
        if !line.starts_with(cmd) {
            continue;
        }
        let rest = &line[cmd.len()..];
        if !rest.is_empty() && !rest.starts_with(' ') {
            continue;
        }
        let b = line.as_bytes();
        let mut i = 0;
        let mut last_gap_end = None;
        while i + 1 < b.len() {
            if b[i] == b' ' && b[i + 1] == b' ' {
                let mut j = i;
                while j < b.len() && b[j] == b' ' {
                    j += 1;
                }
                last_gap_end = Some(j);
                i = j;
            } else {
                i += 1;
            }
        }
        if let Some(s) = last_gap_end {
            let d = line[s..].trim();
            if !d.is_empty() {
                return d.to_string();
            }
        }
        let d = line.trim();
        if !d.is_empty() {
            return d.to_string();
        }
    }
    format!("grove {cmd}")
}

fn tool_description(spec: &ToolSpec) -> String {
    if spec.desc.is_empty() {
        help_description(spec.cmd)
    } else {
        spec.desc.to_string()
    }
}

fn prop_schema_json(prop: &Prop) -> String {
    let typ = match prop.typ {
        PropType::Str => "string",
        PropType::Int => "integer",
        PropType::Bool => "boolean",
    };
    let mut s = format!(
        "{{\"type\":\"{}\",\"description\":{}}}",
        typ,
        jstr(prop.desc)
    );
    if !prop.choices.is_empty() {
        let vals: Vec<String> = prop.choices.iter().map(|c| jstr(c)).collect();
        s.insert_str(s.len() - 1, &format!(",\"enum\":[{}]", vals.join(",")));
    }
    s
}

fn string_map_schema_json() -> &'static str {
    r#"{"type":"object","additionalProperties":{"type":"string"}}"#
}

fn diagnostic_schema_json() -> String {
    format!(
        concat!(
            r#"{{"type":"object","properties":{{"severity":{{"type":"string","enum":["error","warning","info"]}},"#,
            r#""code":{{"type":"string","enum":["SYSTEM","INTERFACE","INVARIANT","OPERATIONAL"]}},"issue":{{"type":"string"}},"#,
            r#""details":{}}},"required":["severity","code","issue"],"additionalProperties":false}}"#,
        ),
        string_map_schema_json(),
    )
}

fn check_data_schema_json() -> String {
    format!(
        concat!(
            r#"{{"type":"object","properties":{{"ok":{{"type":"boolean"}},"details":{{"type":"array","items":{}}}}},"#,
            r#""required":["ok","details"],"additionalProperties":false}}"#,
        ),
        diagnostic_schema_json(),
    )
}

fn status_data_schema_json() -> String {
    format!(
        concat!(
            r#"{{"type":"object","properties":{{"progress":{{"type":"array","items":{{"type":"object","properties":{{"#,
            r#""id":{{"type":"string"}},"title":{{"type":"string"}},"session":{{"type":"string"}},"stale_for_agent":{{"type":"boolean"}},"#,
            r#""session_detail":{{"type":"string"}},"options_hint":{{"type":"string"}}}},"#,
            r#""required":["id","title","session","stale_for_agent","session_detail","options_hint"],"additionalProperties":false}}}},"#,
            r#""alignment_triggers":{{"type":"array","items":{{"type":"string"}}}},"invariants":{{"type":"object","properties":{{"#,
            r#""ok":{{"type":"boolean"}},"details":{{"type":"array","items":{}}}}},"#,
            r#""required":["ok","details"],"additionalProperties":false}}}},"#,
            r#""required":["progress","alignment_triggers","invariants"],"additionalProperties":false}}"#,
        ),
        diagnostic_schema_json(),
    )
}

fn validate_data_schema_json() -> String {
    format!(
        concat!(
            r#"{{"type":"object","properties":{{"validators":{{"type":"array","items":{{"type":"object","properties":{{"#,
            r#""name":{{"type":"string"}},"status":{{"type":"string","enum":["allow","deny","error"]}},"#,
            r#""details":{{"type":"array","items":{{"type":"object","properties":{{"issue":{{"type":"string"}},"details":{}}},"#,
            r#""required":["issue"],"additionalProperties":false}}}}}},"#,
            r#""required":["name","status","details"],"additionalProperties":false}}}}}},"#,
            r#""required":["validators"],"additionalProperties":false}}"#,
        ),
        string_map_schema_json(),
    )
}

fn tool_output_schema_json(command: &str) -> String {
    let data_schema = match command {
        "ready" => concat!(
            r#"{"type":"object","properties":{"rows":{"type":"array","items":{"type":"object","#,
            r#""properties":{"id":{"type":"string"},"title":{"type":"string"},"critical":{"type":"boolean"}},"#,
            r#""required":["id","title","critical"],"additionalProperties":false}}},"required":["rows"],"additionalProperties":false}"#,
        )
        .to_string(),
        "dor" => concat!(
            r#"{"type":"object","properties":{"work":{"type":"string"},"conjuncts":{"type":"array","items":{"type":"object","#,
            r#""properties":{"label":{"type":"string"},"ok":{"type":"boolean"},"detail":{"type":"string"}},"#,
            r#""required":["label","ok","detail"],"additionalProperties":false}},"ready":{"type":"boolean"}},"#,
            r#""required":["work","conjuncts","ready"],"additionalProperties":false}"#,
        )
        .to_string(),
        "projects" => concat!(
            r#"{"type":"object","properties":{"rows":{"type":"array","items":{"type":"object","#,
            r#""properties":{"name":{"type":"string"},"path":{"type":"string"},"created":{"type":"string"},"last_opened":{"type":"string"}},"#,
            r#""required":["name","path","created","last_opened"],"additionalProperties":false}}},"required":["rows"],"additionalProperties":false}"#,
        )
        .to_string(),
        "check" => check_data_schema_json(),
        "status" => status_data_schema_json(),
        "validate" => validate_data_schema_json(),
        _ => r#"{"type":"object"}"#.to_string(),
    };
    let diagnostic_schema = diagnostic_schema_json();
    format!(
        concat!(
            r#"{{"type":"object","properties":{{"version":{{"type":"integer","const":1}},"command":{{"type":"string","const":{}}},"#,
            r#""exitCode":{{"type":"integer"}},"data":{{"anyOf":[{},{{"type":"null"}}]}},"diagnostics":{{"type":"array","items":{}}}}},"#,
            r#""required":["version","command","exitCode","data","diagnostics"],"additionalProperties":false}}"#,
        ),
        jstr(command),
        data_schema,
        diagnostic_schema,
    )
}

fn tool_json(spec: &ToolSpec) -> String {
    let mut props = String::new();
    for (i, p) in spec.props.iter().enumerate() {
        if i > 0 {
            props.push(',');
        }
        props.push_str(&format!("{}:{}", jstr(p.key), prop_schema_json(p)));
    }
    let required: Vec<String> = spec.required.iter().map(|r| jstr(r)).collect();
    format!(
        "{{\"name\":{},\"title\":{},\"description\":{},\"inputSchema\":{{\"type\":\"object\",\"properties\":{{{}}},\"required\":[{}],\"additionalProperties\":false}},\"outputSchema\":{},\"annotations\":{{\"readOnlyHint\":{},\"destructiveHint\":{},\"idempotentHint\":{},\"openWorldHint\":false}}}}",
        jstr(spec.cmd),
        jstr(spec.title),
        jstr(&tool_description(spec)),
        props,
        required.join(","),
        tool_output_schema_json(spec.cmd),
        spec.ann.read_only,
        spec.ann.destructive,
        spec.ann.idempotent
    )
}

fn served_tools(server: &McpServer) -> Vec<&'static str> {
    TOOL_SPECS
        .iter()
        .filter(|spec| tool_allowed(server, spec.cmd))
        .map(|spec| spec.cmd)
        .collect()
}

fn tool_allowed(server: &McpServer, name: &str) -> bool {
    if server.scope.disabled.iter().any(|d| d == name) {
        return false;
    }
    match &server.role {
        Some(r) => server
            .scope
            .roles
            .get(r)
            .is_some_and(|scope| scope.tools.iter().any(|t| t == name)),
        None => true,
    }
}

fn tools_list_json(server: &McpServer) -> String {
    let tools: Vec<String> = TOOL_SPECS
        .iter()
        .filter(|spec| tool_allowed(server, spec.cmd))
        .map(tool_json)
        .collect();
    format!("{{\"tools\":[{}]}}", tools.join(","))
}

#[derive(Default)]
pub struct ToolConfig {
    pub disabled: Vec<String>,
    pub roles: BTreeMap<String, RoleScope>,
}

#[derive(Default)]
pub struct RoleScope {
    pub tools: Vec<String>,
    pub instructions: Option<String>,
}

pub fn mcp_config_path() -> PathBuf {
    crate::projects::user_grove_dir().join("mcp.toml")
}

fn string_list(v: &TomlVal) -> Option<Vec<String>> {
    match v {
        TomlVal::Arr(items) => {
            let mut out = Vec::new();
            for it in items {
                match it {
                    TomlVal::Str(s) => out.push(s.clone()),
                    _ => return None,
                }
            }
            Some(out)
        }
        _ => None,
    }
}

fn step_config(
    line: &str,
    cfg: &mut ToolConfig,
    seen_roles: &mut Vec<String>,
    role: &mut Option<(String, RoleScope)>,
) -> Option<()> {
    match parse_line(line, CONFIG_LINE_POLICY).ok()? {
        Line::Blank => {}
        Line::ArrayHeader(_) => return None,
        Line::Header(k) => {
            if let Some((name, scope)) = role.take() {
                cfg.roles.insert(name, scope);
            }
            if let Some(r) = k.strip_prefix("roles.") {
                if !r.is_empty() && bare_key(r) && seen_roles.contains(&r.to_string()) {
                    return None;
                }
                if !r.is_empty() && bare_key(r) {
                    seen_roles.push(r.to_string());
                    *role = Some((r.to_string(), RoleScope::default()));
                }
            }
        }
        Line::Assign(k, v) => {
            if let Some((_, scope)) = role.as_mut() {
                if k == "tools" {
                    if !scope.tools.is_empty() {
                        return None;
                    }
                    scope.tools = string_list(&v)?;
                } else if k == "instructions" {
                    if scope.instructions.is_some() {
                        return None;
                    }
                    scope.instructions = match &v {
                        TomlVal::Str(s) => Some(s.clone()),
                        _ => return None,
                    };
                }
            } else if k == "disabled" {
                if !cfg.disabled.is_empty() {
                    return None;
                }
                cfg.disabled = string_list(&v)?;
            }
        }
    }
    Some(())
}

fn parse_tool_config(text: &str) -> Option<ToolConfig> {
    let mut cfg = ToolConfig::default();
    let mut seen_roles: Vec<String> = Vec::new();
    let mut role: Option<(String, RoleScope)> = None;
    let mut acc = String::new();
    let mut depth = 0i32;
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if depth > 0 {
            depth += line_bracket_delta(raw);
            acc.push('\n');
            acc.push_str(line_without_comment(raw));
            if depth > 0 {
                continue;
            }
            if depth < 0 {
                return None;
            }
            let joined = std::mem::take(&mut acc);
            step_config(&joined, &mut cfg, &mut seen_roles, &mut role)?;
            continue;
        }
        let d = line_bracket_delta(raw);
        if d > 0 {
            depth = d;
            acc = line_without_comment(raw).to_string();
            continue;
        }
        step_config(raw, &mut cfg, &mut seen_roles, &mut role)?;
    }
    if depth > 0 {
        return None;
    }
    if let Some((name, scope)) = role.take() {
        cfg.roles.insert(name, scope);
    }
    Some(cfg)
}

fn unknown_tool_names(cfg: &ToolConfig) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for name in cfg
        .disabled
        .iter()
        .chain(cfg.roles.values().flat_map(|r| r.tools.iter()))
    {
        if spec_for(name).is_none() && !seen.contains(name) {
            seen.push(name.clone());
        }
    }
    seen
}

pub fn load_tool_config() -> Option<ToolConfig> {
    let path = mcp_config_path();
    if !path.is_file() {
        return Some(ToolConfig::default());
    }
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!(
            "{}",
            Diagnostic::warning_details(
                Code::System,
                "could not read mcp.toml, serving all tools",
                vec![("path".to_string(), path.display().to_string())],
            )
            .render()
        );
        return None;
    };
    let Some(cfg) = parse_tool_config(&text) else {
        eprintln!(
            "{}",
            Diagnostic::warning_details(
                Code::System,
                "malformed mcp.toml, serving all tools",
                vec![("path".to_string(), path.display().to_string())],
            )
            .render()
        );
        return None;
    };
    let unknown = unknown_tool_names(&cfg);
    if !unknown.is_empty() {
        eprintln!(
            "{}",
            Diagnostic::warning_details(
                Code::System,
                "mcp.toml names unknown commands, ignoring them",
                vec![("commands".to_string(), unknown.join(", "))],
            )
            .render()
        );
    }
    Some(cfg)
}

fn coerce_value(v: &Json, typ: PropType) -> Result<String, String> {
    match v {
        Json::Str(s) => {
            if typ == PropType::Bool && s != "true" && s != "false" {
                return Err(format!("expected boolean, got string {}", jstr(s)));
            }
            Ok(s.clone())
        }
        Json::Int(i) => Ok(i.to_string()),
        Json::Float(f) => Ok(julia_num_repr(*f)),
        Json::Bool(b) => match typ {
            PropType::Int => Err("expected integer, got boolean".to_string()),
            _ => Ok(if *b { "true" } else { "false" }.to_string()),
        },
        _ => Err("expected string, number, or boolean".to_string()),
    }
}

fn validate_args(spec: &ToolSpec, args: &[(String, Json)]) -> Result<(), Diagnostic> {
    let mut unknown: Vec<&str> = Vec::new();
    for (k, _) in args {
        if !spec.props.iter().any(|p| p.key == k) {
            unknown.push(k);
        }
    }
    if !unknown.is_empty() {
        let allowed: Vec<&str> = spec.props.iter().map(|p| p.key).collect();
        return Err(Diagnostic::error_details(
            Code::Interface,
            "unknown arguments",
            vec![
                ("unknown".to_string(), unknown.join(", ")),
                ("allowed".to_string(), allowed.join(", ")),
            ],
        ));
    }
    let missing: Vec<&str> = spec
        .required
        .iter()
        .filter(|r| !args.iter().any(|(k, _)| k == *r))
        .copied()
        .collect();
    if !missing.is_empty() {
        return Err(Diagnostic::error_details(
            Code::Interface,
            "missing required arguments",
            vec![("missing".to_string(), missing.join(", "))],
        ));
    }
    Ok(())
}

fn build_argv(
    server: &McpServer,
    spec: &ToolSpec,
    args: &[(String, Json)],
) -> Result<Vec<String>, Diagnostic> {
    let mut positional: Vec<String> = Vec::new();
    let mut flags: Vec<String> = Vec::new();
    for prop in spec.props {
        let Some((_, v)) = args.iter().rev().find(|(k, _)| k == prop.key) else {
            continue;
        };
        let s = coerce_value(v, prop.typ).map_err(|m| {
            Diagnostic::error_details(
                Code::Interface,
                "argument could not be converted",
                vec![
                    ("argument".to_string(), prop.key.to_string()),
                    ("error".to_string(), m),
                ],
            )
        })?;
        if prop.cli.is_empty() {
            positional.push(s);
        } else if prop.typ == PropType::Bool {
            if s == "true" {
                flags.push(format!("--{}", prop.cli));
            }
        } else {
            flags.push(format!("--{}={s}", prop.cli));
        }
    }
    let mut argv = vec![spec.cmd.to_string()];
    if spec.cmd == "glossary" {
        argv.push("rename".to_string());
    }
    if spec.cmd == "set" {
        argv.push(positional[0].clone());
        argv.push(format!("{}={}", positional[1], positional[2]));
    } else {
        argv.extend(positional);
    }
    argv.extend(flags);
    argv.push(format!("--root={}", server.root));
    if SESSION_MUTATE_COMMANDS.contains(&spec.cmd) {
        argv.push(format!("--session={}", server.session));
    }
    Ok(argv)
}

fn tool_result_json(command: &str, r: &OpResult) -> String {
    let result = command_result(command, r);
    let text = result.render(&NestedTextResultRenderer);
    let structured = result.render(&JsonResultRenderer);
    format!(
        "{{\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"structuredContent\":{},\"isError\":{}}}",
        jstr(&text),
        structured,
        r.code != EXIT_OK
    )
}

fn tool_error_json(command: &str, diag: Diagnostic) -> String {
    tool_result_json(command, &OpResult::fail_diag(EXIT_ERR, diag))
}

fn negotiate_version(params: Option<&Json>) -> String {
    let requested = params
        .and_then(|p| p.get("protocolVersion"))
        .and_then(|v| v.as_str());
    match requested {
        Some(v) if MCP_PROTOCOL_VERSIONS.contains(&v) => v.to_string(),
        _ => MCP_PROTOCOL_VERSIONS[MCP_PROTOCOL_VERSIONS.len() - 1].to_string(),
    }
}

const MCP_INSTRUCTIONS: &str = "Grove is a graph-driven workflow protocol. Start every session with the status and next tools; keep check green.";

fn mcp_instructions(server: &McpServer) -> String {
    let base = match &server.role {
        None => MCP_INSTRUCTIONS.to_string(),
        Some(role) => {
            let text = server
                .scope
                .roles
                .get(role)
                .and_then(|scope| scope.instructions.as_deref())
                .unwrap_or(MCP_INSTRUCTIONS);
            format!("Active grove role: {role}.\n{text}")
        }
    };
    format!("{} Binary v{}.", base, MCP_SERVER_VERSION)
}

fn initialize_result_json(server: &McpServer, version: &str) -> String {
    format!(
        "{{\"protocolVersion\":{},\"capabilities\":{{\"tools\":{{\"listChanged\":false}}}},\"serverInfo\":{{\"name\":{},\"version\":{}}},\"instructions\":{}}}",
        jstr(version),
        jstr(MCP_SERVER_NAME),
        jstr(MCP_SERVER_VERSION),
        jstr(&mcp_instructions(server))
    )
}

pub fn handle_message(server: &mut McpServer, line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let msg = match parse_json(trimmed) {
        Ok(v) => v,
        Err(e) => {
            return Some(protocol_error_response(
                &Json::Null,
                ERR_PARSE,
                Diagnostic::error_details(
                    Code::Interface,
                    "request could not be parsed",
                    vec![("error".to_string(), e)],
                ),
            ))
        }
    };
    if matches!(msg, Json::Arr(_)) {
        return Some(error_response(
            &Json::Null,
            ERR_INVALID_REQUEST,
            "JSON-RPC batches are not used by MCP",
        ));
    }
    if !matches!(msg, Json::Obj(_)) {
        return Some(error_response(
            &Json::Null,
            ERR_INVALID_REQUEST,
            "expected a JSON-RPC object",
        ));
    }
    let id = msg.get("id").cloned();
    let method = match msg.get("method").and_then(|m| m.as_str()) {
        Some(m) => m.to_string(),
        None => {
            return Some(error_response(
                id.as_ref().unwrap_or(&Json::Null),
                ERR_INVALID_REQUEST,
                "request is missing method",
            ))
        }
    };
    let params = msg.get("params").cloned();
    let Some(id) = id else {
        if method == "notifications/initialized" {
            server.initialized = true;
        }
        return None;
    };
    match method.as_str() {
        "initialize" => {
            let version = negotiate_version(params.as_ref());
            server.protocol_version = version.clone();
            Some(result_response(
                &id,
                &initialize_result_json(server, &version),
            ))
        }
        "notifications/initialized" => {
            server.initialized = true;
            Some(result_response(&id, "{}"))
        }
        "ping" => Some(result_response(&id, "{}")),
        "tools/list" => {
            if !server.initialized {
                return Some(error_response(
                    &id,
                    ERR_SERVER_NOT_INITIALIZED,
                    "server is not initialized, complete initialization first",
                ));
            }
            Some(result_response(&id, &tools_list_json(server)))
        }
        "tools/call" => {
            if !server.initialized {
                return Some(error_response(
                    &id,
                    ERR_SERVER_NOT_INITIALIZED,
                    "server is not initialized, complete initialization first",
                ));
            }
            Some(handle_tools_call(server, &id, params.as_ref()))
        }
        _ => Some(error_response(
            &id,
            ERR_METHOD_NOT_FOUND,
            &format!("method not found {method}"),
        )),
    }
}

fn handle_tools_call(server: &McpServer, id: &Json, params: Option<&Json>) -> String {
    let name = params
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("");
    if name.is_empty() {
        return error_response(id, ERR_INVALID_PARAMS, "tools call is missing params.name");
    }
    let served = served_tools(server).join(", ");
    let spec = match spec_for(name) {
        Some(s) if tool_allowed(server, name) => s,
        _ => {
            return protocol_error_response(
                id,
                ERR_INVALID_PARAMS,
                Diagnostic::error_details(
                    Code::Interface,
                    "unknown tool",
                    vec![
                        ("tool".to_string(), name.to_string()),
                        ("known".to_string(), served),
                    ],
                ),
            )
        }
    };
    let empty: Vec<(String, Json)> = Vec::new();
    let args = match params.and_then(|p| p.get("arguments")) {
        None | Some(Json::Null) => &empty,
        Some(Json::Obj(o)) => o,
        Some(_) => {
            return error_response(
                id,
                ERR_INVALID_PARAMS,
                "tools call arguments must be an object",
            )
        }
    };
    if let Err(d) = validate_args(spec, args) {
        return result_response(id, &tool_error_json(name, d));
    }
    let argv = match build_argv(server, spec, args) {
        Ok(a) => a,
        Err(d) => return result_response(id, &tool_error_json(name, d)),
    };
    let r = run_cli(&argv);
    result_response(id, &tool_result_json(name, &r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_output_preserves_partial_stdout_on_failure() {
        let mut result = OpResult::fail_diag(4, Diagnostic::error(Code::Invariant, "guard failed"));
        result.out = "partial output\n".to_string();
        result.data = Some(Box::new(crate::CommandValue::dictionary(vec![(
            "partial".to_string(),
            crate::CommandValue::String("output".to_string()),
        )])));
        let value = parse_json(&tool_result_json("set", &result)).unwrap();
        let structured = value.get("structuredContent").unwrap();
        assert_eq!(
            structured
                .get("data")
                .and_then(|data| data.get("partial"))
                .and_then(Json::as_str),
            Some("output")
        );
        assert_eq!(structured.get("exitCode").and_then(Json::as_i64), Some(4));
        let text = match value.get("content") {
            Some(Json::Arr(items)) => items[0].get("text").and_then(Json::as_str).unwrap(),
            _ => panic!("content must be an array"),
        };
        assert_eq!(
            text,
            "Partial: output\nDiagnostics:\n    -\n        Severity: error\n        Code: INVARIANT\n        Issue: guard failed\n"
        );
    }
}
