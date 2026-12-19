//! Native OpenGL video composition.

#![forbid(unsafe_code)]

pub(crate) mod abi;
pub(crate) mod player;

pub(crate) use player::{Player, State};
