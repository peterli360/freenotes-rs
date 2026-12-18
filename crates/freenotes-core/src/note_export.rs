//! Standalone HTML export mirroring `src/renderer/lib/noteExport.ts`.

use std::sync::LazyLock;

use regex::Regex;

use crate::format::escape_html;
use crate::model::FontFamily;

static RE_SCRIPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<script\b[^>]*>[\s\S]*?</script>").unwrap());
static RE_IFRAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<iframe\b[^>]*>[\s\S]*?</iframe>").unwrap());
static RE_EVENT_HANDLER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\son[a-z]+\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+)"#).unwrap()
});

/// Strip scripts, iframes and inline event handlers before sharing a note.
pub fn sanitize_rich_html(html: &str) -> String {
    let cleaned = RE_SCRIPT.replace_all(html, "");
    let cleaned = RE_IFRAME.replace_all(&cleaned, "");
    RE_EVENT_HANDLER.replace_all(&cleaned, "").into_owned()
}

pub fn font_stack(font_family: FontFamily) -> &'static str {
    match font_family {
        FontFamily::System => {
            r#"-apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "Noto Sans CJK SC", "PingFang SC", sans-serif"#
        }
        FontFamily::Serif => {
            r#""Songti SC", "STSong", "Noto Serif CJK SC", "Source Han Serif SC", Georgia, serif"#
        }
        FontFamily::Mono => {
            r#""SFMono-Regular", "Cascadia Code", "JetBrains Mono", "Noto Sans Mono", "Noto Sans CJK SC", monospace"#
        }
    }
}

fn export_styles(font_family: FontFamily, font_size: i64) -> String {
    format!(
        r#"
  :root {{ color-scheme: light; }}
  * {{ box-sizing: border-box; }}
  html {{ background: #ffffff; }}
  body {{
    margin: 0 auto;
    max-width: 820px;
    padding: 48px 52px 64px;
    color: #2c2b28;
    background: #ffffff;
    font-family: {font_stack};
    font-size: {font_size}px;
    line-height: 1.7;
    word-break: break-word;
  }}
  h1, h2, h3 {{ color: #1f1e1b; line-height: 1.32; margin: 1.25em 0 0.5em; }}
  h1 {{ font-size: 1.5em; }}
  h2 {{ font-size: 1.2em; }}
  h3 {{ font-size: 1.05em; }}
  p {{ margin: 0.65em 0; }}
  a {{ color: #a56a1b; text-decoration: underline; text-underline-offset: 2px; }}
  strong {{ font-weight: 650; }}
  mark {{ background: #ffe58a; color: inherit; border-radius: 2px; padding: 0 1px; }}
  blockquote {{
    margin: 1.1em 0;
    padding: 0.25em 0 0.25em 1em;
    border-left: 3px solid #d8c49d;
    color: #696558;
  }}
  ul, ol {{ padding-left: 1.55em; }}
  li {{ margin: 0.2em 0; }}
  ul[data-type="taskList"] {{ list-style: none; padding-left: 0; }}
  li[data-type="taskItem"] {{ display: flex; align-items: flex-start; gap: 0.55em; }}
  li[data-type="taskItem"] > label {{ flex: 0 0 auto; margin-top: 0.3em; }}
  li[data-type="taskItem"] > div {{ flex: 1 1 auto; }}
  li[data-type="taskItem"] input {{ pointer-events: none; }}
  img {{ display: block; max-width: 100%; height: auto; margin: 1.2em auto; border-radius: 6px; }}
  table {{ width: 100%; border-collapse: collapse; margin: 1.2em 0; font-size: 0.94em; }}
  th, td {{ border: 1px solid #ddd8cc; padding: 0.55em 0.7em; vertical-align: top; }}
  th {{ background: #f6f2e8; font-weight: 650; }}
  code {{ font-family: "SFMono-Regular", Consolas, monospace; background: #f4f1ea; padding: 0.12em 0.32em; border-radius: 4px; }}
  pre {{ overflow-x: auto; padding: 1em; background: #f4f1ea; border-radius: 6px; white-space: pre-wrap; }}
  hr {{ border: 0; border-top: 1px solid #e5e1d8; margin: 2em 0; }}
  .note-export-title {{ margin-top: 0; margin-bottom: 1.25em; font-size: 1.7em; line-height: 1.28; letter-spacing: -0.02em; }}
  .note-export-title:empty {{ display: none; }}
  @page {{ size: A4; margin: 18mm; }}
  @media print {{
    html, body {{ background: #ffffff; }}
    body {{ max-width: none; padding: 0; }}
    a {{ color: inherit; }}
    img, table, blockquote, pre {{ break-inside: avoid; }}
  }}
"#,
        font_stack = font_stack(font_family),
        font_size = font_size
    )
}

/// Build a self-contained HTML document for a single note.
pub fn build_standalone_note_html(
    title: &str,
    content: &str,
    font_family: FontFamily,
    font_size: i64,
) -> String {
    let safe_title = escape_html(title.trim());
    let source = if content.is_empty() { "<p></p>" } else { content };
    let safe_content = sanitize_rich_html(source);
    let doc_title = if safe_title.is_empty() {
        "未命名备忘录".to_string()
    } else {
        safe_title.clone()
    };
    format!(
        r#"<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <meta name="generator" content="FreeNotes RS" />
  <title>{doc_title}</title>
  <style>{styles}</style>
</head>
<body>
  <h1 class="note-export-title">{safe_title}</h1>
  <article class="note-export-content">{safe_content}</article>
</body>
</html>"#,
        doc_title = doc_title,
        styles = export_styles(font_family, font_size),
        safe_title = safe_title,
        safe_content = safe_content,
    )
}
