use grove_core::parse_fixture;
use grove_desktop_lib::templates::{ui_dir, Templates};

pub const FIXTURE: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area"

g G-01 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Ship the API"
  area: A-01
  fitness_target: 4
  fitness_current: 1

g G-02 status=verified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Dogfood the loop"
  area: A-01
  fitness_target: 3
  fitness_current: 3

t T-01 status=open t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Scaling"

w W-01 type=feature status=proposed cynefin=complex t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Themed alpha"
  goals: G-01
  theme: T-01

w W-02 type=feature status=ready cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Themed beta"
  goals: G-01
  theme: T-01

w W-03 type=refactor status=progress cynefin=complicated t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Unthemed gamma"
  goals: G-02

w W-04 type=bug status=done cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Unthemed delta"
  goals: G-01

q Q-01 status=open cynefin=complex t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Open question"
q Q-02 status=answered cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Answered question"
  tags: normalization

b B-01 status=proposed cynefin=complicated t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Proposed bet"
b B-02 status=testing cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Testing bet"
b B-03 status=validated cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Validated bet"
  tags: other

y Y-01 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Active probe"
  tags: normalization
  surface: packages/core/src/lib.rs
  invariant:
    | Volatile values are masked at capture time

y Y-02 status=stale t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Stale probe"
  tags: normalization

e W-01 blocks W-02 t_created=2026-07-27T00:00:00Z
e W-02 blocks W-03 t_created=2026-07-27T00:00:00Z
e Q-01 targets G-01 t_created=2026-07-27T00:00:00Z
e B-01 targets G-01 t_created=2026-07-27T00:00:00Z
e Q-02 targets G-02 t_created=2026-07-27T00:00:00Z
e B-02 targets G-02 t_created=2026-07-27T00:00:00Z
e W-09 blocks W-03 t_created=2026-07-27T00:00:00Z

:archive
w W-09 type=feature status=done cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Archived work"
"#;

pub fn fixture_state() -> grove_core::State {
    parse_fixture(FIXTURE).expect("fixture parses")
}

pub fn templates() -> Templates {
    Templates::load(&ui_dir()).expect("templates load")
}
