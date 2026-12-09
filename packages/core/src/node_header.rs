use crate::kind::Kind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeHeader {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub wtype: Option<String>,
    pub status: String,
    pub cynefin: Option<String>,
    pub archived: bool,
}
