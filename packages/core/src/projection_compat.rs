use crate::graph_read::{GraphRead, NodeRead};
use crate::node::Node;
use crate::node_record::NodeRecord;
use crate::projection::{NodeProjection, StateProjection};
use crate::state::State;
use crate::state_view::StateView;
use crate::{Edge, FieldValue, Kind};
use std::collections::BTreeMap;

impl NodeProjection for Node {
    fn node_record(&self) -> NodeRecord {
        self.to_record()
    }
}

impl NodeProjection for NodeRecord {
    fn node_record(&self) -> NodeRecord {
        self.clone()
    }
}

impl StateProjection for State {
    fn state_view(&self) -> StateView {
        self.to_view()
    }
}

impl StateProjection for StateView {
    fn state_view(&self) -> StateView {
        self.clone()
    }
}

impl NodeRead for Node {
    fn record(&self) -> NodeRecord {
        self.to_record()
    }

    fn kind(&self) -> Kind {
        self.kind
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn status(&self) -> &str {
        &self.status
    }

    fn archived(&self) -> bool {
        self.archived
    }

    fn wtype(&self) -> Option<&str> {
        self.wtype.as_deref()
    }

    fn cynefin(&self) -> Option<&str> {
        self.cynefin.as_deref()
    }

    fn fields(&self) -> &BTreeMap<String, FieldValue> {
        &self.fields
    }

    fn attrs(&self) -> &BTreeMap<String, String> {
        &self.attrs
    }

    fn lines(&self, key: &str) -> Vec<String> {
        Node::lines(self, key)
    }

    fn single(&self, key: &str) -> String {
        Node::single(self, key)
    }

    fn fitness(&self) -> BTreeMap<String, i64> {
        Node::fitness(self)
    }

    fn attr(&self, key: &str) -> String {
        Node::attr(self, key)
    }
}

impl GraphRead for State {
    type Node = Node;

    fn nodes(&self) -> &BTreeMap<String, Self::Node> {
        &self.nodes
    }

    fn edges(&self) -> &[Edge] {
        &self.edges
    }
}
