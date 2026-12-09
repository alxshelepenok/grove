use crate::julia_dict::JuliaDictStorage;

#[derive(Clone, Debug, PartialEq)]
pub enum JVal {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<JVal>),
    Obj(JuliaDictStorage<JVal>),
}
