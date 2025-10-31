use super::Value;
use super::window::{WindowInstanceTrait, WindowIv};
use crate::Time;

#[derive(Debug, Clone)]
pub(crate) struct AllAggregationInstance<IV: WindowIv> {
    bucket: IV,
    active: bool,
}

impl<IV: WindowIv> AllAggregationInstance<IV> {
    /// Creates a new all window instance
    pub(crate) fn new(ts: Time, active: bool) -> AllAggregationInstance<IV> {
        let bucket = IV::default(ts);
        AllAggregationInstance { bucket, active }
    }
}

impl<IV: WindowIv> WindowInstanceTrait for AllAggregationInstance<IV> {
    /// You should always call `WindowInstance::update_buckets` before calling `WindowInstance::get_value()`!
    fn get_value(&self, ts: Time) -> Value {
        if !self.active {
            return IV::default(ts).into();
        }
        self.bucket.clone().into()
    }

    fn accept_value(&mut self, v: Value, ts: Time) {
        assert!(self.active);
        self.bucket = self.bucket.clone() + (v, ts).into(); // TODO: Require add_assign rather than add.
    }

    fn update_buckets(&mut self, _ts: Time) {}

    /// Clears the current all window state
    fn deactivate(&mut self) {
        self.active = false;
    }

    /// Returns true if the window instance is currently active. I.e. the target stream instance currently exists.
    fn is_active(&self) -> bool {
        self.active
    }

    /// Restarts the all window
    fn activate(&mut self, ts: Time) {
        self.bucket = IV::default(ts);
        self.active = true;
    }
}
