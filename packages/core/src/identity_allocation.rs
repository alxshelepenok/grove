use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct IdentityAllocation {
    pub counters: BTreeMap<char, i64>,
    pub stride: i64,
    pub offset: i64,
    pub width: i64,
}

impl Default for IdentityAllocation {
    fn default() -> Self {
        Self {
            counters: BTreeMap::new(),
            stride: 1,
            offset: 1,
            width: 2,
        }
    }
}
