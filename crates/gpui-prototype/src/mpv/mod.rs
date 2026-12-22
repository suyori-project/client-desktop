//! Safe `libmpv` ABI layouts and event-driven playback state.

#![forbid(unsafe_code)]

pub(crate) mod abi;
pub(crate) mod state;

pub(crate) use state::{MpvState, OPTIONS, PROPERTIES};
