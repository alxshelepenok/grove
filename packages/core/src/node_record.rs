use crate::node_fields::NodeFields;
use crate::node_header::NodeHeader;
use std::ops::Deref;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeRecord {
    pub header: NodeHeader,
    pub data: NodeFields,
}

impl NodeRecord {
    pub fn lines(&self, key: &str) -> Vec<String> {
        self.data.lines(key)
    }

    pub fn single(&self, key: &str) -> String {
        self.data.single(key)
    }

    pub fn fitness(&self) -> std::collections::BTreeMap<String, i64> {
        self.data.fitness()
    }

    pub fn attr(&self, key: &str) -> String {
        self.data.attr(key)
    }
}

impl Deref for NodeRecord {
    type Target = NodeHeader;

    fn deref(&self) -> &Self::Target {
        &self.header
    }
}
