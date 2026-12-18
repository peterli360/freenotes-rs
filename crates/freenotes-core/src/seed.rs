//! First-run seed data mirroring `src/renderer/lib/seed.ts`.

use crate::format::strip_html;
use crate::model::{Folder, Note, NotebookData, NotebookSettings};

const WELCOME_CONTENT: &str = r#"<p>这是一款本地优先的备忘录。它借鉴了 macOS 备忘录的安静与顺手，所有内容都只保存在你的电脑里。</p>
<h2>从这三个动作开始</h2>
<ul>
<li>按 <strong>Ctrl / ⌘ + N</strong> 新建一条备忘录，直接开始书写</li>
<li>按 <strong>Ctrl / ⌘ + F</strong> 搜索全部备忘录，关键词会在结果中高亮</li>
<li>把备忘录拖动到左侧文件夹，快速完成整理</li>
</ul>
<h2>已经为你准备好</h2>
<ul data-type="taskList">
<li data-type="taskItem" data-checked="true"><label><input type="checkbox" checked="checked"><span></span></label><div><p>自动保存，不需要手动点击保存</p></div></li>
<li data-type="taskItem" data-checked="true"><label><input type="checkbox" checked="checked"><span></span></label><div><p>富文本：标题、清单、表格、图片与链接</p></div></li>
<li data-type="taskItem" data-checked="false"><label><input type="checkbox"><span></span></label><div><p>试试上方的 <strong>Aa</strong> 样式菜单，写下一段属于今天的话</p></div></li>
</ul>
<blockquote><p>把想法放在一个随时找得到的地方。</p></blockquote>"#;

const WORK_CONTENT: &str = r#"<p>这周想把真正重要的事做完，而不是把清单填满。</p>
<h2>本周重点</h2>
<table>
<tbody>
<tr><th><p>事项</p></th><th><p>状态</p></th><th><p>备注</p></th></tr>
<tr><td><p>完成季度复盘</p></td><td><p>进行中</p></td><td><p>周五前</p></td></tr>
<tr><td><p>整理读书笔记</p></td><td><p>待开始</p></td><td><p>先归档到灵感文件夹</p></td></tr>
<tr><td><p>给家里打个电话</p></td><td><p>今天</p></td><td><p>晚上八点</p></td></tr>
</tbody>
</table>
<h2>今天</h2>
<ul data-type="taskList">
<li data-type="taskItem" data-checked="true"><label><input type="checkbox" checked="checked"><span></span></label><div><p>列出三件最重要的事</p></div></li>
<li data-type="taskItem" data-checked="false"><label><input type="checkbox"><span></span></label><div><p>关掉通知，专注 90 分钟</p></div></li>
<li data-type="taskItem" data-checked="false"><label><input type="checkbox"><span></span></label><div><p>散步，不带手机</p></div></li>
</ul>"#;

const IDEAS_CONTENT: &str = r#"<blockquote><p>好的工具应该退到内容后面。你打开它，然后开始想事情。</p></blockquote>
<h2>最近记下的</h2>
<ul>
<li>做一个只在本地运行的备忘录，搜索要快</li>
<li>周末去旧书店，找一本装帧好看的散文集</li>
<li>学一道新的汤，用番茄和烤过的蒜</li>
</ul>
<h2>想读</h2>
<p><strong>《写在身体上》</strong> · 珍妮特·温特森</p>
<p><strong>《观看之道》</strong> · 约翰·伯格</p>
<p><strong>《夏日终曲》</strong> · 安德烈·艾席蒙</p>
<p>有些灵感不需要马上完成，只要在需要的时候找得到。</p>"#;

fn make_note(
    id: &str,
    folder_id: &str,
    title: &str,
    content: &str,
    pinned: bool,
    created_at: i64,
    updated_at: i64,
) -> Note {
    Note {
        id: id.to_string(),
        folder_id: folder_id.to_string(),
        title: title.to_string(),
        content: content.to_string(),
        text: strip_html(content),
        pinned,
        created_at,
        updated_at,
        deleted_at: None,
    }
}

/// Build the three starter folders and notes shown on first launch.
pub fn create_seed_data(now: i64) -> NotebookData {
    let day = 86_400_000i64;

    let folders = vec![
        Folder {
            id: "folder-general".to_string(),
            name: "备忘录".to_string(),
            created_at: now - day * 3,
        },
        Folder {
            id: "folder-work".to_string(),
            name: "工作".to_string(),
            created_at: now - day * 2,
        },
        Folder {
            id: "folder-ideas".to_string(),
            name: "灵感".to_string(),
            created_at: now - day,
        },
    ];

    let notes = vec![
        make_note(
            "welcome-note",
            "folder-general",
            "欢迎使用备忘录",
            WELCOME_CONTENT,
            true,
            now - day * 2,
            now - 1000 * 60 * 18,
        ),
        make_note(
            "work-note",
            "folder-work",
            "本周待办",
            WORK_CONTENT,
            false,
            now - day * 5,
            now - 1000 * 60 * 75,
        ),
        make_note(
            "ideas-note",
            "folder-ideas",
            "一些值得记住的话",
            IDEAS_CONTENT,
            false,
            now - (day as f64 * 1.4) as i64,
            now - day,
        ),
    ];

    NotebookData {
        version: 1,
        folders,
        notes,
        settings: NotebookSettings::default(),
    }
}
