use crate::edge::Edge;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default)]
pub struct GraphTopology {
    pub node_ids: BTreeSet<String>,
    pub edges: Vec<Edge>,
}
