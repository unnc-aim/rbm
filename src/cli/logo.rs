//! The name of rbm as a picture over the main help page.
//!
//! The letters are those of the pixel font Rust (KohanTheBarbarian,
//! FontStruct, 2014) on the grid they were drawn on, 33 columns of 14
//! pixels. Two pixels of height make one terminal cell, so that a pixel stays
//! square where a cell is twice as tall as wide: the upper pixel alone is `▀`,
//! the lower alone `▄`, and both together `█`. The picture and the line under
//! it are in the color of the logo of rbm, as [`LOGO`] has it.

use super::style::LOGO;

/// The width of the picture, in terminal cells.
const WIDTH: usize = 33;

const PICTURE: [&str; 7] = [
    "██████████ ████████   ███████████",
    "███▀▀▀▀███ ███▀▀███   ███▀███▀███",
    "███    ███ ███▄▄███▄▄ ███ ███ ███",
    "███▄▄▄▄███ ██████████ ███ ███ ███",
    "██████████ ███    ███ ███     ███",
    "███ ███▄▄▄ ███▄▄▄▄███ ███     ███",
    "███ ██████ ██████████ ███     ███",
];

/// The picture, then `text` on a line of its own, centred under it with a
/// blank line between, both painted alike.
pub fn over(text: &str, color: clap::ColorChoice) -> String {
    // clap's template language cannot style a title of its own, so the picture
    // comes painted; clap drops the escapes when it colors nothing.
    let (paint, reset) = if color == clap::ColorChoice::Never {
        (String::new(), String::new())
    } else {
        (LOGO.render().to_string(), LOGO.render_reset().to_string())
    };
    let painted = |line: String| format!("{paint}{line}{reset}");
    let padding = " ".repeat(WIDTH.saturating_sub(text.chars().count()) / 2);
    PICTURE
        .iter()
        .map(|line| painted(line.to_string()))
        .chain([String::new(), painted(format!("{padding}{text}"))])
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_is_as_wide_as_it_says_with_the_line_under_it_centred() {
        let plain = over("Boot Manager for ROS projects", clap::ColorChoice::Never);
        let lines = plain.lines().collect::<Vec<_>>();
        assert_eq!(PICTURE.len() + 2, lines.len());
        assert!(
            lines[..PICTURE.len()]
                .iter()
                .all(|line| line.chars().count() == WIDTH)
        );
        assert_eq!("", lines[PICTURE.len()]);
        assert_eq!("  Boot Manager for ROS projects", lines[PICTURE.len() + 1]);
        assert!(!plain.contains('\u{1b}'), "plain: {plain:?}");
    }

    #[test]
    fn the_picture_and_its_line_are_painted_alike_when_color_is_on() {
        let painted = over("Boot Manager for ROS projects", clap::ColorChoice::Always);
        assert_eq!(
            PICTURE.len() + 1,
            painted.matches(LOGO.render().to_string().as_str()).count()
        );
        assert!(
            painted.ends_with("\u{1b}[38;2;211;69;22m  Boot Manager for ROS projects\u{1b}[0m"),
            "{painted:?}"
        );
    }
}
