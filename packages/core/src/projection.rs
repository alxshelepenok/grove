use crate::node_record::NodeRecord;
use crate::state_view::StateView;

pub trait NodeProjection {
    fn node_record(&self) -> NodeRecord;
}

pub trait StateProjection {
    fn state_view(&self) -> StateView;
}
