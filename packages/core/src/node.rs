use crate::field::FieldValue;
use crate::kind::Kind;
use crate::node_fields::NodeFields;
use crate::node_header::NodeHeader;
use crate::node_record::NodeRecord;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub wtype: Option<String>,
    pub status: String,
    pub cynefin: Option<String>,
    pub attrs: BTreeMap<String, String>,
    pub fields: BTreeMap<String, FieldValue>,
    pub archived: bool,
}

impl Node {
    pub fn new(kind: Kind, id: String) -> Node {
        Node {
            kind,
            id,
            title: String::new(),
            wtype: None,
            status: "proposed".to_string(),
            cynefin: None,
            attrs: BTreeMap::new(),
            fields: BTreeMap::new(),
            archived: false,
        }
    }

    pub fn lines(&self, key: &str) -> Vec<String> {
        match self.fields.get(key) {
            Some(FieldValue::Prose(value)) | Some(FieldValue::RefList(value)) => value.clone(),
            Some(FieldValue::Single(value)) if !value.is_empty() => vec![value.clone()],
            _ => Vec::new(),
        }
    }

    pub fn single(&self, key: &str) -> String {
        match self.fields.get(key) {
            Some(FieldValue::Single(value)) => value.clone(),
            _ => String::new(),
        }
    }

    pub fn set_single(&mut self, key: &str, value: String) {
        self.fields
            .insert(key.to_string(), FieldValue::Single(value));
    }

    pub fn fitness(&self) -> BTreeMap<String, i64> {
        match self.fields.get("fitness") {
            Some(FieldValue::Fitness(value)) => value.clone(),
            _ => BTreeMap::new(),
        }
    }

    pub fn attr(&self, key: &str) -> String {
        self.attrs.get(key).cloned().unwrap_or_default()
    }

    pub fn to_record(&self) -> NodeRecord {
        NodeRecord {
            header: NodeHeader {
                kind: self.kind,
                id: self.id.clone(),
                title: self.title.clone(),
                wtype: self.wtype.clone(),
                status: self.status.clone(),
                cynefin: self.cynefin.clone(),
                archived: self.archived,
            },
            data: NodeFields {
                attrs: self.attrs.clone(),
                fields: self.fields.clone(),
            },
        }
    }

    pub fn from_record(record: NodeRecord) -> Node {
        Node {
            kind: record.header.kind,
            id: record.header.id,
            title: record.header.title,
            wtype: record.header.wtype,
            status: record.header.status,
            cynefin: record.header.cynefin,
            attrs: record.data.attrs,
            fields: record.data.fields,
            archived: record.header.archived,
        }
    }
}
