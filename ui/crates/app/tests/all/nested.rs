//! How many lists and quotes may lie in one another.

use waja_app::nested::shallow;

use crate::shell_random::Dice;

#[test]
fn what_is_not_deep_stays_as_it_is() {
    for text in [
        "",
        "a text",
        "- a\n  - b\n    - c\n  - d\n- e\n\n1. x\n   1. y\n",
        "> a\n> > b\n> - c\n>   - d\n",
        // nothing here lies in something else, however far it stands from the edge
        "```\nlong = a\n                                                      - b\n\t\t\t\t\t\t\t\t\t\t\t\t- c\n```\n",
        // a line across the text
        &"- ".repeat(50),
        &"* ".repeat(50),
        // as many as there are, side by side
        &"- a\n".repeat(100),
        &"> a\n".repeat(100),
        "-100 is no list, and 3.5 is none, nor is *this*",
    ] {
        assert_eq!(shallow(text, 4), text);
    }
}

#[test]
fn what_is_too_deep_is_text() {
    assert_eq!(shallow("- - - a", 2), "- - \\- a");
    assert_eq!(shallow("1. 2) 3. a", 2), "1. 2) 3\\. a");
    assert_eq!(shallow(">>> a", 2), ">>\\> a");
    assert_eq!(shallow("> - > a\nb", 2), "> - \\> a\nb");
    assert_eq!(
        shallow("- a\n  - b\n    - c\n- d\n  - e", 2),
        "- a\n  - b\n    \\- c\n- d\n  - e"
    );
    assert_eq!(shallow("> a\n> - b\n>   - c\n> - d", 2), "> a\n> - b\n>   \\- c\n> - d");
    assert_eq!(shallow("- a\n\t- b\n\t\t- c", 2), "- a\n\t- b\n\t\t\\- c");
    // a line that goes on without its marks closes nothing
    assert_eq!(
        shallow("- a\n  - b\ngoes on\n    - c", 2),
        "- a\n  - b\ngoes on\n    \\- c"
    );
}

/// Nothing is left out, and to do it twice changes nothing more.
#[test]
fn nothing_gets_lost() {
    let mut dice = Dice(11);
    let parts = [
        "- ",
        "+ ",
        "* ",
        "1. ",
        "22) ",
        ">",
        "> ",
        "  ",
        "\t",
        "\n",
        "\n",
        "a",
        "ไทย",
        "```",
        "\\",
        "---",
        "\r\n",
    ];
    for _ in 0..20_000 {
        let mut text = String::new();
        for _ in 0..dice.roll(40) {
            text.push_str(dice.pick(&parts).unwrap());
        }
        let less = shallow(&text, 3).into_owned();
        assert_eq!(shallow(&less, 3), less, "{text:?}");
        let mut kept = less.chars();
        assert!(text.chars().all(|c| kept.any(|kept| kept == c)), "{text:?}: {less:?}");
        assert!(less.len() <= text.len() + text.lines().count());
    }
}
