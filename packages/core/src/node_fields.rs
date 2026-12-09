use crate::field::FieldValue;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeFields {
    pub attrs: BTreeMap<String, String>,
    pub fields: BTreeMap<String, FieldValue>,
}

impl NodeFields {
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

    pub fn fitness(&self) -> BTreeMap<String, i64> {
        match self.fields.get("fitness") {
            Some(FieldValue::Fitness(value)) => value.clone(),
            _ => BTreeMap::new(),
        }
    }

    pub fn attr(&self, key: &str) -> String {
        self.attrs.get(key).cloned().unwrap_or_default()
    }
}
