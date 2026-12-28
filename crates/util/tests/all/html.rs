use waja_util::html;

fn text(page: &str) -> String {
    html::text(page, usize::MAX, |to| {
        let to = to.strip_prefix('/')?;
        Some(format!("https://a.test/{to}"))
    })
}

#[test]
fn a_page_reads_as_its_words_with_the_links_beside_them() {
    let page = r#"<!DOCTYPE html><html><head><title>Rust &amp; Blog</title>
        <style>p { color: red }</style><script>if (1 < 2) { "</p>" }</script></head>
        <body><h1>News</h1><p>All   the
        <b>releases</b>:</p><ul><li><a href="/1.101.0/" class='x>y'>Announcing 1.101.0</a></li>
        <li><a href="/old">Older <i>ones</i></a>, too</li></ul><!-- <p>not this</p> --></body></html>"#;
    assert_eq!(
        text(page),
        "Rust & Blog\n\n# News\n\nAll the releases:\n\n- [Announcing 1.101.0](https://a.test/1.101.0/)\n- [Older ones](https://a.test/old), too"
    );
}

#[test]
fn code_keeps_its_lines_and_a_table_its_cells() {
    let page = "<p>Use <code>cargo  add</code>:</p><pre><code>fn main() {\n    a &lt; b;\n}\n</code></pre>\
        <table><tr><th>Name</th><th>Date</th></tr><tr><td>1.101</td><td>Dec 24</td></tr></table>";
    assert_eq!(
        text(page),
        "Use `cargo add`:\n\n```\nfn main() {\n    a < b;\n}\n```\n\nName | Date\n1.101 | Dec 24"
    );
}

#[test]
fn what_is_not_to_be_read_is_left_out() {
    for quiet in [
        "<script>a</script>",
        "<STYLE>a</STYLE>",
        "<svg><title>a</title><svg>b</svg><path d='M0'/></svg>",
        "<noscript>a</noscript>",
        "<template><p>a</p></template>",
        "<iframe src='/a'>a</iframe>",
        "<!-- a > b -->",
        "<?xml version='1.0'?>",
        "<a href='/a'><img src='/b.png'></a>",
    ] {
        assert_eq!(text(&format!("<p>one {quiet}two</p>")), "one two", "{quiet}");
    }
    let nowhere = "<a href='#top'>up</a> <a href='javascript:go()'>go</a> <a>none</a>";
    assert_eq!(text(nowhere), "up go none");
}

#[test]
fn signs_are_written_out() {
    let page = "&lt;b&gt; &quot;x&quot; &#39;y&#x27; a&nbsp;b &copy; &mdash; &#3585; &unknown; AT&T &#0; &#xD800; R&D;";
    assert_eq!(
        text(page),
        "<b> \"x\" 'y' a b © — ก &unknown; AT&T \u{fffd} \u{fffd} R&D;"
    );
}

#[test]
fn a_broken_page_still_gives_what_it_has() {
    for (page, wanted) in [
        ("a < b and c > d", "a < b and c > d"),
        ("one<p>two", "one\n\ntwo"),
        ("one <a href='/x'>two", "one [two](https://a.test/x)"),
        (
            "one <a href='/x'>two <a href='/y'>three</a>",
            "one [two](https://a.test/x) [three](https://a.test/y)",
        ),
        ("one <a href='/x", "one"),
        ("one <!-- two", "one"),
        ("one <script>two", "one"),
        ("one</p></div></a></pre> two", "one\n\ntwo"),
        ("ไทย<br>ภาษา <", "ไทย\nภาษา <"),
        ("", ""),
    ] {
        assert_eq!(text(page), wanted, "{page}");
    }
}

/// A page is written by anybody. None of these may take longer than its length.
#[test]
fn a_page_made_to_be_slow_is_not() {
    let started = std::time::Instant::now();
    for piece in [
        "<",
        "<a ",
        "<!--",
        "<svg>",
        "<a href='/x'>a",
        "&",
        "<li><ul>",
        "<script>",
        "</",
        "<a href='",
    ] {
        text(&piece.repeat(400_000 / piece.len()));
    }
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

/// A link is short in the page and may be long in the text, so the text can grow far beyond its page.
#[test]
fn a_page_gives_no_more_than_is_asked_for() {
    let page = "<a href=x>a</a> ".repeat(50_000);
    let long = |size: usize| move |_: &str| Some(format!("https://a.test/{}", "b".repeat(size)));
    let cut = html::text(&page, 10_000, long(1500));
    assert!(cut.len() > 10_000 && cut.len() < 12_000, "{}", cut.len());
    assert!(cut.starts_with("[a](https://a.test/bbb"));
    let bare = html::text(&page, usize::MAX, long(3000));
    assert!(
        bare.starts_with("a a a") && bare.len() < 100_000,
        "no link that nobody can use"
    );
    assert!(html::text(&"word ".repeat(9_000), 10_000, |_| None).len() > 10_000);
}
