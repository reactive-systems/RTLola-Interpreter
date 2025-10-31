pub(crate) use self::instance_aggregations::InstanceAggregationTrait;
pub(crate) use self::stores::{
    GlobalStore, InstanceStore, WindowParameterization, WindowParameterizationKind,
};
pub(crate) use self::window::SlidingWindow;
pub use rtlola_io_plugins::value::Value;

mod all_aggregations;
mod discrete_window;
mod instance_aggregations;
mod stores;
mod window;
mod window_aggregations;
