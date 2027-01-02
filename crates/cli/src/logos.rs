//! Provider logos for the dashboard: each provider's own from its folder in providers/ (coming providers' marks from
//! Simple Icons, CC0), shown on a soft tile in the provider's colour; Azure drawn as a plain tile.

/// Each provider's 24×24 path and its brand colour.
const MARKS: &[(&str, &str, &str)] = &[
    // Your own computer: a screen on a stand.
    ("machine", "M3 3.5h18A1.5 1.5 0 0 1 22.5 5v11a1.5 1.5 0 0 1-1.5 1.5h-7.25v2h3.25V21.5H8V19.5h3.25v-2H3A1.5 1.5 0 0 1 1.5 16V5A1.5 1.5 0 0 1 3 3.5Zm1 2.5v9h16V6Z", "#000000"),
    // Tailscale, which people of a team can sign in with: nine dots, four of them full.
    ("tailscale", concat!("M0 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0ZM9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0ZM18 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0ZM9 21a3 3 0 1 0 6 0a3 3 0 1 0-6 0Z",
        "M0 3a3 3 0 1 0 6 0a3 3 0 1 0-6 0ZM.9 3a2.1 2.1 0 1 1 4.2 0a2.1 2.1 0 1 1-4.2 0ZM9 3a3 3 0 1 0 6 0a3 3 0 1 0-6 0ZM9.9 3a2.1 2.1 0 1 1 4.2 0a2.1 2.1 0 1 1-4.2 0ZM18 3a3 3 0 1 0 6 0a3 3 0 1 0-6 0ZM18.9 3a2.1 2.1 0 1 1 4.2 0a2.1 2.1 0 1 1-4.2 0Z",
        "M0 21a3 3 0 1 0 6 0a3 3 0 1 0-6 0ZM.9 21a2.1 2.1 0 1 1 4.2 0a2.1 2.1 0 1 1-4.2 0ZM18 21a3 3 0 1 0 6 0a3 3 0 1 0-6 0ZM18.9 21a2.1 2.1 0 1 1 4.2 0a2.1 2.1 0 1 1-4.2 0Z"), "#000000"),
];

/// A provider's path and colour: its folder's logo's mark (`class="mark"`), else one drawn here (none for others).
fn mark(provider: &str) -> Option<(&'static str, &'static str)> {
    own_mark(provider).or_else(|| MARKS.iter().find(|(p, ..)| *p == provider).map(|(_, path, color)| (*path, *color)))
}

/// The mark in a provider's own SVG logo, with its colour: the path with `class="mark"`.
fn own_mark(provider: &str) -> Option<(&'static str, &'static str)> {
    mark_in(std::str::from_utf8(any_logo(provider)?.1).ok()?)
}

/// The path with `class="mark"` in an SVG, and its colour: its `d` and `fill`, both said.
fn mark_in(svg: &str) -> Option<(&str, &str)> {
    let at = svg.find(r#"<path class="mark""#)?;
    let attr = |name: &str| { let rest = &svg[at..]; let from = rest.find(&format!(r#" {name}=""#))? + name.len() + 3; rest[from..].split('"').next() };
    Some((attr("d")?, attr("fill")?))
}

/// A provider's own logo from its folder (`providers/<id>/logo.svg` or `.png`, as its site serves it): a whole tile,
/// shown as an image so that its styles and ids stay its own. A coming provider's SVG is a mark alone (drawn on a
/// tile here), its PNG a whole tile.
fn own_logo(provider: &str) -> Option<(&'static str, &'static [u8])> { superci_core::catalog::provider(provider).and_then(|p| p.logo) }
fn any_logo(provider: &str) -> Option<(&'static str, &'static [u8])> { superci_core::catalog::logo(provider) }

/// A runner's word as the provider whose logo it shows: AWS's on-demand row as AWS, Modal Functions as Modal, a provider's sandboxes as it, your own
/// computers as a computer.
fn same_logo(provider: &str) -> &str {
    match provider { "computers" => "machine", "aws-on-demand" => "aws", "modal-functions" => "modal", p => p.strip_suffix("-sandboxes").unwrap_or(p) }
}

/// Logos drawn dark on nothing (black, or a deep purple): on a white tile, as on the site, so they are seen on dark.
const ON_WHITE: &[&str] = &["bitrise", "depot", "freestyle", "rwx", "scaleway"];

/// A provider's logo on a rounded tile (`size` in px).
pub fn logo(provider: &str, size: u32) -> String {
    use base64::Engine;
    let provider = same_logo(provider);
    let inner = size * 58 / 100;
    if let Some((kind, bytes)) = any_logo(provider).filter(|_| ON_WHITE.contains(&provider)) {
        let mark = size * 70 / 100;
        return format!(r#"<span class="logo" data-p="{provider}" style="width:{size}px;height:{size}px;background:#fff"><img src="data:{kind};base64,{}" width="{mark}" height="{mark}" alt=""></span>"#, base64::engine::general_purpose::STANDARD.encode(bytes))
    }
    if let Some((kind, bytes)) = own_logo(provider) {
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        // (One with its own colours for dark comes as two images, the page choosing by the system's theme: an image's
        // own `prefers-color-scheme` follows the page in some browsers and not in others, as GitHub's black mark on dark.)
        let dark = match dark_of(bytes) { Some(d) => format!(r#"<source srcset="data:{kind};base64,{}" media="(prefers-color-scheme: dark)">"#, b64(d.as_bytes())), None => String::new() };
        return format!(r#"<span class="logo" data-p="{provider}" style="width:{size}px;height:{size}px;overflow:hidden"><picture>{dark}<img src="data:{kind};base64,{}" width="{size}" height="{size}" alt=""></picture></span>"#, b64(bytes))
    }
    match provider {
        // (A server of one's own is nobody's: its icon, as on the control plane's page.)
        "server" => format!(r#"<span class="logo own-server" data-p="server" style="width:{size}px;height:{size}px">{}</span>"#, superci_core::icons::icon("HardDrives", false)),
        "azure" => format!(r##"<span class="logo" data-p="{provider}" style="width:{size}px;height:{size}px;background:#0078D4"><svg width="{inner}" height="{inner}" viewBox="0 0 24 24"><path d="M9.6 3h5.1L9.4 18.8 4 18.9 9.6 3Zm6 4.4 4.4 12.1H8.9l6.2-1.5-2.9-3.4 3.4-7.2Z" fill="#fff"/></svg></span>"##),
        p => match mark(p) {
            Some((path, color)) => {
                // Black marks follow the theme's ink, so they stay visible on dark.
                let fill = if ["#000000", "#181717", "#0B0D0E"].contains(&color) { "var(--ink)" } else { color };
                format!(r##"<span class="logo" data-p="{provider}" style="width:{size}px;height:{size}px;background:color-mix(in srgb,{fill} 12%,var(--card))"><svg width="{inner}" height="{inner}" viewBox="0 0 24 24"><path d="{path}" fill="{fill}"/></svg></span>"##)
            }
            None => match any_logo(p) {
                Some((kind, bytes)) => format!(r#"<span class="logo" data-p="{provider}" style="width:{size}px;height:{size}px;overflow:hidden"><img src="data:{kind};base64,{}" width="{size}" height="{size}" alt=""></span>"#, base64::engine::general_purpose::STANDARD.encode(bytes)),
                None => format!(r#"<span class="logo" data-p="{provider}" style="width:{size}px;height:{size}px;background:var(--card-2)"></span>"#),
            },
        },
    }
}

/// An SVG logo with its colours for dark always on (its `@media (prefers-color-scheme:dark){…}` rules taken out of
/// the media query, after the rest), or none where it has none.
fn dark_of(bytes: &[u8]) -> Option<String> {
    const DARK: &str = "@media (prefers-color-scheme:dark){";
    let svg = std::str::from_utf8(bytes).ok()?;
    let at = svg.find(DARK)?;
    let rules = &svg[at + DARK.len()..];
    let end = rules.find("}}")? + 1;
    Some(format!("{}{}{}", &svg[..at], &rules[..end], &rules[end + 1..]))
}

/// A provider's mark alone, in its colour (black ones in the text colour), for inside a button.
pub fn bare(provider: &str, size: u32) -> String {
    let provider = same_logo(provider);
    let Some((path, color)) = mark(provider) else { return String::new() };
    let fill = if ["#000000", "#181717", "#0B0D0E"].contains(&color) { "currentColor" } else { color };
    format!(r##"<svg width="{size}" height="{size}" viewBox="0 0 24 24" aria-hidden="true"><path d="{path}" fill="{fill}"/></svg>"##)
}

/// Small line icons by name (24×24 paths).
const ICONS: &[(&str, &str)] = &[
    ("lock", "M6.5 10.5h11a1.5 1.5 0 0 1 1.5 1.5v7a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 5 19v-7a1.5 1.5 0 0 1 1.5-1.5Zm2-.5V7.5a3.5 3.5 0 0 1 7 0V10"),
    ("check", "m5 12.5 4.2 4.2L19 7"),
    ("plane", "M4 7.5h16M4 12h16M4 16.5h10M17.5 16.5h2.5"),
    ("runners", "M4.5 4.5h15a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1Zm0 9h15a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1ZM7 7.5h.01M7 16.5h.01"),
    ("jobs", "M9 6h11M9 12h11M9 18h11M4.5 6h.01M4.5 12h.01M4.5 18h.01"),
    ("play", "M8 5.5v13l10-6.5-10-6.5Z"),
    ("arrow", "M5 12h14m-5-5 5 5-5 5"),
];

/// One of them, stroked with the text colour (an empty one for a name not drawn here).
pub fn icon(name: &str) -> String {
    let d = ICONS.iter().find(|(n, _)| *n == name).map_or("", |(_, d)| *d);
    format!(r#"<svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><path d="{d}"/></svg>"#)
}

#[cfg(test)]
mod tests {
    /// A mark is its path's shape and colour, both said; a path with either missing, or none marked, is no mark.
    #[test]
    fn a_mark_is_its_paths_shape_and_colour() {
        assert_eq!(super::mark_in(r##"<svg><path class="mark" d="M0 0h1" fill="#fff"/></svg>"##), Some(("M0 0h1", "#fff")));
        assert_eq!([super::mark_in(r##"<path class="mark" fill="#fff"/>"##), super::mark_in(r#"<path class="mark" d="M0 0"/>"#), super::mark_in(r##"<path d="M0 0" fill="#fff"/>"##)], [None, None, None]);
    }

    use super::*;

    /// GitHub's logo, whose black mark turns white only by its own media query, comes with a copy that is white always,
    /// for the page to show on dark; one with no colours for dark, or not an SVG, or with its rule unclosed, has none.
    #[test]
    fn a_logo_with_its_own_colours_for_dark_comes_with_them_always_on() {
        let tile = logo("github", 20);
        assert!(tile.contains(r#"<source srcset="data:image/svg+xml;base64,"#) && tile.contains(r#"media="(prefers-color-scheme: dark)""#), "{tile}");
        let dark = dark_of(own_logo("github").unwrap().1).unwrap();
        assert!(!dark.contains("@media") && dark.contains(".mark{fill:#181717}") && dark.contains(".mark{fill:#f5f5f7}.tile{fill:#f5f5f7}</style>"), "{dark}");
        assert!(dark.find(".mark{fill:#181717}") < dark.find(".mark{fill:#f5f5f7}"));
        assert!(!logo("blacksmith", 20).contains("<source"));
        assert_eq!([dark_of(b"<svg></svg>"), dark_of(&[0xff, 0xfe]), dark_of(b"<style>@media (prefers-color-scheme:dark){.mark{fill:#fff}</style>")], [None, None, None]);
    }

    /// A logo drawn dark on nothing (Depot's black lines, not seen on a dark card) sits on a white tile, smaller than it;
    /// one with a tile of its own keeps it, whole.
    #[test]
    fn a_dark_logo_on_nothing_sits_on_a_white_tile() {
        for p in ON_WHITE { let l = logo(p, 20); assert!(l.contains("background:#fff") && l.contains(r#"width="14" height="14""#), "{p}: {l}") }
        assert!(!logo("blacksmith", 20).contains("background:#fff") && logo("blacksmith", 20).contains(r#"width="20" height="20""#));
    }

    /// Each provider drawn here has its mark on its tile and alone (black ones in the theme's ink), each icon its
    /// path; a provider or icon not drawn here gets an empty tile, nothing alone, and an empty icon.
    #[test]
    fn each_mark_and_icon_is_drawn_and_one_not_drawn_here_is_left_empty() {
        for (provider, path, color) in MARKS {
            let (tile, alone) = (logo(provider, 20), bare(provider, 16));
            assert!(tile.contains(path) && alone.contains(path), "{provider}");
            let black = ["#000000", "#181717", "#0B0D0E"].contains(color);
            assert_eq!(tile.contains("var(--ink)"), black, "{provider}");
            assert_eq!(alone.contains("currentColor"), black, "{provider}");
        }
        for (name, path) in ICONS { assert!(icon(name).contains(&format!(r#"d="{path}""#)), "{name}") }
        // (Your computers' row drawn as a computer.)
        assert_eq!([logo("computers", 20), logo("modal-functions", 20), logo("aws-on-demand", 20)], [logo("machine", 20), logo("modal", 20), logo("aws", 20)]);
        assert!(logo("azure", 20).contains("#0078D4"));
        // Every provider's logo is its folder's; one with a mark there gives it for buttons too (GitHub's in the ink).
        for p in superci_core::catalog::RUNNER_SERVICES.iter().chain(superci_core::catalog::OTHERS.iter()) { assert!(logo(p.word, 20).contains("<img src=\"data:image/"), "{}", p.word) }
        assert!(bare("github", 16).contains("currentColor") && bare("cloudflare", 16).contains("#F38020") && bare("aws", 16).is_empty() && bare("blacksmith", 16).is_empty());
        assert!(logo("nowhere", 20).contains("var(--card-2)") && !logo("nowhere", 20).contains("<svg"));
        assert_eq!(bare("nowhere", 16), "");
        assert!(icon("nowhere").contains(r#"d="""#));
    }
}
