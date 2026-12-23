//! Checks the client against the real NeoPi, with a stand-in for the provider. No model is called
//! and nothing is spent. It takes about a minute, because NeoPi tries hard to reach
//! a provider that does not answer.
//!
//! ```sh
//! NEOPI=npi-nightly cargo test --test real -- --ignored
//! ```

mod assumptions;
mod failures;
mod provider;
