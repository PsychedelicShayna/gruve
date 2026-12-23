//! Checks the client against the real NeoPi, with a stand-in for the provider. No model is called
//! and nothing is spent. It takes about two minutes, because that is how long NeoPi tries when the
//! connection is lost.
//!
//! ```sh
//! NEOPI=npi-nightly cargo test --test real -- --ignored
//! ```

mod assumptions;
mod connection;
mod failures;
mod provider;
