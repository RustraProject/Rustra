//! Check the optional API without workspace feature unification.
#[cfg(feature = "discovery")]
pub use framework::discovery::Discovery;
#[cfg(feature = "gateway")]
pub use framework::gateway::Gateway;
#[cfg(feature = "http-client")]
pub use framework::http_client::Client;
#[cfg(feature = "resilience")]
pub use framework::resilience::{Budget, Bulkhead, Circuit};
