use crate::edge::Edge;
use crate::graph_topology::GraphTopology;
use crate::identity_allocation::IdentityAllocation;
use crate::node::Node;
use crate::state_view::StateView;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct State {
    pub nodes: BTreeMap<String, Node>,
    pub edges: Vec<Edge>,
    pub counters: BTreeMap<char, i64>,
    pub id_stride: i64,
    pub id_offset: i64,
    pub id_pad_width: i64,
}

impl Default for State {
    fn default() -> State {
        State {
            nodes: BTreeMap::new(),
            edges: Vec::new(),
            counters: BTreeMap::new(),
            id_stride: 1,
            id_offset: 1,
            id_pad_width: 2,
        }
    }
}

impl State {
    pub fn identity_allocation(&self) -> IdentityAllocation {
        IdentityAllocation {
            counters: self.counters.clone(),
            stride: self.id_stride,
            offset: self.id_offset,
            width: self.id_pad_width,
        }
    }

    pub fn apply_identity_allocation(&mut self, allocation: IdentityAllocation) {
        self.counters = allocation.counters;
        self.id_stride = allocation.stride;
        self.id_offset = allocation.offset;
        self.id_pad_width = allocation.width;
    }

    pub fn graph_topology(&self) -> GraphTopology {
        GraphTopology {
            node_ids: self.nodes.keys().cloned().collect(),
            edges: self.edges.clone(),
        }
    }

    pub fn to_view(&self) -> StateView {
        StateView {
            records: self
                .nodes
                .iter()
                .map(|(id, node)| (id.clone(), node.to_record()))
                .collect(),
            topology: self.graph_topology(),
            identity: self.identity_allocation(),
        }
    }
}
