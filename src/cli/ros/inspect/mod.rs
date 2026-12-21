//! Finding out what there is to run: [`distro`] finds the ROS installations of
//! the machine, and [`introspect`] looks into the packages of a workspace
//! through its own command line.

pub(super) mod distro;
pub(super) mod introspect;
