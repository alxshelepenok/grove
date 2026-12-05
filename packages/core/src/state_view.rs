use crate::graph_topology::GraphTopology;
use crate::identity_allocation::IdentityAllocation;
use crate::node_record::NodeRecord;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub struct StateView {
    pub records: BTreeMap<String, NodeRecord>,
    pub topology: GraphTopology,
    pub identity: IdentityAllocation,
}
