//! The configuration of catkin_tools in a workspace, the `catkin build` of
//! ROS 1: the keys of the file `catkin config` keeps, and how rbm reads and
//! writes it. rbm sets it with `rbm set catkin`, which is
//! [`crate::cli::ros::commands::set::catkin`].

pub(in crate::cli) mod config;
pub(in crate::cli) mod options;
