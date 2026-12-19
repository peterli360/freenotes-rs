# FreeNotes RS

用 **Rust** 重写的 [FreeNotes](https://github.com/dzb/freenotes)（原版是 Electron 45 + React 19 + TipTap 3 的本地优先笔记应用）。
这是一个独立的新项目，所有数据仍然只保存在本机，并尽量保持与原版一致的外观、交互和数据格式。

- **后端全部是 Rust**：SQLite 存储（`rusqlite`，内置 SQLite）、全文搜索、附件内容寻址、ZIP 备份包、旧数据迁移、HTML/PDF 导出、窗口与文件对话框。
- **桌面外壳是 Tauri 2**：一个约几 MB 的 `freenotes.exe`，不再打包 Chromium / Node.js。
- **前端是零构建的原生 HTML / CSS / JS**（`crates/freenotes-app/ui/`）：不再需要 React、TipTap、Vite 或 `npm install`。
- **数据库与备份格式兼容原版**：直接读取原版 `notes.db`（schema v3）、`.freenotes.zip`（v2 备份包）、旧版 `notes-data.json` 和 MacNotes 数据目录。

> 本项目不是原仓库的官方 Rust 版本，只是按原版行为做的 Rust 重写实现。原项目版权与许可见文末。

---

## 快速开始

环境要求：

- Rust 1.80+（开发验证使用 1.100.1，MSVC 工具链）
- Windows 10/11 需要 MSVC 生成工具和 WebView2 Runtime（Windows 11 自带）；macOS / Linux 需要系统 WebView 与常规 C 工具链

```bash
cd freenotes-rs

# 开发运行（调试构建，首次会编译依赖）
cargo run -p freenotes-app

# 编译优化版，产物为单个可执行文件 target/release/freenotes.exe
cargo build --release -p freenotes-app

# 运行核心库测试（50 个用例）
cargo test -p freenotes-core
```

`cargo build --release` 直接产出可双击运行的单文件 `freenotes.exe`（前端资源已内嵌）。

**macOS 构建**：仓库自带 `.github/workflows/macos.yml`，推送到 `main` 或打 `v*` 标签时会自动在 GitHub 的 macOS 构建机上编译 **Universal（Apple Silicon + Intel）** 版本，产出 `.dmg` 与 `.app.zip` 并附加到 GitHub Release（`v0.1.0`）。也可以在 Mac 上本地构建：

```bash
npm install -g @tauri-apps/cli@^2
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cd crates/freenotes-app
tauri build --target universal-apple-darwin --bundles app,dmg
# 产物：target/universal-apple-darwin/release/bundle/{macos,dmg}/
```

macOS 包使用 ad-hoc 签名（`signingIdentity: "-"`）、未做 Apple 公证，首次打开可能需要在“系统设置 → 隐私与安全性”里选择“仍要打开”，或执行 `xattr -dr com.apple.quarantine /Applications/FreeNotes\ RS.app`。

如果 crates.io 下载较慢，可以在 `~/.cargo/config.toml` 里配置任意可用镜像，例如：

```toml
[source.crates-io]
replace-with = "rsproxy-sparse"

[source.rsproxy-sparse]
registry = "sparse+https://rsproxy.cn/index/"
```

## 数据目录与兼容性

默认数据目录：

| 平台 | 路径 |
| --- | --- |
| Windows | `%APPDATA%\FreeNotesRS\` |
| macOS | `~/Library/Application Support/FreeNotesRS/` |
| Linux | `~/.config/FreeNotesRS/` |

为了不干扰本机已安装的原版 FreeNotes（它使用 `%APPDATA%\FreeNotes\`），Rust 版默认使用独立的 `FreeNotesRS` 目录。如果想直接打开原版数据，可以设置环境变量指向原版目录：

```powershell
# PowerShell：直接把 Rust 版的数据目录指到原版 FreeNotes 目录
$env:FREENOTES_DATA_DIR = "$env:APPDATA\FreeNotes"
.\target\release\freenotes.exe
```

> 注意：不要让原版和 Rust 版同时写同一个数据目录；建议先关闭其中一个。

目录内文件与原版一一对应：

- `notes.db`：SQLite（WAL、`PRAGMA user_version = 3`、`STRICT` 表），表结构与列名完全一致
- `attachments/<sha 前两位>/<sha256>.<ext>`：图片附件（按 SHA-256 内容寻址）
- `backups/notes-YYYY-MM-DD.db`：每日快照（保留最近 10 份）
- `backups/pre-restore-YYYY-MM-DD-HHMMSS.db`：恢复备份前的快照（保留最近 5 份）
- `notes-data.json`：旧版 MacNotes 数据导入来源，导入后保留原文件

兼容性验证（开发时实际做过）：

- 用 Rust 核心库读取了一份本机原版 FreeNotes 的 `notes.db` 副本（3 个文件夹、7 条备忘录、含回收站数据），数据与设置全部正确读出，并成功完成一次 V2 ZIP 备份导出 → 校验读取的往返。
- 原版单元测试（搜索、日期格式、数据库增量保存/迁移、备份校验、导出文件名、HTML 导出、旧数据迁移、笔记补丁）已全部移植为 Rust 测试并通过；另外新增了附件迁移、备份包往返/防篡改测试。

## 项目结构

```text
freenotes-rs/
├── Cargo.toml                       工作区
├── LICENSE                          MIT
├── crates/
│   ├── freenotes-core/              纯 Rust 核心库（不依赖 GUI/OS 窗口）
│   │   ├── src/
│   │   │   ├── model.rs             数据结构（camelCase JSON，对应原 shared/types.ts）
│   │   │   ├── settings.rs          设置校验与默认值
│   │   │   ├── backup.rs            v1 JSON / notes-data.json 校验与解析
│   │   │   ├── database.rs          SQLite：schema v3、增量保存、replace、快照
│   │   │   ├── attachments.rs       附件存储、data URL 迁移、导出内联
│   │   │   ├── backup_bundle.rs     V2 ZIP 备份导出/读取校验/导入
│   │   │   ├── migrate.rs           旧版 MacNotes 数据复制
│   │   │   ├── search.rs            全文搜索（归一化、引号短语、评分、片段、增量缓存）
│   │   │   ├── format.rs            中文日期标签、字数统计、HTML 去标签
│   │   │   ├── note.rs              排序、预览、applyNotePatch
│   │   │   ├── data.rs / seed.rs    数据规范化与首次启动示例数据
│   │   │   ├── note_export.rs       单条备忘录独立 HTML 导出
│   │   │   └── files.rs             导出文件名清理、原子写入、日期戳
│   │   └── tests/                   50 个集成测试
│   └── freenotes-app/               Tauri 2 桌面壳
│       ├── src/main.rs              Tauri 命令层 + freenotes-asset:// 协议 + 无边框窗口
│       ├── tauri.conf.json          窗口、CSP、打包配置
│       ├── capabilities/            Tauri 权限
│       ├── icons/                   应用图标（来自原项目）
│       └── ui/                      前端（无需构建）
│           ├── index.html
│           ├── styles.css           全局样式（移植自原版 globals.css）
│           ├── editor.css           富文本样式（移植自原版 editor.css + 适配）
│           ├── theme-bootstrap.js   首屏主题缓存，避免闪烁
│           ├── icons.js             Lucide 图标（脚本生成的内联 SVG）
│           ├── editor.js            contentEditable 富文本引擎
│           └── app.js              状态管理、渲染、交互与 Tauri 命令调用
```

## 功能对照

已实现（与原版对齐）：

- **界面**：三栏布局（侧栏 / 列表 / 编辑器）、暖白纸张与金色选中态、无边框自绘标题栏 + 红黄绿窗口按钮、深色模式与跟随系统、正文 11/13/14/15/16px 字号、系统/衬线/等宽字体、Toast 提示。
- **笔记**：新建、标题与正文自动保存（450ms 防抖 + 关闭前 flush）、置顶、复制副本、复制为纯文本、移到最近删除 / 恢复 / 永久删除 / 清空最近删除、拖拽到文件夹或“最近删除”。
- **文件夹**：新建、重命名、删除（其中的备忘录移入最近删除）、重名/空名校验；删除按钮在只剩一个文件夹时禁用。
- **右键菜单**：在 Windows 上保留 WebView2 原生菜单（返回 / 刷新 / 另存为 / 打印 / 更多工具…），并把应用操作合并进同一个菜单：备忘录行（置顶 / 取消置顶、复制备忘录、移到最近删除；回收站中为恢复 / 永久删除）；侧栏文件夹（重命名 / 新建 / 删除文件夹）；正文待办事项（删除该事项）。其他平台使用应用内菜单提供相同的备忘录 / 文件夹操作。
- **排序**：按编辑日期 / 创建日期 / 标题，升降序，设置会持久化。
- **全文搜索**：多关键词“同时命中”、`"引号短语"`、忽略大小写与重音、标题命中加权、置顶微加权；列表片段高亮 + 编辑器正文内 `CSS Highlight API` 高亮；搜索在 Rust 中完成，并带有增量缓存（只重新归一化改动过的笔记）。
- **富文本**：H1/H2/H3、正文、等宽代码块、粗体、斜体、下划线、删除线、高亮 `<mark>`、无序列表、有序列表、待办清单（勾选状态持久化、回车续写新项）、引用、链接（Ctrl+K / `Ctrl+单击` 打开）、图片（选择/粘贴/拖入图片，大图自动压缩为 WebP，附件按 SHA-256 存储，通过自定义协议加载）、3×3 表格（表头行、下方加行、右侧加列、删除行/列/表格）。
- **单条导出**：导出为自包含 HTML（附件临时内联、去除脚本与事件属性）、导出为 PDF（经本机 Edge / Chrome 无头打印，A4 排版与原版样式一致）。
- **完整备份**：导出 `.freenotes.zip`（`backup.json` + 实际被引用的附件）；恢复时支持 `.zip` 与旧版 JSON，校验附件 SHA-256 与大小，先显示数据预览确认，自动保存恢复前快照，并在单个 SQLite 事务中重建。
- **旧数据迁移**：从 MacNotes 目录复制 `notes-data.json` 与 `backups/*.json`；首次启动时把旧 JSON 导入 SQLite，并把其中 base64 内联图片迁移为附件文件。
- **快捷键**：`Ctrl+N` 新建备忘录、`Ctrl+Shift+N` 新建文件夹、`Ctrl+F` 搜索、`Ctrl+,` 偏好设置、`Ctrl+W` / `Ctrl+Q` 关闭、`Ctrl+S` 提示自动保存、`Ctrl+B/I/U`、`Ctrl+K` 添加链接、搜索框 `Esc` 清空。

## 与原版的技术差异 / 已知限制

- **PDF 导出**：原版使用 Electron 的 `printToPDF`；Rust 版调用本机安装的 Edge / Chrome 的 `--headless --print-to-pdf`。如果机器上没有 Chromium 内核浏览器，会给出明确错误提示。
- **自动链接**：原版 TipTap 会在输入网址后自动转成链接；Rust 版需要通过工具栏按钮或 `Ctrl+K` 插入链接。
- **图片缩放柄**：原版 TipTap 图片节点带拖拽缩放手柄；Rust 版图片按容器最大宽度自适应显示，未实现手动拖拽缩放。
- **右键菜单**：原版 Electron 自绘了带拼写建议的右键菜单；Rust 版在 Windows 上保留 WebView2 原生菜单并把应用操作合并进去（待办事项「删除该事项」、备忘录行与文件夹操作），其他平台使用应用内菜单，没有自定义拼写建议菜单和 macOS 原生应用菜单栏。
- **高亮**：需要先选中文字再点高亮；折叠光标时不设置“待输入高亮标记”。
- **富文本实现**：Rust 版用原生 `contentEditable` + `execCommand` / DOM 操作实现了 TipTap 的核心子集，产出兼容 TipTap 的 HTML（`<h1>-<h3>`、`<p>`、`<strong>`、`<em>`、`<u>`、`<s>`、`<mark>`、`<blockquote>`、`<pre>`、`<ul data-type="taskList">`、`<table>` 等）。极端复杂的选区（跨多单元格/跨列表）下行为可能与 ProseMirror 略有差异。
- **图标**：界面图标使用 Lucide（ISC 许可），由 `lucide-static` 下载后内联进 `ui/icons.js`。
- **单窗口、无同步/账号/加密**：与原版一致，仅本地存储。

## 开发与验证说明

- `crates/freenotes-core` 不依赖任何 GUI 库，可直接作为库复用（例如以后做 CLI 或测试工具）。
- `freenotes-app` 的 Tauri 命令包括：`load`、`save`、`flush`、`app_info`、`search`、`show_data_folder`、`open_external`、`export_backup`、`restore_backup`、`build_export_html`、`export_note_html`、`export_note_pdf`、`save_attachment`，以及窗口控制命令。
- 开发时通过 WebView2 远程调试（CDP）对界面做过端到端验证：新建/编辑/自动保存/重启后持久化、全文搜索与高亮、富文本各命令、待办勾选与回车续写、表格增删行列、链接弹窗、图片上传与自定义协议加载、主题/字号/字体设置、文件夹增删改、拖拽归档、回收站恢复与永久删除、快捷键、关闭窗口前的数据落盘等。

## License 与致谢

- 本项目代码采用 MIT 许可（见 `LICENSE`）。
- 原项目 [FreeNotes](https://github.com/dzb/freenotes)（MIT © 2026 FreeNotes contributors）提供了产品设计、数据模型、样式与测试用例；本项目的 CSS 与示例笔记文案直接改编/移植自原项目。
- 图标来自 [Lucide](https://lucide.dev)（ISC License）。
