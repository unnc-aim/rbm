//! How well a candidate matches what was typed, for Tab completion.
//!
//! An exact prefix is what every shell does by itself. On top of that `rbm`
//! matches the rest of the name loosely, so that `rbm start bring<Tab>`
//! offers `ros2-soem-bringup` and `rbm start chassis<Tab>` completes
//! `ros2-infantry-chassis`: the services of a robot have long names, and
//! typing a distinctive part of one is faster than its beginning.

/// How good a match is; lower is better, and [`Match::None`] is not one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Match {
    /// The candidate is what was typed: a command given by a short form
    /// such as `ls`, which is also the beginning of nothing else.
    Exact,
    /// The candidate starts with what was typed.
    Prefix,
    /// What was typed follows a `-`, `_`, `.` or `/`, as in `bringup` after `soem-`.
    Word,
    /// What was typed appears in the candidate, in the middle of a word.
    Substring,
    /// The letters of what was typed appear in order, at word starts.
    Acronym,
    /// The letters of what was typed appear in order, anywhere.
    Letters,
    None,
}

fn is_separator(character: char) -> bool {
    matches!(character, '-' | '_' | '.' | '/' | ' ')
}

/// Judge `candidate` against `typed`. Matching ignores case.
pub fn score(candidate: &str, typed: &str) -> Match {
    if typed.is_empty() {
        return Match::Prefix;
    }
    let candidate = candidate.to_lowercase();
    let typed = typed.to_lowercase();
    if candidate == typed {
        return Match::Exact;
    }
    if candidate.starts_with(&typed) {
        return Match::Prefix;
    }
    // Single letters are left to the prefix: almost everything contains one.
    if typed.chars().count() < 2 {
        return Match::None;
    }
    if let Some(position) = candidate.find(&typed) {
        // Position 0 would have been a prefix, so a word start is after a separator.
        let at_word_start = candidate[..position]
            .chars()
            .next_back()
            .is_some_and(is_separator);
        return if at_word_start {
            Match::Word
        } else {
            Match::Substring
        };
    }
    let letters: Vec<char> = typed.chars().collect();
    let mut positions = Vec::with_capacity(letters.len());
    let mut rest = candidate.as_str();
    for letter in &letters {
        // A letter belongs at the start of a word, as the `s` of `sp` rather
        // than the one in `ros2`; anywhere after that will do otherwise.
        let at_word_start = rest.char_indices().find(|(offset, character)| {
            *character == *letter
                && rest[..*offset]
                    .chars()
                    .next_back()
                    .is_some_and(is_separator)
        });
        match at_word_start.or_else(|| rest.find(*letter).map(|offset| (offset, *letter))) {
            Some((offset, _)) => {
                positions.push(candidate.len() - rest.len() + offset);
                rest = &rest[offset + letter.len_utf8()..];
            }
            None => return Match::None,
        }
    }
    let starts = positions.iter().all(|&position| {
        position == 0
            || candidate[..position]
                .chars()
                .next_back()
                .is_some_and(is_separator)
    });
    if starts {
        Match::Acronym
    } else {
        Match::Letters
    }
}

/// Order candidates by how well they match `typed`, best first. Candidates
/// that do not match are left out. Candidates that match equally keep their
/// order, which is alphabetical when they come from `clap`.
///
/// Loose matches are only offered when nothing starts with what was typed:
/// with an exact match in sight, guesses would only be noise. One that is
/// exactly what was typed comes first, so that a menu starts on it.
pub fn ranked<I, T>(candidates: I, typed: &str) -> Vec<T>
where
    I: IntoIterator<Item = T>,
    T: AsRef<str>,
{
    let mut matches: Vec<(Match, T)> = candidates
        .into_iter()
        .filter_map(|candidate| {
            let matched = score(candidate.as_ref(), typed);
            (matched != Match::None).then_some((matched, candidate))
        })
        .collect();
    let in_sight = |matched: &Match| matches!(matched, Match::Exact | Match::Prefix);
    if typed.is_empty() || matches.iter().any(|(matched, _)| in_sight(matched)) {
        matches.retain(|(matched, _)| in_sight(matched));
    }
    matches.sort_by(|(left, _), (right, _)| left.cmp(right));
    matches
        .into_iter()
        .map(|(_, candidate)| candidate)
        .collect()
}

/// The candidate that looks most like a name that was not found, to suggest it.
pub fn closest<'a, I>(candidates: I, typed: &str) -> Option<&'a str>
where
    I: IntoIterator<Item = &'a str>,
{
    candidates
        .into_iter()
        .map(|candidate| (score(candidate, typed), candidate))
        .filter(|(matched, _)| *matched != Match::None)
        .min_by(|(left, a), (right, b)| left.cmp(right).then_with(|| a.cmp(b)))
        .map(|(_, candidate)| candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVICES: [&str; 4] = [
        "ros2-foxglove-bridge",
        "ros2-soem-bringup",
        "ros2-infantry-chassis",
        "ros2-sp-vision-autoaim",
    ];

    #[test]
    fn a_prefix_is_the_plain_match() {
        assert_eq!(Match::Prefix, score("ros2-infantry-chassis", ""));
        assert_eq!(Match::Prefix, score("ros2-infantry-chassis", "ros2-in"));
        assert_eq!(Match::Prefix, score("ros2-infantry-chassis", "ROS2"));
        assert_eq!(Match::Word, score("ros2-infantry-chassis", "chassis"));
    }

    #[test]
    fn a_part_of_the_name_matches_by_how_it_sits_in_the_name() {
        assert_eq!(Match::Word, score("ros2-soem-bringup", "bring"));
        assert_eq!(Match::Word, score("ros2-sp-vision-autoaim", "vision-a"));
        assert_eq!(Match::Substring, score("ros2-infantry-chassis", "fan"));
        // `s`, `v`, `a` are the starts of sp, vision and autoaim.
        assert_eq!(Match::Acronym, score("ros2-sp-vision-autoaim", "sva"));
        assert_eq!(Match::Letters, score("ros2-sp-vision-autoaim", "pvn"));
        // One letter is in almost every name; it is not allowed to guess.
        assert_eq!(Match::None, score("ros2-sp-vision-autoaim", "p"));
        assert_eq!(Match::None, score("ros2-sp-vision-autoaim", "xyz"));
        // In order only: `m` comes after `ai` in the name, so `main` is no match.
        assert_eq!(Match::None, score("ros2-sp-vision-autoaim", "main"));
    }

    fn names(typed: &str) -> Vec<&str> {
        ranked(SERVICES, typed)
    }

    #[test]
    fn exact_matches_win_and_guesses_only_show_when_there_are_none() {
        assert_eq!(SERVICES.to_vec(), names("ros2-"));
        assert_eq!(vec!["ros2-infantry-chassis"], names("ros2-in"));
        assert_eq!(vec!["ros2-infantry-chassis"], names("CHASSIS"));
    }

    #[test]
    fn a_part_of_a_name_is_offered_when_nothing_starts_with_it() {
        assert_eq!(vec!["ros2-soem-bringup"], names("bring"));
        assert_eq!(vec!["ros2-infantry-chassis"], names("fan"));
        assert_eq!(vec!["ros2-sp-vision-autoaim"], names("sva"));
        assert_eq!(vec!["ros2-sp-vision-autoaim"], names("pvn"));
        // Two word starts tie, and keep their alphabetical order.
        assert_eq!(
            vec!["ros2-foxglove-bridge", "ros2-soem-bringup"],
            names("bri")
        );
        // A word start beats letters scattered through the name.
        assert_eq!(
            vec!["ros2-sp-vision-autoaim", "ros2-foxglove-bridge"],
            names("vi")
        );
        assert_eq!(Vec::<&str>::new(), names("xyz"));
        assert_eq!(Vec::<&str>::new(), names("s"));
    }

    #[test]
    fn what_was_typed_in_full_comes_first_among_its_beginnings() {
        // `st` is a short form of its own, and the beginning of two names.
        let commands = ["start", "stop", "st", "set"];
        assert_eq!(Match::Exact, score("st", "st"));
        assert_eq!(vec!["st", "start", "stop"], ranked(commands, "st"));
        // A service named in full is the only one left, as the beginning of
        // nothing longer.
        assert_eq!(vec!["ros2-soem-bringup"], names("ros2-soem-bringup"));
    }

    #[test]
    fn the_closest_name_is_suggested_for_a_typo() {
        assert_eq!(
            Some("ros2-foxglove-bridge"),
            closest(SERVICES, "foxglove-brige")
        );
        assert_eq!(Some("ros2-soem-bringup"), closest(SERVICES, "soem"));
        assert_eq!(None, closest(SERVICES, "xyz"));
        assert_eq!(None, closest(Vec::new(), "anything"));
    }
}
