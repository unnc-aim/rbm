use super::*;

fn set(text: &str, assignments: &[(&str, &str)], syntax: Syntax) -> (String, Vec<Change>) {
    let assignments: Vec<(String, String)> = assignments
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    updated(text, &assignments, syntax)
}

#[test]
fn an_assignment_elsewhere_in_the_file_is_changed_where_it_is() {
    let (text, changes) = set(
        "# ros\nexport ROS_DOMAIN_ID=0\nexport PATH=$PATH:/opt/ros/jazzy/bin\nROS_LOCALHOST_ONLY=0 # keep it local\n",
        &[("ROS_DOMAIN_ID", "42")],
        Syntax::Shell,
    );
    assert_eq!(
        "# ros\nexport ROS_DOMAIN_ID=42\nexport PATH=$PATH:/opt/ros/jazzy/bin\nROS_LOCALHOST_ONLY=0 # keep it local\n",
        text
    );
    assert_eq!(
        vec![Change {
            added: false,
            line: "export ROS_DOMAIN_ID=42".to_string()
        }],
        changes
    );
}

#[test]
fn what_the_file_lacks_goes_into_a_block_at_its_end_and_stays_there() {
    let (text, changes) = set(
        "# my rc\nexport EDITOR=vim\n",
        &[
            ("ROS_DOMAIN_ID", "42"),
            ("RMW_IMPLEMENTATION", "rmw_cyclonedds_cpp"),
        ],
        Syntax::Shell,
    );
    assert_eq!(
        format!(
            "# my rc\nexport EDITOR=vim\n\n{BEGIN}\nexport ROS_DOMAIN_ID=42\nexport RMW_IMPLEMENTATION=rmw_cyclonedds_cpp\n{END}\n"
        ),
        text
    );
    assert_eq!(2, changes.iter().filter(|change| change.added).count());

    // Running it again changes nothing.
    let (again, changes) = set(
        &text,
        &[
            ("ROS_DOMAIN_ID", "42"),
            ("RMW_IMPLEMENTATION", "rmw_cyclonedds_cpp"),
        ],
        Syntax::Shell,
    );
    assert_eq!(text, again);
    assert!(changes.is_empty());

    // Another variable joins the block, and the block gives up a variable
    // that the file now assigns elsewhere.
    let (text, _) = set(&text, &[("ROS_LOCALHOST_ONLY", "1")], Syntax::Shell);
    assert_eq!(
        format!(
            "# my rc\nexport EDITOR=vim\n\n{BEGIN}\nexport ROS_DOMAIN_ID=42\nexport RMW_IMPLEMENTATION=rmw_cyclonedds_cpp\nexport ROS_LOCALHOST_ONLY=1\n{END}\n"
        ),
        text
    );
    let (text, _) = set(
        &text,
        &[
            ("ROS_DOMAIN_ID", "42"),
            ("RMW_IMPLEMENTATION", "rmw_fastrtps_cpp"),
            ("ROS_LOCALHOST_ONLY", "1"),
        ],
        Syntax::Shell,
    );
    assert_eq!(
        format!(
            "# my rc\nexport EDITOR=vim\n\n{BEGIN}\nexport ROS_DOMAIN_ID=42\nexport RMW_IMPLEMENTATION=rmw_fastrtps_cpp\nexport ROS_LOCALHOST_ONLY=1\n{END}\n"
        ),
        text
    );
}

#[test]
fn an_empty_file_gets_the_block_and_nothing_else() {
    let (text, _) = set("", &[("ROS_DOMAIN_ID", "42")], Syntax::Shell);
    assert_eq!(format!("{BEGIN}\nexport ROS_DOMAIN_ID=42\n{END}\n"), text);
}

#[test]
fn a_variable_the_file_assigns_outside_the_block_leaves_it() {
    let text = format!(
        "export ROS_DOMAIN_ID=7\n\n{BEGIN}\nexport ROS_DOMAIN_ID=0\nexport ROS_LOCALHOST_ONLY=1\n{END}\n"
    );
    let (text, _) = set(&text, &[("ROS_DOMAIN_ID", "7")], Syntax::Shell);
    assert_eq!(
        format!("export ROS_DOMAIN_ID=7\n\n{BEGIN}\nexport ROS_LOCALHOST_ONLY=1\n{END}\n"),
        text
    );
}

#[test]
fn environment_and_fish_files_spell_it_their_way() {
    let (text, _) = set(
        "PATH=/usr/bin\n",
        &[("ROS_DOMAIN_ID", "42")],
        Syntax::Environment,
    );
    assert_eq!(
        format!("PATH=/usr/bin\n\n{BEGIN}\nROS_DOMAIN_ID=42\n{END}\n"),
        text
    );
    let (text, _) = set(
        "",
        &[("RMW_IMPLEMENTATION", "rmw_fastrtps_cpp")],
        Syntax::Fish,
    );
    assert_eq!(
        format!("{BEGIN}\nset -gx RMW_IMPLEMENTATION rmw_fastrtps_cpp\n{END}\n"),
        text
    );
    // Existing lines in either spelling are found.
    let (text, _) = set(
        "ROS_DOMAIN_ID = 0\n",
        &[("ROS_DOMAIN_ID", "1")],
        Syntax::Environment,
    );
    assert!(text.starts_with("ROS_DOMAIN_ID=1\n"), "{text}");
    let (text, _) = set(
        "set -gx ROS_DOMAIN_ID 0\nset -U something\n",
        &[("ROS_DOMAIN_ID", "1")],
        Syntax::Fish,
    );
    assert_eq!("set -gx ROS_DOMAIN_ID 1\nset -U something\n", text);
    assert_eq!(
        Some("A_B"),
        Syntax::Environment.variable("  export A_B=\"x\" # c")
    );
    assert_eq!(None, Syntax::Shell.variable("# export A_B=x"));
    assert_eq!(None, Syntax::Shell.variable("export A-B=x"));
}

fn value(result: CliResult<String>) -> Option<String> {
    result.ok()
}

#[test]
fn values_are_checked_before_anything_is_written() {
    assert_eq!(Some("42".to_string()), value(domain_id("42")));
    assert_eq!(None, value(domain_id("300")));
    assert_eq!(None, value(domain_id("x")));
    assert_eq!(
        Some("rmw_fastrtps_cpp".to_string()),
        value(resolve_rmw("fastrtps"))
    );
    assert_eq!(
        Some("rmw_cyclonedds_cpp".to_string()),
        value(resolve_rmw("cyclonedds"))
    );
    assert_eq!(
        Some("rmw_zenoh_cpp".to_string()),
        value(resolve_rmw("rmw_zenoh_cpp"))
    );
    assert_eq!(None, value(resolve_rmw("zenoh")));
    assert_eq!(Some("1".to_string()), value(localhost_only("1")));
    assert_eq!(None, value(localhost_only("yes")));
}
