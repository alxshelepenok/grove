#[derive(Clone, Debug)]
pub struct Edge {
    pub from: String,
    pub label: String,
    pub to: String,
    pub t_created: Option<String>,
}

impl Edge {
    pub fn new(from: &str, label: &str, to: &str) -> Edge {
        Edge {
            from: from.to_string(),
            label: label.to_string(),
            to: to.to_string(),
            t_created: None,
        }
    }
}
