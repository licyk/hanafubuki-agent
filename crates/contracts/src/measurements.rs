//! A declarative interest in durable, content-free operation measurements.
//! No plugin code runs on the sampling or commit path.
use crate::{Registry, RegistryService};
use kardia_macros::Service;

#[derive(Service, Default)]
#[service(name = "agent-measurements")]
pub struct MeasurementRegistry(Registry<()>);

impl MeasurementRegistry {
    pub fn subscribed(&self) -> bool {
        self.0
            .snapshot()
            .entries()
            .iter()
            .any(|entry| !entry.is_retired())
    }
}

impl RegistryService for MeasurementRegistry {
    type Item = ();
    fn registry(&self) -> &Registry<Self::Item> {
        &self.0
    }
}
