use freenotes_core::model::FontFamily;
use freenotes_core::note_export::build_standalone_note_html;

#[test]
fn escapes_the_title_and_embeds_the_rich_content() {
    let html = build_standalone_note_html(
        "<标题> & 分享",
        "<h2>小节</h2><table><tbody><tr><td><p>单元格</p></td></tr></tbody></table><p><img src=\"data:image/png;base64,abc\" /></p>",
        FontFamily::System,
        14,
    );
    assert!(html.contains("<title>&lt;标题&gt; &amp; 分享</title>"));
    assert!(html.contains("<h2>小节</h2>"));
    assert!(html.contains("<table>"));
    assert!(html.contains("data:image/png;base64,abc"));
    assert!(html.contains("@page"));
}

#[test]
fn applies_the_selected_note_typography_to_shared_html() {
    let html = build_standalone_note_html("字体", "<p>正文</p>", FontFamily::Serif, 16);
    assert!(html.contains("font-size: 16px"));
    assert!(html.contains("Noto Serif CJK SC"));
}

#[test]
fn does_not_carry_scripts_or_inline_event_handlers_into_a_shared_file() {
    let html = build_standalone_note_html(
        "安全",
        "<p onclick=\"alert(1)\">正文</p><script>alert(2)</script>",
        FontFamily::System,
        14,
    );
    assert!(!html.contains("<script"));
    assert!(!html.contains("onclick"));
    assert!(html.contains("<p>正文</p>"));
}
