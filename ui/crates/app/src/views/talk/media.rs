// Attachment paths come from Compose. For generated files only accept links
// resolved by the desktop host within this chat's project.
use super::*;

use crate::views::image_preview::picture;

pub(super) fn tile(
    image: rune::Image,
    path: String,
    root: Option<String>,
    pictures: std::rc::Rc<[String]>,
    size: (f32, f32),
    fit: rune::SurfaceFit,
) -> El {
    let label = parts::honest(path.rsplit('/').next().unwrap_or(&path));
    el().w(size.0)
        .h(size.1)
        .max_w_full()
        .radius(9.)
        .pixels_fit(image.pixels(), fit)
        .role("button")
        .focusable(true)
        .label(label.clone())
        .help(label)
        .on_press(move |s: &mut Screen| s.show_image(&path, root.as_deref(), pictures.clone()))
}

pub(super) fn attachments<'a>(s: &Screen, on: &Ground, says: &'a str, paths: &[String]) -> (&'a str, Option<El>) {
    let Some(host) = &s.host else { return (says, None) };
    let pictures = crate::views::image_preview::pictures(paths);
    let mut text = says;
    let mut rows = Vec::new();
    for path in paths.iter().rev() {
        let Some(rest) = text.strip_suffix(&format!("📎 {}", path.rsplit('/').next().unwrap_or(path))) else {
            break;
        };
        text = rest.strip_suffix('\n').unwrap_or(rest);
        if picture(path)
            && let Some(image) = host.thumbnail(path, None)
        {
            rows.push(tile(
                image,
                path.clone(),
                None,
                pictures.clone(),
                (80., 80.),
                rune::SurfaceFit::Fill,
            ));
        } else {
            rows.push(
                small(parts::honest(path.rsplit('/').next().unwrap_or(path)), on.mute)
                    .max_w(160.)
                    .truncate_middle(),
            );
        }
    }
    if rows.is_empty() {
        return (says, None);
    }
    let strip = row().gap(7.).items_center().children(rows.into_iter().rev());
    (text, Some(row().max_w_full().scroll_x().child(strip)))
}

fn target(raw: &str) -> Option<String> {
    let path = raw.trim().trim_start_matches('<').trim_end_matches('>');
    let path = if path.starts_with("file:///") {
        &path["file://".len()..]
    } else {
        path
    };
    if path.is_empty() || path.contains([':', '\\', '?', '#']) || path.chars().any(char::is_control) {
        return None;
    }
    Some(path.replace("%20", " "))
}

fn document(path: &str) -> Option<&'static str> {
    Some(match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "pptx" => "PowerPoint",
        "docx" => "Word",
        "xlsx" => "Excel",
        "pdf" => "PDF",
        "csv" => "CSV",
        "txt" => "Text",
        "md" => "Markdown",
        _ => return None,
    })
}
#[derive(Default)]
pub(super) struct Assets {
    pub pictures: Vec<(String, rune::Image)>,
    pub cards: Vec<El>,
}

// Restrict file cards to explicit Markdown links. Examples inside code
// blocks should not trigger project lookups.
fn links(says: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut fenced = false;
    says.lines().flat_map(move |line| {
        let fence = line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~");
        if fence {
            fenced = !fenced;
        }
        let source = if fence || fenced { "" } else { line };
        source.split('`').step_by(2).flat_map(|text| {
            text.match_indices("](").filter_map(move |(i, _)| {
                let (prefix, label) = text[..i].rsplit_once('[')?;
                if label.contains(']') {
                    return None;
                }
                let (raw, _) = text[i + 2..].split_once(')')?;
                (raw.len() <= 2000).then_some((raw, prefix.ends_with('!')))
            })
        })
    })
}

pub(super) fn assets(s: &Screen, on: &Ground, root: &str, says: &str) -> Assets {
    let mut assets = Assets::default();
    let Some(host) = &s.host else {
        return assets;
    };
    let mut seen = std::collections::BTreeSet::new();
    for (raw, is_image) in links(says).take(64) {
        if !seen.insert(raw) {
            continue;
        }
        if is_image && (raw.starts_with("https://") || raw.starts_with("http://")) && link::opens(raw) {
            let address = raw.to_owned();
            assets.cards.push(
                parts::button(
                    on,
                    Kind::Plain,
                    if on.lang.english() {
                        "Open web image"
                    } else {
                        "เปิดรูปจากเว็บ"
                    },
                )
                .icon(&icons::PHOTO)
                .small()
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.open_link(&address, tx))
                .build()
                .help(link::tip(raw)),
            );
            continue;
        }
        let Some(path) = target(raw) else {
            continue;
        };
        if picture(&path)
            && let Some(image) = host.thumbnail(&path, Some(root))
        {
            assets.pictures.push((path, image));
        } else if let Some(kind) = document(&path)
            && host.document(&path, root)
        {
            let name = parts::honest(path.rsplit('/').next().unwrap_or(&path));
            let folder = root.to_string();
            assets.cards.push(
                row()
                    .w_full()
                    .min_h(64.)
                    .gap(12.)
                    .padding(10.)
                    .items_center()
                    .border(1., on.line)
                    .radius(10.)
                    .child(parts::icon(&icons::ATTACH, on.ink))
                    .child(
                        col()
                            .w(0.)
                            .grow(1.)
                            .gap(3.)
                            .child(strong(name, on.ink).truncate_middle().help(parts::honest(&path)))
                            .child(small(kind, on.mute)),
                    )
                    .child(
                        parts::button(on, Kind::Plain, if on.lang.english() { "Open" } else { "เปิด" })
                            .small()
                            .on_press(move |s: &mut Screen| {
                                if let Some(host) = &s.host {
                                    host.preview_file(&path, Some(&folder));
                                }
                            })
                            .build(),
                    ),
            );
        }
    }
    assets
}
pub(super) fn gallery(s: &Screen, on: &Ground, chat: &Chat, number: u64, assets: &Assets) -> Option<El> {
    let n = assets.pictures.len();
    if n < 2 {
        return None;
    }
    let id = (chat.slot, number);
    let expanded = !s.open_steps.contains(&id);
    let title = if on.lang.english() {
        format!("Viewed {n} images")
    } else {
        format!("ดูรูปภาพ {n} รูป")
    };
    let toggle = row()
        .gap(7.)
        .items_center()
        .role("button")
        .focusable(true)
        .expanded(expanded)
        .child(parts::icon(&icons::PHOTO, on.mute))
        .child(small(title, on.mute))
        .child(parts::icon(
            if expanded { &icons::UNFOLDED } else { &icons::FOLD },
            on.mute,
        ))
        .on_press(move |s: &mut Screen| {
            if !s.open_steps.remove(&id) {
                s.open_steps.insert(id);
            }
        });
    Some(col().w_full().gap(10.).child(toggle).children(expanded.then(|| {
        let pictures: std::rc::Rc<[String]> = assets.pictures.iter().map(|(path, _)| path.clone()).collect();
        row()
            .w_full()
            .scroll_x()
            .child(row().gap(6.).children(assets.pictures.iter().map(|(path, image)| {
                tile(
                    image.clone(),
                    path.clone(),
                    Some(chat.cwd.clone()),
                    pictures.clone(),
                    (118., 82.),
                    rune::SurfaceFit::Fill,
                )
            })))
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_skip_examples_and_keep_image_role() {
        let text = "`![x](a.png)` [doc](notes.pdf) ![y](b.png)\n```md\n![z](c.png)\n```";
        assert_eq!(links(text).collect::<Vec<_>>(), [("notes.pdf", false), ("b.png", true)]);
    }
    #[test]
    fn explicit_local_media_links() {
        assert_eq!(
            target("file:///project/my%20image.PNG").as_deref(),
            Some("/project/my image.PNG")
        );
        assert!(picture("demo.WEBP"));
        assert!(target("https://example.org/a.png").is_none());
        assert!(target("javascript:open('a.png')").is_none());
        assert_eq!(document("slides.PPTX"), Some("PowerPoint"));
        assert_eq!(document("run.command"), None);
    }
}
