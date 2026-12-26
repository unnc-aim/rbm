//! The name of rbm as a picture over the main help page.
//!
//! The letters are those of the pixel font Rust (KohanTheBarbarian,
//! FontStruct, 2014) on the grid they were drawn on, 33 columns of 14
//! pixels. Two pixels of height make one terminal cell, so that a pixel stays
//! square where a cell is twice as tall as wide: the upper pixel alone is `▀`,
//! the lower alone `▄`, and both together `█`.

use super::style::HEADER;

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

/// The picture, then `text` on a line of its own, centred under it.
pub fn over(text: &str, color: clap::ColorChoice) -> String {
    // clap's template language cannot style a title of its own, so the picture
    // comes painted; clap drops the escapes when it colors nothing.
    let (paint, reset) = if color == clap::ColorChoice::Never {
        (String::new(), String::new())
    } else {
        (
            HEADER.render().to_string(),
            HEADER.render_reset().to_string(),
        )
    };
    let padding = " ".repeat(WIDTH.saturating_sub(text.chars().count()) / 2);
    PICTURE
        .iter()
        .map(|line| format!("{paint}{line}{reset}"))
        .chain([format!("{padding}{text}")])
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
        assert_eq!(PICTURE.len() + 1, lines.len());
        assert!(
            lines[..PICTURE.len()]
                .iter()
                .all(|line| line.chars().count() == WIDTH)
        );
        assert_eq!("  Boot Manager for ROS projects", lines[PICTURE.len()]);
        assert!(!plain.contains('\u{1b}'), "plain: {plain:?}");
    }

    #[test]
    fn the_picture_is_painted_when_color_is_on() {
        let painted = over("Boot Manager for ROS projects", clap::ColorChoice::Always);
        assert_eq!(
            PICTURE.len(),
            painted
                .matches(HEADER.render().to_string().as_str())
                .count()
        );
        assert!(
            painted.ends_with("\u{1b}[0m\n  Boot Manager for ROS projects"),
            "{painted:?}"
        );
    }
}
