//! The file of `ros2-systemd-manager`, read once to be turned into `rbm.toml`.

/// The file `ros2-systemd-manager` read, which rbm replaces.
pub(super) const LEGACY_FILE: &str = "ros2_services.yaml";

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::Deserialize;

use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::config::Variable;

use super::{list, string};

#[derive(Deserialize)]
pub struct Legacy {
    runtime: Runtime,
    workspaces: IndexMap<String, Workspace>,
}

#[derive(Deserialize)]
#[serde(default)]
struct Runtime {
    user: String,
    group: String,
    home: PathBuf,
    shell: PathBuf,
    restart: String,
    restart_sec: Option<Variable>,
}

impl Default for Runtime {
    fn default() -> Self {
        Runtime {
            user: "root".to_string(),
            group: "root".to_string(),
            home: PathBuf::from("/root"),
            shell: PathBuf::from("/bin/bash"),
            restart: "on-failure".to_string(),
            restart_sec: None,
        }
    }
}

#[derive(Deserialize)]
struct Workspace {
    path: PathBuf,
    setup_script: Option<String>,
    setup_scripts: Option<Vec<String>>,
    ros_domain_id: Option<u32>,
    #[serde(default)]
    services: Vec<Service>,
}

#[derive(Deserialize)]
struct Service {
    unit_name: String,
    launch_command: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    service_options: Vec<String>,
    #[serde(default)]
    use_root: bool,
    setup_script: Option<String>,
    setup_scripts: Option<Vec<String>>,
    #[serde(default = "yes")]
    enable: bool,
    #[serde(default)]
    explicit_start: bool,
    #[serde(default)]
    explicit_stop: bool,
}

fn yes() -> bool {
    true
}

/// The file at `path`, when there is one.
pub fn read(path: &Path) -> CliResult<Option<Legacy>> {
    if !path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(path).map_err(|error| {
        anyhow::Error::new(error).context(format!("could not read {}", path.display()))
    })?;
    serde_saphyr::from_str(&text)
        .map(Some)
        .map_err(|error: serde_saphyr::Error| {
            CliError::failure(format!("{} could not be read: {}", path.display(), error))
        })
}

/// The scripts a service sources: its own when it names any, the
/// workspace's otherwise; absolute, and in order.
fn scripts(workspace: &Workspace, service: &Service) -> Vec<String> {
    let (list, one) = match (&service.setup_scripts, &service.setup_script) {
        (Some(scripts), _) => (Some(scripts), None),
        (None, Some(script)) => (None, Some(script)),
        _ => (
            workspace.setup_scripts.as_ref(),
            workspace.setup_script.as_ref(),
        ),
    };
    list.map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .chain(one)
        .map(|script| workspace.path.join(script).to_string_lossy().into_owned())
        .collect()
}

/// A line the old tool wrote into the `[Service]` section of a unit: what
/// comes before the first `=` names the setting, and the rest is its value.
fn setting(line: &str) -> (&str, &str) {
    line.trim().split_once('=').unwrap_or((line.trim(), ""))
}

/// The file as `rbm.toml`. Every service carries the directory, the setup
/// scripts and the ROS domain of its workspace, so it runs the same as it did.
/// A service that lists one setting twice cannot be a table, and is refused
/// by name.
pub fn to_toml(legacy: &Legacy, directory: &Path) -> CliResult<String> {
    let runtime = &legacy.runtime;
    let mut out =
        String::from("# Services as systemd units, turned from ros2_services.yaml.\n\n[default]\n");
    out.push_str(&format!("user = {}\n", string(&runtime.user)));
    out.push_str(&format!("group = {}\n", string(&runtime.group)));
    out.push_str(&format!(
        "home = {}\n",
        string(&runtime.home.to_string_lossy())
    ));
    out.push_str(&format!(
        "shell = {}\n",
        string(&runtime.shell.to_string_lossy())
    ));
    if !runtime.restart.trim().is_empty() {
        out.push_str(&format!("restart = {}\n", string(&runtime.restart)));
    }
    if let Some(restart_sec) = &runtime.restart_sec {
        out.push_str(&format!("restart_sec = {}\n", string(&restart_sec.0)));
    }

    for (key, workspace) in &legacy.workspaces {
        out.push_str(&format!("\n# The workspace `{key}`\n"));
        for service in &workspace.services {
            out.push_str("\n[[service]]\n");
            out.push_str(&format!("name = {}\n", string(&service.unit_name)));
            out.push_str(&format!("command = {}\n", string(&service.launch_command)));
            if let Some(description) = &service.description {
                out.push_str(&format!("description = {}\n", string(description)));
            }
            if !service.depends_on.is_empty() {
                out.push_str(&format!("requires = [{}]\n", list(&service.depends_on)));
            }
            if !service.service_options.is_empty() {
                let (mut keys, mut settings) = (Vec::new(), Vec::new());
                for line in &service.service_options {
                    let (key, value) = setting(line);
                    if keys.contains(&key) {
                        return Err(CliError::with_help(
                            format!(
                                "{} lists `{key}` twice under service_options",
                                service.unit_name
                            ),
                            "a table holds each setting once: combine them, for example through `/bin/sh -c`".to_string(),
                        ));
                    }
                    keys.push(key);
                    settings.push(format!("{key} = {}", string(value)));
                }
                out.push_str(&format!("options = {{ {} }}\n", settings.join(", ")));
            }
            if workspace.path != directory {
                out.push_str(&format!(
                    "dir = {}\n",
                    string(&workspace.path.to_string_lossy())
                ));
            }
            let scripts = scripts(workspace, service);
            if !scripts.is_empty() {
                out.push_str(&format!("setup = [{}]\n", list(&scripts)));
            }
            if let Some(domain) = workspace.ros_domain_id {
                out.push_str(&format!("environment = {{ ROS_DOMAIN_ID = {domain} }}\n"));
            }
            if service.use_root {
                out.push_str("user = \"root\"\ngroup = \"root\"\n");
            }
            if service.explicit_start {
                out.push_str("start = \"manual\"\n");
            }
            if service.explicit_stop {
                out.push_str("stop = \"manual\"\n");
            }
            if !service.enable {
                out.push_str("enable = false\n");
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::cli::ros::config::{Policy, Workspace};

    use super::*;

    /// The file of the LynxC workspace, as `ros2-systemd-manager` wrote it.
    const LYNXC: &str = r#"
systemd:
  unit_dir: /etc/systemd/system
  wanted_by: multi-user.target

runtime:
  user: ros
  group: ros
  home: /home/ros
  shell: /bin/bash
  restart: on-failure
  restart_sec: 3

workspaces:
  lynxc-ecat-controller:
    path: /home/ros/lynxc-ecat-controller
    setup_script: install/setup.bash
    ros_domain_id: 42
    services:
      - unit_name: ros2-foxglove-bridge.service
        description: ROS2 Foxglove Bridge
        explicit_stop: true
        launch_command: ros2 launch foxglove_bridge foxglove_bridge_launch.xml
        setup_script: /opt/ros/humble/setup.bash
      - unit_name: ros2-soem-bringup.service
        description: ROS2 Simple Open EtherCAT Master Bringup (https://github.com/AIMEtherCAT/EcatV2_Master)
        use_root: false
        service_options:
          - CapabilityBoundingSet=CAP_NET_RAW CAP_NET_ADMIN
          - AmbientCapabilities=CAP_NET_RAW CAP_NET_ADMIN
        launch_command: ros2 launch soem_bringup bringup.launch.py
  sim:
    path: /srv/sim
    services:
      - unit_name: sim-world
        launch_command: ros2 launch sim world.launch.py
        enable: false
        explicit_start: true
"#;

    #[test]
    fn the_file_of_the_old_tool_turns_into_rbm_toml() {
        let legacy: Legacy = serde_saphyr::from_str(LYNXC).unwrap();
        let content = to_toml(&legacy, Path::new("/home/ros/lynxc-ecat-controller")).unwrap();
        let workspace =
            Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), &content).unwrap();
        let units = workspace.units();

        assert_eq!(
            [
                "ros2-foxglove-bridge.service",
                "ros2-soem-bringup.service",
                "sim-world.service",
            ]
            .map(str::to_string)
            .to_vec(),
            units
                .iter()
                .map(|unit| unit.unit.clone())
                .collect::<Vec<_>>()
        );
        assert!(!content.contains("dir = \"/home/ros/lynxc-ecat-controller\""));
        assert!(content.contains("dir = \"/srv/sim\""));
        // The identity of the file, and what each service is told to source.
        assert_eq!("ros", units[0].user);
        assert_eq!(Some(PathBuf::from("/home/ros")), units[0].home);
        assert_eq!(
            vec![PathBuf::from("/opt/ros/humble/setup.bash")],
            units[0].setup
        );
        assert_eq!(
            vec![PathBuf::from(
                "/home/ros/lynxc-ecat-controller/install/setup.bash"
            )],
            units[1].setup
        );
        assert!(units[2].setup.is_empty());
        assert_eq!(
            vec![("ROS_DOMAIN_ID".to_string(), "42".to_string())],
            units[1].environment
        );
        assert!(units[2].environment.is_empty());
        // The guards, the options and the boot flag.
        assert_eq!(Policy::Manual, units[0].stop);
        assert_eq!(Policy::Manual, units[2].start);
        assert_eq!(Policy::Auto, units[1].start);
        assert!(!units[2].enable);
        // The lines of the old tool come back as the settings of `options`.
        let lines: Vec<String> = units[1]
            .options
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        assert_eq!(
            [
                "CapabilityBoundingSet=CAP_NET_RAW CAP_NET_ADMIN",
                "AmbientCapabilities=CAP_NET_RAW CAP_NET_ADMIN",
            ]
            .map(str::to_string)
            .to_vec(),
            lines
        );
        assert!(
            content.contains(
                "options = { CapabilityBoundingSet = \"CAP_NET_RAW CAP_NET_ADMIN\", AmbientCapabilities = \"CAP_NET_RAW CAP_NET_ADMIN\" }\n"
            ),
            "{content}"
        );
    }

    #[test]
    fn a_service_that_lists_one_setting_twice_is_refused_by_name() {
        let legacy: Legacy = serde_saphyr::from_str(
            r#"
runtime: {}
workspaces:
  ws:
    path: /ws
    services:
      - unit_name: talker.service
        launch_command: ros2 run demo talker
        service_options:
          - ExecStartPre=/bin/echo one
          - ExecStartPre=/bin/echo two
"#,
        )
        .unwrap();
        let error = to_toml(&legacy, Path::new("/ws")).expect_err("refused");
        assert!(
            error
                .message()
                .contains("talker.service lists `ExecStartPre` twice"),
            "{}",
            error.message()
        );
        assert!(
            error
                .help_text()
                .unwrap()
                .contains("a table holds each setting once"),
            "{:?}",
            error.help_text()
        );
    }

    #[test]
    fn a_file_that_is_not_ours_is_refused_by_name() {
        let root = tempfile::TempDir::new().unwrap();
        let path = root.path().join(LEGACY_FILE);
        std::fs::write(&path, "not: [a, list\n").unwrap();
        let error = read(&path).err().expect("not a config of the old tool");
        let message = error.message();
        assert!(
            message.contains("ros2_services.yaml could not be read"),
            "{message}"
        );
    }
}
