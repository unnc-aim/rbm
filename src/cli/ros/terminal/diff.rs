//! A unified diff of two texts, as `difflib` writes it. A unit file edited by
//! hand is shown against the one rbm would write before it is replaced.

/// A unified diff of two texts, as the old tool showed them.
pub fn unified(before: &str, after: &str, before_label: &str, after_label: &str) -> String {
    let before: Vec<&str> = before.lines().collect();
    let after: Vec<&str> = after.lines().collect();
    let mut diff = format!("--- {before_label}\n+++ {after_label}\n");
    for hunk in hunks(&before, &after, 3) {
        diff.push_str(&format!(
            "@@ -{} +{} @@\n",
            difflib_range(hunk.before_start, hunk.before_len),
            difflib_range(hunk.after_start, hunk.after_len)
        ));
        for line in &hunk.lines {
            diff.push_str(line);
            diff.push('\n');
        }
    }
    diff
}

#[derive(Debug, PartialEq, Eq)]
struct Hunk {
    before_start: usize,
    before_len: usize,
    after_start: usize,
    after_len: usize,
    lines: Vec<String>,
}

/// The changed stretches of two line lists, with `context` unchanged lines
/// around each. The lines carry the marker of a unified diff.
fn hunks(before: &[&str], after: &[&str], context: usize) -> Vec<Hunk> {
    let steps = walk(&matching_lines(before, after), before.len(), after.len());
    let mut hunks = Vec::new();
    let mut index = 0;
    while index < steps.len() {
        if steps[index].0.is_some() && steps[index].1.is_some() {
            index += 1;
            continue;
        }
        // A change: collect it and everything up to `context` unchanged lines away.
        let start = index.saturating_sub(context);
        let mut end = index;
        let mut unchanged = 0;
        let mut following = index;
        while following < steps.len() {
            let changed = steps[following].0.is_none() || steps[following].1.is_none();
            if changed {
                end = following + 1;
                unchanged = 0;
            } else {
                unchanged += 1;
                if unchanged > context * 2 {
                    break;
                }
            }
            following += 1;
        }
        let end = (end + context).min(steps.len());
        let lines = steps[start..end]
            .iter()
            .map(
                |(before_line, after_line)| match (before_line, after_line) {
                    (Some(line), Some(_)) => format!(" {}", before[*line]),
                    (Some(line), None) => format!("-{}", before[*line]),
                    (None, Some(line)) => format!("+{}", after[*line]),
                    (None, None) => String::new(),
                },
            )
            .collect();
        hunks.push(Hunk {
            before_start: line_number(&steps, start, 0),
            before_len: steps[start..end]
                .iter()
                .filter(|(b, _)| b.is_some())
                .count(),
            after_start: line_number(&steps, start, 1),
            after_len: steps[start..end]
                .iter()
                .filter(|(_, a)| a.is_some())
                .count(),
            lines,
        });
        index = end;
    }
    hunks
}

/// The line number of the first step from `start` that has a line on that side.
fn line_number(steps: &[(Option<usize>, Option<usize>)], start: usize, side: usize) -> usize {
    (start..steps.len())
        .find_map(|index| match side {
            0 => steps[index].0,
            _ => steps[index].1,
        })
        .unwrap_or(0)
}

fn difflib_range(start: usize, length: usize) -> String {
    // The convention of diff and difflib: 1-based, a lone line without its
    // count, and an empty stretch numbered by the line before it.
    let beginning = if length == 0 { start } else { start + 1 };
    match length {
        1 => beginning.to_string(),
        _ => format!("{beginning},{length}"),
    }
}

/// Turn pairs of equal lines into the steps of a walk through both texts,
/// each a line of the old text, of the new text, or of both.
fn walk(
    matches: &[(usize, usize)],
    before_len: usize,
    after_len: usize,
) -> Vec<(Option<usize>, Option<usize>)> {
    let mut steps = Vec::new();
    let (mut before, mut after) = (0, 0);
    for &(matched_before, matched_after) in matches {
        while before < matched_before {
            steps.push((Some(before), None));
            before += 1;
        }
        while after < matched_after {
            steps.push((None, Some(after)));
            after += 1;
        }
        steps.push((Some(before), Some(after)));
        before += 1;
        after += 1;
    }
    while before < before_len {
        steps.push((Some(before), None));
        before += 1;
    }
    while after < after_len {
        steps.push((None, Some(after)));
        after += 1;
    }
    steps
}

/// The longest common subsequence of two line lists, as index pairs.
fn matching_lines(before: &[&str], after: &[&str]) -> Vec<(usize, usize)> {
    // Unit files are short; anything unusually long is shown as replaced whole.
    if before.len().saturating_mul(after.len()) > 4_000_000 {
        return Vec::new();
    }
    let rows = before.len() + 1;
    let columns = after.len() + 1;
    let mut lengths = vec![0usize; rows * columns];
    for i in (0..before.len()).rev() {
        for j in (0..after.len()).rev() {
            lengths[i * columns + j] = if before[i] == after[j] {
                lengths[(i + 1) * columns + j + 1] + 1
            } else {
                lengths[(i + 1) * columns + j].max(lengths[i * columns + j + 1])
            };
        }
    }
    let mut matches = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < before.len() && j < after.len() {
        if before[i] == after[j] {
            matches.push((i, j));
            i += 1;
            j += 1;
        } else if lengths[(i + 1) * columns + j] >= lengths[i * columns + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff(before: &str, after: &str) -> String {
        unified(before, after, "Tracked (a.service)", "Systemd (a.service)")
    }

    #[test]
    fn a_changed_line_is_shown_as_removed_and_added() {
        let before = "[Unit]\nDescription=demo\nAfter=network-online.target\nRestart=on-failure\n";
        let after = "[Unit]\nDescription=demo\nAfter=network-online.target\nRestart=always\n";
        assert_eq!(
            "--- Tracked (a.service)\n\
             +++ Systemd (a.service)\n\
             @@ -1,4 +1,4 @@\n \
             [Unit]\n \
             Description=demo\n \
             After=network-online.target\n\
             -Restart=on-failure\n\
             +Restart=always\n",
            diff(before, after)
        );
        assert_eq!(
            "--- Tracked (a.service)\n+++ Systemd (a.service)\n",
            diff(before, before)
        );
    }

    #[test]
    fn distant_changes_form_separate_hunks_with_three_lines_of_context() {
        let before = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n";
        let after = "a\nb\nX\nd\ne\nf\ng\nh\ni\nj\nY\nl\n";
        let hunks_only = unified(before, after, "old", "new")
            .lines()
            .skip(2)
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            "@@ -1,6 +1,6 @@\n a\n b\n-c\n+X\n d\n e\n f\n@@ -8,5 +8,5 @@\n h\n i\n j\n-k\n+Y\n l",
            hunks_only
        );
    }

    #[test]
    fn changes_at_the_end_are_numbered_like_difflib_does() {
        // A change at the end still shows the three lines before it, and an
        // empty file numbers its missing line zero.
        assert_eq!(
            "--- old\n+++ new\n@@ -1,2 +1,3 @@\n a\n b\n+c\n",
            unified("a\nb\n", "a\nb\nc\n", "old", "new")
        );
        assert_eq!(
            "--- old\n+++ new\n@@ -1,3 +1,2 @@\n a\n b\n-c\n",
            unified("a\nb\nc\n", "a\nb\n", "old", "new")
        );
        assert_eq!(
            "--- old\n+++ new\n@@ -0,0 +1,2 @@\n+a\n+b\n",
            unified("", "a\nb\n", "old", "new")
        );
    }
}
