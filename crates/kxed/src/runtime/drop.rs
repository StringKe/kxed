use super::types::Runtime;

impl Drop for Runtime {
    fn drop(&mut self) {
        self.emergency_stop();
    }
}
