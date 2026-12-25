//! The web app's icons, drawn on a 16-unit grid.

use rune::Icon;

macro_rules! icons {
    ($($name:ident $body:literal)*) => {
        $(pub static $name: Icon = Icon {
            name: concat!("ligma-", stringify!($name)),
            view: 16.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        };)*
    };
}

icons! {
    SELECT r#"<path fill="currentColor" stroke="none" d="M4.5 1.8 13 9.9l-4.7.5 2.6 4.6-1.8 1-2.6-4.6-3 3.6z"/>"#
    FRAME r#"<path d="M5.5 2v12M10.5 2v12M2 5.5h12M2 10.5h12"/>"#
    RECT r#"<rect x="2.5" y="3.5" width="11" height="9" rx="1"/>"#
    ELLIPSE r#"<circle cx="8" cy="8" r="5.5"/>"#
    TEXT r#"<path d="M3.5 4.5v-1h9v1M8 3.5V13M6.5 13h3"/>"#
    HAND r#"<path d="M5.2 8.4V4.6a1.1 1.1 0 0 1 2.2 0V8m0-3.9V3a1.1 1.1 0 0 1 2.2 0v5m0-3.6a1.1 1.1 0 0 1 2.2 0v5.2c0 2.9-1.7 4.6-4.1 4.6-2 0-3-.9-4-2.8L2.6 9.7c-.5-.9.7-1.7 1.4-1l1.2 1.3"/>"#
    IMAGE r#"<rect x="2.5" y="3" width="11" height="10" rx="1"/><circle cx="6" cy="6.5" r="1" fill="currentColor" stroke="none"/><path d="M2.5 11l3-3 2.5 2.5L11 7.5l2.5 3"/>"#
    PEN r#"<path d="M8 1.8l2.8 4.8-1 5.4H6.2l-1-5.4z"/><path d="M8 1.8v7.4"/><circle cx="8" cy="10.4" r="1.2"/><path d="M6.6 14.2h2.8"/>"#
    PATH r#"<path d="M2.5 12.5C5 6 11 6 13.5 3.5"/><rect x="1" y="11" width="3" height="3"/><rect x="12" y="2" width="3" height="3"/>"#
    COMPONENT r#"<path fill="currentColor" stroke="none" d="M8 2.2 13.8 8 8 13.8 2.2 8z"/>"#
    INSTANCE r#"<path d="M8 2.9 13.1 8 8 13.1 2.9 8z"/>"#
    BOOL r#"<circle cx="6" cy="6" r="3.8"/><circle cx="10" cy="10" r="3.8"/>"#
    MINUS r#"<path d="M3.5 8h9"/>"#
    PLUS r#"<path d="M8 3.5v9M3.5 8h9"/>"#
    FIT r#"<path d="M2.5 5.5v-3h3M13.5 5.5v-3h-3M2.5 10.5v3h3M13.5 10.5v3h-3"/>"#
    GROUP r#"<rect x="2.5" y="2.5" width="7" height="7" rx="1"/><path d="M6.5 11.5v1a1 1 0 0 0 1 1h5a1 1 0 0 0 1-1v-5a1 1 0 0 0-1-1h-1"/>"#
    EYE r#"<path d="M1.8 8s2.2-4 6.2-4 6.2 4 6.2 4-2.2 4-6.2 4-6.2-4-6.2-4z"/><circle cx="8" cy="8" r="1.8"/>"#
    EYE_OFF r#"<path d="M3 3l10 10M5.2 5.6C3 6.9 1.8 8 1.8 8s2.2 4 6.2 4c1 0 1.9-.2 2.7-.6M7 4.1c.3 0 .7-.1 1-.1 4 0 6.2 4 6.2 4s-.6 1.1-1.8 2.2"/>"#
    LOCK r#"<rect x="3.5" y="7" width="9" height="6.5" rx="1"/><path d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2"/>"#
    UNLOCK r#"<rect x="3.5" y="7" width="9" height="6.5" rx="1"/><path d="M5.5 7V5a2.5 2.5 0 0 1 4.9-.6"/>"#
    CHEVRON_RIGHT r#"<path d="M6 4.5L10 8l-4 3.5"/>"#
    CLOUD r#"<path d="M4.8 12.5h6.6a2.6 2.6 0 0 0 .4-5.2 3.9 3.9 0 0 0-7.5-.6 3 3 0 0 0 .5 5.8z"/>"#
    CHEVRON_DOWN r#"<path d="M4.5 6L8 10l3.5-4"/>"#
    DOWNLOAD r#"<path d="M8 2.5V10M5 7.5L8 10.5l3-3M3 13h10"/>"#
    GRADIENT r#"<rect x="2.5" y="2.5" width="11" height="11" rx="1.5"/><path d="M5 5v6M7.3 5v6M9.4 7v2"/>"#
    RADIAL r#"<circle cx="8" cy="8" r="5.5"/><circle cx="8" cy="8" r="2" fill="currentColor"/>"#
    CORNERS r#"<path d="M2.5 6V4.5a2 2 0 0 1 2-2H6M10 2.5h1.5a2 2 0 0 1 2 2V6M13.5 10v1.5a2 2 0 0 1-2 2H10M6 13.5H4.5a2 2 0 0 1-2-2V10"/>"#
    FIT_WIDTH r#"<path d="M2.5 8h11M5 5.5L2.5 8 5 10.5M11 5.5L13.5 8 11 10.5"/>"#
    FIT_HEIGHT r#"<path d="M3 3h10M3 5.8h10M8 8v5.5M6 11.5l2 2 2-2"/>"#
    BOLD r#"<path stroke-width="1.8" d="M5 3h3.6a2.4 2.4 0 0 1 0 4.9H5zM5 7.9h4.2a2.55 2.55 0 0 1 0 5.1H5z"/>"#
    ITALIC r#"<path d="M7 3h4M5 13h4M9.2 3L6.8 13"/>"#
    ALIGN_LEFT r#"<path d="M3 2.5v11M3 6h7M3 10h4.5"/>"#
    ALIGN_HCENTER r#"<path d="M8 2.5v11M4 6h8M5.5 10h5"/>"#
    ALIGN_RIGHT r#"<path d="M13 2.5v11M6 6h7M8.5 10h4.5"/>"#
    ALIGN_TOP r#"<path d="M2.5 3h11M6 3v7M10 3v4.5"/>"#
    ALIGN_VCENTER r#"<path d="M2.5 8h11M6 4v8M10 5.5v5"/>"#
    ALIGN_BOTTOM r#"<path d="M2.5 13h11M6 6v7M10 8.5v4.5"/>"#
    DIST_H r#"<path d="M2.5 2.5v11M13.5 2.5v11"/><rect x="6.5" y="5" width="3" height="6"/>"#
    DIST_V r#"<path d="M2.5 2.5h11M2.5 13.5h11"/><rect x="5" y="6.5" width="6" height="3"/>"#
}
