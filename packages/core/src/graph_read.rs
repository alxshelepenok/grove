use crate::edge::Edge;
use crate::field::FieldValue;
use crate::kind::Kind;
use crate::node_record::NodeRecord;
use crate::state_view::StateView;
use std::collections::{BTreeMap, BTreeSet};

pub trait NodeRead {
    fn record(&self) -> NodeRecord;

    fn kind(&self) -> Kind;

    fn id(&self) -> &str;

    fn title(&self) -> &str;

    fn status(&self) -> &str;

    fn archived(&self) -> bool;

    fn wtype(&self) -> Option<&str>;

    fn cynefin(&self) -> Option<&str>;

    fn fields(&self) -> &BTreeMap<String, FieldValue>;

    fn attrs(&self) -> &BTreeMap<String, String>;

    fn lines(&self, key: &str) -> Vec<String>;

    fn single(&self, key: &str) -> String;

    fn fitness(&self) -> BTreeMap<String, i64>;

    fn attr(&self, key: &str) -> String;
}

pub trait GraphRead {
    type Node: NodeRead;

    fn nodes(&self) -> &BTreeMap<String, Self::Node>;

    fn edges(&self) -> &[Edge];

    fn node_ids(&self) -> BTreeSet<String> {
        self.nodes().keys().cloned().collect()
    }
}

impl NodeRead for NodeRecord {
    fn record(&self) -> NodeRecord {
        self.clone()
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
        &self.data.fields
    }

    fn attrs(&self) -> &BTreeMap<String, String> {
        &self.data.attrs
    }

    fn lines(&self, key: &str) -> Vec<String> {
        NodeRecord::lines(self, key)
    }

    fn single(&self, key: &str) -> String {
        NodeRecord::single(self, key)
    }

    fn fitness(&self) -> BTreeMap<String, i64> {
        NodeRecord::fitness(self)
    }

    fn attr(&self, key: &str) -> String {
        NodeRecord::attr(self, key)
    }
}

impl GraphRead for StateView {
    type Node = NodeRecord;

    fn nodes(&self) -> &BTreeMap<String, Self::Node> {
        &self.records
    }

    fn edges(&self) -> &[Edge] {
        &self.topology.edges
    }
}
