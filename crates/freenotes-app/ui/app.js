// app.js — FreeNotes RS renderer (vanilla JS, no framework, no build step).
// All persistence, search, backup, attachment and export work is delegated to
// the Rust backend through Tauri commands.

import { icon } from './icons.js';
import { createEditor } from './editor.js';

const tauri = window.__TAURI__;
const invoke = (command, args = {}) => {
  if (!tauri?.core?.invoke) {
    return Promise.reject(new Error('Tauri runtime is not available.'));
  }
  return tauri.core.invoke(command, args);
};

const NOTE_DRAG_MIME = 'application/x-macnotes-note';
const FONT_SIZES = [11, 13, 14, 15, 16];
const FONT_FAMILIES = [
  { value: 'system', label: '系统' },
  { value: 'serif', label: '衬线' },
  { value: 'mono', label: '等宽' },
];

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

const state = {
  data: null,
  view: { type: 'all' },
  selectedNoteId: null,
  searchQuery: '',
  searchTokens: [],
  searchResults: null,
  sidebarVisible: true,
  saveState: 'saved',
  saveError: null,
  lastSavedAt: null,
  dataPath: '',
  dataDir: '',
  version: '0.1.0',
  platform: 'win32',
  assetBase: 'http://freenotes-asset.localhost/',
  folderDialog: null,
  folderDraft: '',
  folderError: '',
  confirm: null,
  preferencesOpen: false,
  linkDialog: null,
  editingNoteId: null,
  editingEditable: true,
};

let editorController = null;
let contextMenuTarget = null;
let dragNoteId = null;
let searchTimer = null;
let searchSeq = 0;
let saveTimer = null;
let saveSeq = 0;
let toastTimer = null;
let activeMenuCloser = null;

const $ = (selector, scope = document) => scope.querySelector(selector);
const $$ = (selector, scope = document) => Array.from(scope.querySelectorAll(selector));

let shellEl = null;
let sidebarEl = null;
let noteListPane = null;
let editorPane = null;
let titlebar = null;
let searchField = null;
let searchInput = null;
let searchClearBtn = null;
let searchShortcutKbd = null;
let searchCountBadge = null;
let sidebarToggleBtn = null;

// ---------------------------------------------------------------------------
// Small helpers (formatting mirrors the original renderer/lib/format.ts)
// ---------------------------------------------------------------------------

const pad = (n) => String(n).padStart(2, '0');

function esc(value) {
  return String(value ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#039;');
}

function escapeRegExp(value) {
  return String(value).replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function uuid() {
  if (globalThis.crypto?.randomUUID) return globalThis.crypto.randomUUID();
  return 'xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx'.replace(/[xy]/g, (c) => {
    const r = (Math.random() * 16) | 0;
    const v = c === 'x' ? r : (r & 0x3) | 0x8;
    return v.toString(16);
  });
}

function formatListDate(timestamp, now = Date.now()) {
  const date = new Date(timestamp);
  const today = new Date(now);
  const startOfToday = new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime();
  const startOfDate = new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
  const dayDiff = Math.round((startOfToday - startOfDate) / 86_400_000);
  if (dayDiff === 0) return `${pad(date.getHours())}:${pad(date.getMinutes())}`;
  if (dayDiff === 1) return '昨天';
  if (dayDiff > 1 && dayDiff < 7) return `周${'日一二三四五六'[date.getDay()]}`;
  if (date.getFullYear() === today.getFullYear()) return `${date.getMonth() + 1}月${date.getDate()}日`;
  return `${date.getFullYear()}/${date.getMonth() + 1}/${date.getDate()}`;
}

function formatFullDate(timestamp) {
  const date = new Date(timestamp);
  return `${date.getFullYear()}年${date.getMonth() + 1}月${date.getDate()}日 ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function formatClock(timestamp) {
  const date = new Date(timestamp);
  return `${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function cleanTitle(title) {
  return String(title ?? '').replace(/\s+/g, ' ').trim();
}

function countWords(text) {
  const trimmed = String(text ?? '').trim();
  if (!trimmed) return 0;
  const latin = trimmed.match(/[A-Za-z0-9]+(?:['’-][A-Za-z0-9]+)*/g)?.length ?? 0;
  const cjk = trimmed.match(/[\u3400-\u9fff\uf900-\ufaff]/g)?.length ?? 0;
  return latin + cjk;
}

function collapseSearchText(text) {
  return String(text ?? '').replace(/\s+/g, ' ').trim();
}

function displayNoteTitle(note) {
  const title = cleanTitle(note.title);
  if (title) return title;
  const firstLine = String(note.text ?? '')
    .split('\n')
    .map((line) => line.trim())
    .find(Boolean);
  return firstLine ? firstLine.slice(0, 80) : '新建备忘录';
}

function getNotePreview(note, maxLength = 130) {
  const text = collapseSearchText(note.text);
  if (!text) return '空白备忘录';
  return text.length > maxLength ? `${text.slice(0, maxLength).trimEnd()}…` : text;
}

function sortNotes(notes, sortBy, direction) {
  const factor = direction === 'asc' ? 1 : -1;
  return notes.slice().sort((a, b) => {
    if (sortBy === 'title') {
      const aTitle = cleanTitle(a.title) || a.text.trim().split('\n')[0] || '';
      const bTitle = cleanTitle(b.title) || b.text.trim().split('\n')[0] || '';
      return aTitle.localeCompare(bTitle, 'zh-CN', { numeric: true, sensitivity: 'base' }) * factor;
    }
    const aTime = sortBy === 'createdAt' ? a.createdAt : a.updatedAt;
    const bTime = sortBy === 'createdAt' ? b.createdAt : b.updatedAt;
    return (aTime - bTime) * factor;
  });
}

function highlightHtml(text, terms) {
  const useful = (terms || []).filter(Boolean).slice().sort((a, b) => b.length - a.length);
  if (!useful.length) return esc(text);
  const pattern = useful.map(escapeRegExp).join('|');
  const splitter = new RegExp(`(${pattern})`, 'gi');
  const matcher = new RegExp(`^(?:${pattern})$`, 'i');
  return String(text)
    .split(splitter)
    .map((part) => (part && matcher.test(part) ? `<mark>${esc(part)}</mark>` : esc(part)))
    .join('');
}

// ---------------------------------------------------------------------------
// Derived helpers
// ---------------------------------------------------------------------------

function isSearchActive() {
  return state.searchQuery.trim().length > 0;
}

function folders() {
  return state.data?.folders ?? [];
}

function folderNameFor(folderId) {
  return folders().find((folder) => folder.id === folderId)?.name ?? '备忘录';
}

function selectedNote() {
  return state.data?.notes.find((note) => note.id === state.selectedNoteId) ?? null;
}

function resolvedTheme() {
  const preference = state.data?.settings.theme ?? 'system';
  if (preference === 'system') {
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }
  return preference;
}

function applyTheme() {
  const preference = state.data?.settings.theme ?? 'system';
  const resolved = resolvedTheme();
  document.documentElement.dataset.theme = resolved;
  document.documentElement.style.colorScheme = resolved;
  try {
    localStorage.setItem('freenotesrs.theme', preference);
  } catch {
    // ignore storage failures
  }
}

function modifyBadge() {
  return state.platform === 'darwin' ? '⌘' : 'Ctrl';
}

function shiftBadge() {
  return state.platform === 'darwin' ? '⇧' : 'Shift';
}

function computeCounts() {
  const byFolder = {};
  let all = 0;
  let trash = 0;
  for (const note of state.data?.notes ?? []) {
    if (note.deletedAt !== null) {
      trash += 1;
      continue;
    }
    all += 1;
    byFolder[note.folderId] = (byFolder[note.folderId] ?? 0) + 1;
  }
  return { all, trash, byFolder };
}

function computeListModel() {
  const data = state.data;
  const searchActive = isSearchActive();
  const searchedResults = searchActive ? state.searchResults : null;
  const byId = new Map(data.notes.map((note) => [note.id, note]));
  const sortedActive = sortNotes(
    data.notes.filter((note) => note.deletedAt === null),
    data.settings.sortBy,
    data.settings.sortDir,
  );

  let notesForView;
  if (state.view.type === 'trash') {
    notesForView = data.notes
      .filter((note) => note.deletedAt !== null)
      .slice()
      .sort((a, b) => (b.deletedAt ?? 0) - (a.deletedAt ?? 0));
  } else if (state.view.type === 'folder') {
    notesForView = sortedActive.filter((note) => note.folderId === state.view.folderId);
  } else {
    notesForView = sortedActive;
  }

  let visibleNotes;
  let searchRows = null;
  if (searchActive) {
    searchRows = (searchedResults || [])
      .map((result) => ({ note: byId.get(result.noteId), snippet: result.snippet }))
      .filter((row) => Boolean(row.note));
    visibleNotes = searchRows.map((row) => row.note);
  } else {
    visibleNotes = notesForView;
  }

  const isSearch = searchActive;
  const isTrash = !isSearch && state.view.type === 'trash';
  const pinnedNotes = isSearch || isTrash ? [] : notesForView.filter((note) => note.pinned);
  const regularNotes = isSearch ? [] : isTrash ? notesForView : notesForView.filter((note) => !note.pinned);
  const listKind = isSearch ? 'search' : state.view.type === 'trash' ? 'trash' : state.view.type === 'folder' ? 'folder' : 'all';
  const listTitle = isSearch
    ? '搜索结果'
    : state.view.type === 'trash'
      ? '最近删除'
      : state.view.type === 'folder'
        ? folders().find((folder) => folder.id === state.view.folderId)?.name ?? '文件夹'
        : '所有备忘录';
  const showFolderNames = !isSearch && state.view.type === 'all';
  const totalCount = isSearch ? searchRows.length : pinnedNotes.length + regularNotes.length;

  return {
    data,
    isSearch,
    isTrash,
    listKind,
    listTitle,
    showFolderNames,
    pinnedNotes,
    regularNotes,
    searchRows,
    visibleNotes,
    totalCount,
    searchedResults,
  };
}

function syncSelection() {
  if (!state.data) {
    state.selectedNoteId = null;
    return;
  }
  const model = computeListModel();
  const ids = model.visibleNotes.map((note) => note.id);
  if (state.selectedNoteId && ids.includes(state.selectedNoteId)) return;
  state.selectedNoteId = ids[0] ?? null;
}

// ---------------------------------------------------------------------------
// Persistence
// ---------------------------------------------------------------------------

function scheduleSave() {
  state.saveState = 'saving';
  state.saveError = null;
  updateSaveIndicator();
  clearTimeout(saveTimer);
  const seq = ++saveSeq;
  saveTimer = setTimeout(async () => {
    const payload = state.data;
    if (!payload) return;
    try {
      const result = await invoke('save', { data: payload });
      if (seq !== saveSeq) return;
      if (result.ok) {
        state.saveState = 'saved';
        state.lastSavedAt = result.savedAt ?? Date.now();
        state.saveError = null;
      } else {
        state.saveState = 'error';
        state.saveError = result.error ?? '保存失败';
      }
    } catch (error) {
      if (seq !== saveSeq) return;
      console.error('[freenotes-rs] Failed to save notebook', error);
      state.saveState = 'error';
      state.saveError = '保存失败';
    }
    updateSaveIndicator();
  }, 450);
}

async function flushNow() {
  clearTimeout(saveTimer);
  saveSeq += 1;
  if (!state.data) return;
  try {
    const result = await invoke('flush', { data: state.data });
    if (result.ok) {
      state.saveState = 'saved';
      state.lastSavedAt = result.savedAt ?? Date.now();
      state.saveError = null;
    } else {
      state.saveState = 'error';
      state.saveError = result.error ?? '保存失败';
    }
  } catch (error) {
    console.error('[freenotes-rs] Failed to flush notebook', error);
    state.saveState = 'error';
    state.saveError = '保存失败';
  }
  updateSaveIndicator();
}

async function requestClose() {
  try {
    await flushNow();
  } finally {
    invoke('window_close').catch(() => {});
  }
}

function mutate(updater) {
  if (!state.data) return;
  state.data = updater(state.data);
  scheduleSave();
  refreshAll();
  if (isSearchActive()) scheduleSearch(180);
}

function updateNote(noteId, patch) {
  const now = Date.now();
  mutate((previous) => ({
    ...previous,
    notes: previous.notes.map((note) => {
      if (note.id !== noteId) return note;
      const touchesContent =
        (patch.title !== undefined && patch.title !== note.title) ||
        (patch.content !== undefined && patch.content !== note.content) ||
        (patch.text !== undefined && patch.text !== note.text);
      return {
        ...note,
        ...patch,
        id: note.id,
        updatedAt: touchesContent ? now : note.updatedAt,
      };
    }),
  }));
}

function updateSettings(patch) {
  mutate((previous) => ({
    ...previous,
    settings: { ...previous.settings, ...patch },
  }));
}

// ---------------------------------------------------------------------------
// Toasts
// ---------------------------------------------------------------------------

function notify(message) {
  const root = $('#toast-root');
  if (!root) return;
  root.innerHTML = `<div class="toast" role="status">${icon('check', 13, 2.4)}${esc(message)}</div>`;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    root.innerHTML = '';
  }, 2600);
}

// ---------------------------------------------------------------------------
// Menus
// ---------------------------------------------------------------------------

function closeMenu() {
  if (activeMenuCloser) {
    activeMenuCloser();
    activeMenuCloser = null;
  }
}

/** Anchor rect for a menu opened at a pointer position (right-click). */
function anchorAtPoint(x, y) {
  return { left: x, right: x, top: y, bottom: y };
}

function openMenu({ anchor, align = 'start', width = 220, label = '', items }) {
  closeMenu();
  const menuRoot = $('#menu-root');
  if (!menuRoot) return;
  const margin = 8;
  const left = Math.min(
    Math.max(margin, align === 'end' ? anchor.right - width : anchor.left),
    window.innerWidth - width - margin,
  );
  const openAbove = anchor.bottom + 310 > window.innerHeight && anchor.top > 320;
  const position = openAbove
    ? `left:${left}px;bottom:${window.innerHeight - anchor.top + 6}px;width:${width}px;`
    : `left:${left}px;top:${anchor.bottom + 6}px;width:${width}px;`;

  let itemIndex = 0;
  const parts = [];
  for (const item of items) {
    if (item.type === 'separator') {
      parts.push('<div class="menu-separator" role="separator"></div>');
      continue;
    }
    if (item.type === 'label') {
      parts.push(`<div class="menu-label">${esc(item.label)}</div>`);
      continue;
    }
    const index = itemIndex++;
    const classes = ['menu-item'];
    if (item.destructive) classes.push('is-destructive');
    parts.push(
      `<button type="button" role="${item.checked === undefined ? 'menuitem' : 'menuitemradio'}" aria-checked="${item.checked === undefined ? 'false' : String(Boolean(item.checked))}" class="${classes.join(' ')}" data-item-index="${index}" ${item.disabled ? 'disabled' : ''}>
        <span class="menu-item-icon">${item.iconHtml ?? ''}</span>
        <span class="menu-item-label">${esc(item.label)}</span>
        ${item.checked ? '<span class="menu-check">✓</span>' : ''}
        ${item.shortcut ? `<span class="menu-item-shortcut">${esc(item.shortcut)}</span>` : ''}
      </button>`,
    );
  }

  menuRoot.innerHTML = `<div class="menu-scrim"></div><div class="menu-panel" role="menu" aria-label="${esc(label)}" tabindex="-1" style="${position}">${parts.join('')}</div>`;
  const scrim = $('.menu-scrim', menuRoot);
  const panel = $('.menu-panel', menuRoot);
  const selectableItems = items.filter((item) => !item.type || item.type === 'item');

  const onKeyDown = (event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      closeMenu();
    }
  };
  const closer = () => {
    menuRoot.innerHTML = '';
    document.removeEventListener('keydown', onKeyDown, true);
  };
  scrim.addEventListener('mousedown', (event) => {
    event.preventDefault();
    event.stopPropagation();
    closeMenu();
  });
  scrim.addEventListener('contextmenu', (event) => {
    event.preventDefault();
    closeMenu();
  });
  panel.querySelectorAll('.menu-item').forEach((button) => {
    button.addEventListener('click', () => {
      const item = selectableItems[Number(button.dataset.itemIndex)];
      closeMenu();
      if (item && !item.disabled) item.onSelect?.();
    });
  });
  document.addEventListener('keydown', onKeyDown, true);
  activeMenuCloser = closer;
  panel.focus();
}

// ---------------------------------------------------------------------------
// Modals
// ---------------------------------------------------------------------------

function modalShell({ title, descriptionHtml = '', contentHtml = '', footerHtml = '', width = 420 }) {
  return `<div class="modal-scrim">
    <div class="modal-card" role="dialog" aria-modal="true" aria-labelledby="modal-title" style="width:${width}px">
      <button type="button" class="modal-close" data-action="modal-close" aria-label="关闭">${icon('x', 15, 2)}</button>
      <h2 id="modal-title" class="modal-title">${esc(title)}</h2>
      ${descriptionHtml ? `<div class="modal-description">${descriptionHtml}</div>` : ''}
      ${contentHtml ? `<div class="modal-content">${contentHtml}</div>` : ''}
      ${footerHtml ? `<div class="modal-footer">${footerHtml}</div>` : ''}
    </div>
  </div>`;
}

function normalizeLinkUrl(raw) {
  let normalized = String(raw ?? '').trim();
  if (!normalized) return { error: '请输入链接地址。' };
  if (/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(normalized)) {
    normalized = `mailto:${normalized}`;
  } else if (!/^(https?:|mailto:)/i.test(normalized)) {
    normalized = `https://${normalized}`;
  }
  if (!/^(https?:\/\/[^\s]+|mailto:[^\s]+)$/i.test(normalized)) {
    return { error: '请输入有效的网址，例如 https://example.com。' };
  }
  return { url: normalized };
}

function renderModals() {
  const modalRoot = $('#modal-root');
  if (!modalRoot) return;
  const previousScroll = modalRoot.querySelector('.modal-card')?.scrollTop ?? 0;
  let html = '';
  let focusSelector = '.modal-card button';

  if (state.folderDialog) {
    const dialog = state.folderDialog;
    const isRename = dialog.mode === 'rename';
    html = modalShell({
      title: isRename ? '重命名文件夹' : '新建文件夹',
      descriptionHtml: isRename ? '文件夹中的备忘录不会受到影响。' : '用文件夹把不同场景的备忘录分开。',
      contentHtml: `<label class="field-label" for="folder-name">文件夹名称</label>
        <input id="folder-name" class="text-field" value="${esc(state.folderDraft)}" placeholder="例如：工作" autocomplete="off" spellcheck="false" />
        ${state.folderError ? `<p class="field-error" id="folder-error">${esc(state.folderError)}</p>` : ''}`,
      footerHtml: `<button type="button" class="modal-button" data-action="modal-close">取消</button>
        <button type="button" class="modal-button modal-button-primary" data-action="folder-submit">${isRename ? '保存' : '新建'}</button>`,
    });
    focusSelector = '#folder-name';
  } else if (state.confirm && state.data) {
    const confirm = state.confirm;
    let title = '';
    let descriptionHtml = '';
    let actionLabel = '';
    if (confirm.kind === 'delete-folder') {
      const folder = folders().find((entry) => entry.id === confirm.folderId);
      const count = state.data.notes.filter((note) => note.folderId === confirm.folderId).length;
      title = `删除文件夹“${folder?.name ?? ''}”？`;
      descriptionHtml = `文件夹中的 ${count} 条备忘录会被移到“最近删除”，文件夹本身将被移除。`;
      actionLabel = '删除文件夹';
    } else if (confirm.kind === 'empty-trash') {
      const { trash } = computeCounts();
      title = '清空最近删除？';
      descriptionHtml = `最近删除中的 ${trash} 条备忘录将被永久删除，此操作无法撤销。`;
      actionLabel = '清空';
    } else {
      const note = state.data.notes.find((entry) => entry.id === confirm.noteId);
      title = '永久删除这条备忘录？';
      descriptionHtml = `“${esc(note ? displayNoteTitle(note) : '这条备忘录')}”将从这台电脑上永久删除，此操作无法撤销。`;
      actionLabel = '永久删除';
    }
    html = modalShell({
      title,
      descriptionHtml,
      footerHtml: `<button type="button" class="modal-button" data-action="modal-close">取消</button>
        <button type="button" class="modal-button modal-button-danger" data-action="confirm-accept">${actionLabel}</button>`,
    });
    focusSelector = '.modal-footer .modal-button-danger, .modal-footer .modal-button-primary, .modal-footer button';
  } else if (state.preferencesOpen && state.data) {
    const settings = state.data.settings;
    const themeChoice = (value, label, iconName) => `
      <button type="button" class="theme-choice${settings.theme === value ? ' is-active' : ''}" aria-pressed="${settings.theme === value}" data-action="set-theme" data-value="${value}">
        ${icon(iconName, 14, 2)}${label}
      </button>`;
    const fontChoice = (option) => `
      <button type="button" class="theme-choice${settings.fontFamily === option.value ? ' is-active' : ''}" aria-pressed="${settings.fontFamily === option.value}" data-action="set-font-family" data-value="${option.value}">
        ${option.label}
      </button>`;
    const shortcutRow = (label, keys) =>
      `<div><dt>${label}</dt><dd>${keys.map((key) => `<kbd>${esc(key)}</kbd>`).join('')}</dd></div>`;
    const primary = modifyBadge();
    const shift = shiftBadge();
    html = modalShell({
      title: '偏好设置',
      descriptionHtml: '所有内容都留在这台电脑上。',
      width: 540,
      contentHtml: `
        <div class="preferences-section">
          <h3>外观</h3>
          <div class="theme-segmented" role="group" aria-label="外观">
            ${themeChoice('system', '跟随系统', 'laptop')}
            ${themeChoice('light', '浅色', 'sun')}
            ${themeChoice('dark', '深色', 'moon')}
          </div>
          <div class="appearance-option">
            <span class="appearance-option-label">正文字号</span>
            <div class="theme-segmented font-size-segmented" role="group" aria-label="正文字号">
              ${FONT_SIZES.map((size) => `<button type="button" class="theme-choice${settings.fontSize === size ? ' is-active' : ''}" aria-pressed="${settings.fontSize === size}" data-action="set-font-size" data-value="${size}">${size}px</button>`).join('')}
            </div>
          </div>
          <div class="appearance-option">
            <span class="appearance-option-label">正文字体</span>
            <div class="theme-segmented" role="group" aria-label="正文字体">
              ${FONT_FAMILIES.map(fontChoice).join('')}
            </div>
          </div>
        </div>
        <div class="preferences-section">
          <h3>本地存储</h3>
          <div class="storage-card">
            <div class="storage-card-heading">
              ${icon('hard-drive', 16, 1.8)}
              <div>
                <strong>备忘录数据</strong>
                <span>仅保存在本机，不会上传到任何服务器</span>
              </div>
            </div>
            <code title="${esc(state.dataPath)}">${esc(state.dataPath || '正在读取…')}</code>
            <div class="storage-actions">
              <button type="button" class="text-action" data-action="show-data-folder">${icon('folder-closed', 13, 1.9)}在文件管理器中显示</button>
              <button type="button" class="text-action" data-action="export-backup">${icon('download', 13, 1.9)}导出完整备份…</button>
              <button type="button" class="text-action" data-action="restore-backup">${icon('upload', 13, 1.9)}从备份恢复…</button>
            </div>
          </div>
        </div>
        <div class="preferences-section">
          <h3>${icon('keyboard', 13, 1.9)} 快捷键</h3>
          <dl class="shortcut-list">
            ${shortcutRow('新建备忘录', [primary, 'N'])}
            ${shortcutRow('新建文件夹', [primary, shift, 'N'])}
            ${shortcutRow('全文搜索', [primary, 'F'])}
            ${shortcutRow('添加链接', [primary, 'K'])}
            ${shortcutRow('粗体 / 斜体 / 下划线', [primary, 'B', 'I', 'U'])}
            ${shortcutRow('偏好设置', [primary, ','])}
            ${shortcutRow('关闭窗口', [primary, 'W'])}
          </dl>
        </div>
        <div class="preferences-about">
          <span>FreeNotes RS · Rust + Tauri</span>
          <span>版本 ${esc(state.version)}</span>
        </div>`,
      footerHtml: `<button type="button" class="modal-button modal-button-primary" data-action="prefs-done">完成</button>`,
    });
    focusSelector = '.modal-content button, .modal-footer button';
  } else if (state.linkDialog) {
    const dialog = state.linkDialog;
    html = modalShell({
      title: dialog.hasSelection ? '编辑链接' : '插入链接',
      descriptionHtml: `使用 ${state.platform === 'darwin' ? 'Command' : 'Ctrl'} + 单击可以在浏览器中打开链接。`,
      contentHtml: `<label class="field-label" for="link-url">链接地址</label>
        <input id="link-url" class="text-field" value="${esc(dialog.url)}" placeholder="https://example.com" spellcheck="false" autocomplete="off" />
        ${
          !dialog.hasSelection
            ? `<label class="field-label field-label-spaced" for="link-label">显示文字</label>
               <input id="link-label" class="text-field" value="${esc(dialog.label)}" placeholder="留空则使用链接地址" autocomplete="off" />`
            : ''
        }
        ${dialog.error ? `<p class="field-error" id="link-error">${esc(dialog.error)}</p>` : ''}`,
      footerHtml: `<button type="button" class="modal-button" data-action="modal-close">取消</button>
        ${dialog.inLink ? '<button type="button" class="modal-button danger-text" data-action="link-remove">移除链接</button>' : ''}
        <button type="button" class="modal-button modal-button-primary" data-action="link-apply">完成</button>`,
    });
    focusSelector = '#link-url';
  }

  modalRoot.innerHTML = html;
  const card = modalRoot.querySelector('.modal-card');
  if (card) card.scrollTop = previousScroll;
  if (html) {
    bindModalInputs();
    const target = modalRoot.querySelector(focusSelector);
    target?.focus?.();
    if (focusSelector === '#folder-name' && target) {
      const length = target.value.length;
      try {
        target.setSelectionRange(length, length);
      } catch {
        // ignore
      }
    }
  }
}

function bindModalInputs() {
  const modalRoot = $('#modal-root');
  if (!modalRoot) return;
  const scrim = modalRoot.querySelector('.modal-scrim');
  scrim?.addEventListener('mousedown', (event) => {
    if (event.target === event.currentTarget) closeModal();
  });

  const folderInput = $('#folder-name', modalRoot);
  if (folderInput) {
    folderInput.addEventListener('input', () => {
      state.folderDraft = folderInput.value;
      if (state.folderError) {
        state.folderError = '';
        $('#folder-error', modalRoot)?.remove();
      }
    });
    folderInput.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        submitFolderDialog();
      }
    });
  }

  const linkUrl = $('#link-url', modalRoot);
  if (linkUrl) {
    linkUrl.addEventListener('input', () => {
      state.linkDialog.url = linkUrl.value;
      if (state.linkDialog.error) {
        state.linkDialog.error = '';
        $('#link-error', modalRoot)?.remove();
      }
    });
    linkUrl.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        applyLinkDialog();
      }
    });
  }
  const linkLabel = $('#link-label', modalRoot);
  if (linkLabel) {
    linkLabel.addEventListener('input', () => {
      state.linkDialog.label = linkLabel.value;
    });
    linkLabel.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        applyLinkDialog();
      }
    });
  }
}

function closeModal() {
  state.folderDialog = null;
  state.folderError = '';
  state.confirm = null;
  state.preferencesOpen = false;
  state.linkDialog = null;
  renderModals();
}

function hasOpenModal() {
  return Boolean(state.folderDialog || state.confirm || state.preferencesOpen || state.linkDialog);
}

function openNewFolderDialog() {
  state.folderDraft = '';
  state.folderError = '';
  state.folderDialog = { mode: 'create' };
  state.confirm = null;
  state.preferencesOpen = false;
  state.linkDialog = null;
  renderModals();
}

function openRenameFolderDialog(folder) {
  state.folderDraft = folder.name;
  state.folderError = '';
  state.folderDialog = { mode: 'rename', folderId: folder.id };
  state.confirm = null;
  state.preferencesOpen = false;
  state.linkDialog = null;
  renderModals();
}

function openConfirm(confirm) {
  state.confirm = confirm;
  state.folderDialog = null;
  state.preferencesOpen = false;
  state.linkDialog = null;
  renderModals();
}

function openPreferences() {
  state.preferencesOpen = true;
  state.folderDialog = null;
  state.confirm = null;
  state.linkDialog = null;
  renderModals();
}

function showFolderError() {
  const modalRoot = $('#modal-root');
  if (!modalRoot) return;
  let errorEl = $('#folder-error', modalRoot);
  if (!state.folderError) {
    errorEl?.remove();
    return;
  }
  if (!errorEl) {
    errorEl = document.createElement('p');
    errorEl.className = 'field-error';
    errorEl.id = 'folder-error';
    const content = modalRoot.querySelector('.modal-content');
    content?.appendChild(errorEl);
  }
  errorEl.textContent = state.folderError;
}

function submitFolderDialog() {
  const dialog = state.folderDialog;
  if (!dialog || !state.data) return;
  const name = String(state.folderDraft ?? '').trim();
  if (!name) {
    state.folderError = '请输入文件夹名称。';
    showFolderError();
    return;
  }
  const targetId = dialog.mode === 'rename' ? dialog.folderId : null;
  const duplicate = state.data.folders.some(
    (folder) => folder.id !== targetId && folder.name.toLocaleLowerCase() === name.toLocaleLowerCase(),
  );
  if (duplicate) {
    state.folderError = '已经有同名文件夹了。';
    showFolderError();
    return;
  }
  if (dialog.mode === 'create') {
    const folder = { id: uuid(), name, createdAt: Date.now() };
    state.folderDialog = null;
    state.view = { type: 'folder', folderId: folder.id };
    clearSearchSilently();
    mutate((previous) => ({ ...previous, folders: [...previous.folders, folder] }));
    notify('已创建文件夹');
  } else {
    state.folderDialog = null;
    mutate((previous) => ({
      ...previous,
      folders: previous.folders.map((folder) => (folder.id === dialog.folderId ? { ...folder, name } : folder)),
    }));
    notify('文件夹已重命名');
  }
}

function acceptConfirm() {
  const confirm = state.confirm;
  if (!confirm || !state.data) return;
  if (confirm.kind === 'delete-folder') {
    const folder = folders().find((entry) => entry.id === confirm.folderId);
    if (!folder) {
      state.confirm = null;
      renderModals();
      return;
    }
    if (state.data.folders.length <= 1) {
      state.confirm = null;
      notify('至少需要保留一个文件夹');
      renderModals();
      return;
    }
    const fallback = state.data.folders.find((entry) => entry.id !== folder.id);
    const now = Date.now();
    if (state.view.type === 'folder' && state.view.folderId === folder.id) state.view = { type: 'all' };
    clearSearchSilently();
    state.confirm = null;
    mutate((previous) => ({
      ...previous,
      folders: previous.folders.filter((entry) => entry.id !== folder.id),
      notes: previous.notes.map((note) =>
        note.folderId === folder.id
          ? { ...note, folderId: fallback?.id ?? note.folderId, deletedAt: note.deletedAt ?? now }
          : note,
      ),
    }));
    notify('文件夹已删除，备忘录已移到最近删除');
  } else if (confirm.kind === 'empty-trash') {
    state.confirm = null;
    mutate((previous) => ({
      ...previous,
      notes: previous.notes.filter((note) => note.deletedAt === null),
    }));
    notify('最近删除已清空');
  } else if (confirm.kind === 'delete-note') {
    const { noteId } = confirm;
    state.confirm = null;
    mutate((previous) => ({
      ...previous,
      notes: previous.notes.filter((note) => note.id !== noteId),
    }));
    notify('已永久删除备忘录');
  }
}

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

function clearSearchSilently() {
  state.searchQuery = '';
  state.searchResults = null;
  state.searchTokens = [];
  searchSeq += 1;
  clearTimeout(searchTimer);
  if (searchInput) searchInput.value = '';
}

function clearSearch() {
  clearSearchSilently();
  refreshAll();
  applyEditorHighlights();
  searchInput?.focus();
}

function scheduleSearch(delay) {
  clearTimeout(searchTimer);
  const seq = ++searchSeq;
  searchTimer = setTimeout(async () => {
    const query = state.searchQuery;
    if (!state.data || !query.trim()) return;
    try {
      const response = await invoke('search', { query, notes: state.data.notes });
      if (seq !== searchSeq || state.searchQuery !== query) return;
      state.searchTokens = response.tokens || [];
      state.searchResults = (response.results || []).map((result) => ({
        noteId: result.noteId,
        score: result.score,
        matchedTitle: result.matchedTitle,
        snippet: result.snippet,
      }));
    } catch (error) {
      console.error('[freenotes-rs] Search failed', error);
      if (seq !== searchSeq) return;
      state.searchResults = [];
      state.searchTokens = [];
    }
    if (seq !== searchSeq) return;
    refreshAll();
    applyEditorHighlights();
  }, delay);
}

function onSearchQueryChanged() {
  const active = isSearchActive();
  if (!active) {
    clearSearchSilently();
    refreshAll();
    applyEditorHighlights();
    return;
  }
  updateTitleBar();
  scheduleSearch(40);
}

function applyEditorHighlights() {
  if (!editorController) return;
  editorController.setSearchHighlights(isSearchActive() ? state.searchTokens : []);
}

// ---------------------------------------------------------------------------
// Render: shell, titlebar, sidebar
// ---------------------------------------------------------------------------

function buildShell() {
  const root = $('#root');
  root.innerHTML = `
    <div class="app-shell" id="app-shell">
      <header class="titlebar" id="titlebar">
        <div class="titlebar-left">
          <div class="traffic-lights" aria-label="窗口控制">
            <button type="button" class="traffic-light traffic-light-close" data-action="win-close" aria-label="关闭窗口" title="关闭">${icon('x', 8, 3)}</button>
            <button type="button" class="traffic-light traffic-light-minimize" data-action="win-min" aria-label="最小化窗口" title="最小化">${icon('minus', 8, 3)}</button>
            <button type="button" class="traffic-light traffic-light-zoom" data-action="win-max" aria-label="最大化窗口" title="缩放">${icon('plus', 8, 3)}</button>
          </div>
          <button type="button" class="chrome-button sidebar-toggle no-drag" id="sidebar-toggle" data-action="toggle-sidebar" aria-label="隐藏文件夹边栏" title="隐藏边栏">${icon('panel-left-close', 16, 1.9)}</button>
          <div class="app-wordmark" aria-hidden="true">备忘录</div>
        </div>
        <div class="titlebar-drag-region" id="drag-region"></div>
        <div class="search-field no-drag" id="search-field">
          ${icon('search', 14, 2.2, 'search-icon')}
          <input id="search-input" type="search" placeholder="搜索所有备忘录" aria-label="全文搜索所有备忘录" spellcheck="false" autocomplete="off" />
          <button type="button" class="search-clear" id="search-clear" data-action="search-clear" aria-label="清除搜索" hidden>${icon('x', 12, 2.4)}</button>
          <kbd class="search-shortcut" id="search-shortcut">${modifyBadge()} F</kbd>
          <span class="search-result-count" id="search-count" aria-live="polite" hidden></span>
        </div>
      </header>
      <div class="app-body">
        <aside class="sidebar" id="sidebar" aria-label="侧栏"></aside>
        <section class="note-list-pane" id="note-list-pane" aria-label="备忘录列表"></section>
        <section class="editor-pane" id="editor-pane" aria-label="备忘录编辑区"></section>
      </div>
    </div>`;

  shellEl = $('#app-shell');
  titlebar = $('#titlebar');
  sidebarEl = $('#sidebar');
  noteListPane = $('#note-list-pane');
  editorPane = $('#editor-pane');
  searchField = $('#search-field');
  searchInput = $('#search-input');
  searchClearBtn = $('#search-clear');
  searchShortcutKbd = $('#search-shortcut');
  searchCountBadge = $('#search-count');
  sidebarToggleBtn = $('#sidebar-toggle');
}

function updateTitleBar() {
  if (!searchField) return;
  const hasQuery = isSearchActive();
  searchField.classList.toggle('has-query', hasQuery);
  searchClearBtn.hidden = !hasQuery;
  searchShortcutKbd.hidden = hasQuery;
  const showCount = hasQuery && Array.isArray(state.searchResults);
  searchCountBadge.hidden = !showCount;
  searchCountBadge.textContent = showCount ? String(state.searchResults.length) : '';
  if (sidebarToggleBtn) {
    sidebarToggleBtn.innerHTML = icon(state.sidebarVisible ? 'panel-left-close' : 'panel-left-open', 16, 1.9);
    sidebarToggleBtn.title = state.sidebarVisible ? '隐藏边栏' : '显示边栏';
    sidebarToggleBtn.setAttribute('aria-label', state.sidebarVisible ? '隐藏文件夹边栏' : '显示文件夹边栏');
  }
}

function applyShellAppearance() {
  if (!shellEl || !state.data) return;
  const settings = state.data.settings;
  shellEl.className = `app-shell editor-font-${settings.fontFamily}`;
  shellEl.style.setProperty('--editor-font-size', `${settings.fontSize}px`);
}

function renderSidebar() {
  if (!sidebarEl || !state.data) return;
  sidebarEl.hidden = !state.sidebarVisible;
  if (!state.sidebarVisible) {
    sidebarEl.innerHTML = '';
    return;
  }
  const counts = computeCounts();
  const view = state.view;
  const theme = resolvedTheme();
  const mod = modifyBadge();
  const shift = shiftBadge();
  const isAllActive = view.type === 'all';
  const isTrashActive = view.type === 'trash';

  const folderRows = folders()
    .map((folder) => {
      const active = view.type === 'folder' && view.folderId === folder.id;
      return `<div class="sidebar-folder${active ? ' is-active' : ''}" data-folder-id="${esc(folder.id)}">
        <button type="button" class="sidebar-row folder-select" data-action="select-view" data-view="folder" data-folder-id="${esc(folder.id)}">
          ${icon('folder-closed', 16, 1.8, 'sidebar-icon folder-icon')}
          <span class="sidebar-row-label">${esc(folder.name)}</span>
          <span class="sidebar-row-count">${counts.byFolder[folder.id] ?? 0}</span>
        </button>
        <button type="button" class="folder-more" data-action="folder-menu" data-folder-id="${esc(folder.id)}" aria-label="管理文件夹 ${esc(folder.name)}">${icon('ellipsis', 15, 1.9)}</button>
      </div>`;
    })
    .join('');

  sidebarEl.innerHTML = `
    <div class="sidebar-scroll">
      <nav aria-label="备忘录导航">
        <button type="button" class="sidebar-row${isAllActive ? ' is-active' : ''}" data-action="select-view" data-view="all">
          ${icon('notebook-text', 16, 1.9, 'sidebar-icon smart-icon')}
          <span class="sidebar-row-label">所有备忘录</span>
          <span class="sidebar-row-count">${counts.all}</span>
        </button>
        <div class="sidebar-section-header">
          <span>文件夹</span>
          <button type="button" class="sidebar-add-button" data-action="new-folder" aria-label="新建文件夹" title="新建文件夹 (${mod}+${shift}+N)">${icon('plus', 14, 2.4)}</button>
        </div>
        <div class="folder-list">${folderRows}</div>
      </nav>
    </div>
    <div class="sidebar-lower">
      <div class="sidebar-trash${isTrashActive ? ' is-active' : ''}">
        <button type="button" class="sidebar-row" data-action="select-view" data-view="trash">
          ${icon('trash-2', 16, 1.8, 'sidebar-icon')}
          <span class="sidebar-row-label">最近删除</span>
          <span class="sidebar-row-count">${counts.trash}</span>
        </button>
      </div>
      <div class="sidebar-footer">
        <button type="button" class="sidebar-footer-button storage-label" data-action="open-preferences" title="查看存储位置与快捷键">
          ${icon('hard-drive', 13, 1.9)}<span>仅存储在本机</span>
        </button>
        <button type="button" class="sidebar-footer-button theme-toggle" data-action="toggle-theme" aria-label="${theme === 'dark' ? '切换到浅色外观' : '切换到深色外观'}" title="${theme === 'dark' ? '浅色外观' : '深色外观'}">
          ${icon(theme === 'dark' ? 'sun' : 'moon', 14, 1.9)}
        </button>
      </div>
    </div>`;
}

// ---------------------------------------------------------------------------
// Render: note list
// ---------------------------------------------------------------------------

function noteRowHtml(note, { selected, isTrash, folderName, showFolder, searchSnippet, highlightTermsList }) {
  const titleHtml = searchSnippet !== undefined
    ? highlightHtml(displayNoteTitle(note), highlightTermsList)
    : esc(displayNoteTitle(note));
  const previewHtml = searchSnippet !== undefined
    ? highlightHtml(searchSnippet, highlightTermsList)
    : esc(getNotePreview(note));
  const dateLabel = formatListDate(isTrash ? note.deletedAt ?? note.updatedAt : note.updatedAt);
  const draggable = !isTrash;
  const metaParts = [];
  if (searchSnippet !== undefined) {
    metaParts.push(`${icon('folder-closed', 11, 1.8)}<span>${esc(folderName ?? '备忘录')}</span>`);
    if (note.pinned) {
      metaParts.push(`<span class="meta-dot">·</span>${icon('pin', 10, 2)}<span>已置顶</span>`);
    }
  } else if (showFolder && folderName) {
    metaParts.push(`${icon('folder-closed', 11, 1.8)}<span>${esc(folderName)}</span>`);
  }
  return `<div class="note-row${selected ? ' is-selected' : ''}" role="button" tabIndex="${selected ? 0 : -1}" aria-current="${selected}" data-note-id="${esc(note.id)}" draggable="${draggable}">
    <div class="note-row-topline">
      <span class="note-row-title">${titleHtml}</span>
      <span class="note-row-date">${esc(dateLabel)}</span>
    </div>
    <p class="note-row-preview">${previewHtml}</p>
    ${metaParts.length ? `<div class="note-row-meta">${metaParts.join('')}</div>` : ''}
  </div>`;
}

function emptyListHtml(kind, title, description, actionHtml = '') {
  const iconName = kind === 'search' ? 'search-x' : kind === 'trash' ? 'trash-2' : 'inbox';
  return `<div class="empty-list">
    <div class="empty-list-icon">${icon(iconName, 24, 1.5)}</div>
    <h2>${esc(title)}</h2>
    <p>${esc(description)}</p>
    ${actionHtml}
  </div>`;
}

function renderNoteList() {
  if (!noteListPane || !state.data) return;
  const model = computeListModel();
  const terms = isSearchActive() ? state.searchTokens : [];
  const folderNames = {};
  for (const folder of folders()) folderNames[folder.id] = folder.name;
  const settings = state.data.settings;
  const mod = modifyBadge();

  const subtitle = model.isSearch
    ? model.totalCount > 0
      ? `在所有备忘录中找到 ${model.totalCount} 条`
      : '试试其他关键词'
    : `${model.totalCount} 条备忘录`;

  let scrollBody;
  if (model.isSearch) {
    if (model.totalCount === 0) {
      scrollBody = emptyListHtml('search', '没有找到结果', '换一个关键词，或尝试更短的词组。');
    } else {
      scrollBody = `<div class="note-list">${model.searchRows
        .map((row) =>
          noteRowHtml(row.note, {
            selected: state.selectedNoteId === row.note.id,
            isTrash: false,
            folderName: folderNames[row.note.folderId],
            showFolder: false,
            searchSnippet: row.snippet,
            highlightTermsList: terms,
          }),
        )
        .join('')}</div>`;
    }
  } else if (model.totalCount === 0) {
    scrollBody = model.isTrash
      ? emptyListHtml('trash', '最近删除是空的', '移到这里的备忘录会一直保留，直到你永久删除它们。')
      : emptyListHtml(
          'notes',
          '暂无备忘录',
          '记录一个想法，或者刚才发生的一件小事。',
          `<button type="button" class="empty-action" data-action="empty-new-note">${icon('notebook-pen', 14, 1.9)}新建备忘录</button>`,
        );
  } else {
    const rowFor = (note) =>
      noteRowHtml(note, {
        selected: state.selectedNoteId === note.id,
        isTrash: model.isTrash,
        folderName: folderNames[note.folderId],
        showFolder: model.showFolderNames,
      });
    let listHtml = '';
    if (model.pinnedNotes.length > 0) {
      listHtml += `<div class="list-section-label">${icon('pin', 11, 2.1)}置顶</div>`;
      listHtml += model.pinnedNotes.map(rowFor).join('');
      if (model.regularNotes.length > 0) listHtml += '<div class="list-section-label other-label">其他</div>';
    }
    listHtml += model.regularNotes.map(rowFor).join('');
    scrollBody = `<div class="note-list">${listHtml}</div>`;
  }

  const previousScroll = noteListPane.querySelector('.note-list-scroll')?.scrollTop ?? 0;

  noteListPane.className = `note-list-pane kind-${model.listKind}`;
  noteListPane.innerHTML = `
    <header class="note-list-header">
      <div class="note-list-heading">
        <h1>${esc(model.listTitle)}</h1>
        <p>${esc(subtitle)}</p>
      </div>
      <div class="note-list-actions">
        ${
          model.isTrash && computeCounts().trash > 0
            ? `<button type="button" class="text-action danger-text" data-action="empty-trash">${icon('trash-2', 13, 1.9)}清空</button>`
            : ''
        }
        ${
          !model.isTrash && !model.isSearch
            ? `<button type="button" class="chrome-button" data-action="sort-menu" aria-label="排序方式" title="排序方式">${icon(settings.sortDir === 'asc' ? 'arrow-up-wide-narrow' : 'arrow-down-wide-narrow', 16, 1.9)}</button>`
            : ''
        }
        ${
          !model.isTrash
            ? `<button type="button" class="chrome-button compose-button" data-action="new-note" aria-label="新建备忘录" title="新建备忘录 (${mod}+N)">${icon('notebook-pen', 17, 1.9)}</button>`
            : ''
        }
      </div>
    </header>
    <div class="note-list-scroll">${scrollBody}</div>`;

  const newScroll = noteListPane.querySelector('.note-list-scroll');
  if (newScroll) newScroll.scrollTop = previousScroll;
}

// ---------------------------------------------------------------------------
// Render: editor pane
// ---------------------------------------------------------------------------

function formatToolbarHtml() {
  const mod = modifyBadge();
  const fmtButton = (fmt, iconName, label, size = 15, stroke = 2, extraClass = '') =>
    `<button type="button" class="format-button${extraClass ? ` ${extraClass}` : ''}" data-action="fmt" data-fmt="${fmt}" aria-label="${esc(label)}" aria-pressed="false" title="${esc(label)}">${icon(iconName, size, stroke)}</button>`;
  return `<div class="format-toolbar" role="toolbar" aria-label="文本格式">
    <button type="button" class="style-picker" data-action="style-menu" aria-label="段落样式" aria-haspopup="menu">
      <span class="style-picker-label">正文</span>${icon('chevron-down', 11, 2.2)}
    </button>
    <span class="toolbar-divider" aria-hidden="true"></span>
    ${fmtButton('bold', 'bold', `粗体 (${mod}+B)`, 15, 2.2)}
    ${fmtButton('italic', 'italic', `斜体 (${mod}+I)`, 15, 2.2)}
    ${fmtButton('underline', 'underline', `下划线 (${mod}+U)`, 15, 2.1)}
    ${fmtButton('strike', 'strikethrough', '删除线', 15, 2)}
    ${fmtButton('highlight', 'highlighter', '高亮', 15, 1.9, 'optional-tool')}
    <span class="toolbar-divider" aria-hidden="true"></span>
    ${fmtButton('bulletList', 'list', '项目符号列表', 16, 1.9)}
    ${fmtButton('orderedList', 'list-ordered', '编号列表', 16, 1.9)}
    ${fmtButton('taskList', 'list-checks', '待办清单', 16, 1.9)}
    ${fmtButton('blockquote', 'quote', '引用', 15, 1.9, 'optional-tool')}
    <span class="toolbar-divider optional-tool" aria-hidden="true"></span>
    <button type="button" class="format-button optional-tool" data-action="open-link" data-fmt="link" aria-label="添加链接 (${mod}+K)" aria-pressed="false" title="添加链接 (${mod}+K)">${icon('link-2', 15, 1.9)}</button>
    <button type="button" class="format-button optional-tool" data-action="insert-image" aria-label="插入图片" title="插入图片">${icon('image-plus', 15, 1.9)}</button>
    <button type="button" class="format-button optional-tool" data-action="table-menu" data-fmt="inTable" aria-label="插入表格" aria-pressed="false" title="插入表格">${icon('table-2', 15, 1.9)}</button>
    <button type="button" class="format-button compact-only" data-action="overflow-menu" aria-label="更多格式和插入选项" title="更多格式">${icon('ellipsis', 16, 2)}</button>
  </div>`;
}

function metaHtml(note, folderName) {
  const dateText =
    note.deletedAt !== null ? `删除于 ${formatFullDate(note.deletedAt)}` : `编辑于 ${formatFullDate(note.updatedAt)}`;
  return `<span>${esc(dateText)}</span>
    <span class="note-meta-separator">·</span>
    <span class="note-meta-folder">${icon('folder-closed', 11, 1.9)}${esc(folderName)}</span>`;
}

function saveLabelText(note) {
  if (note?.deletedAt !== null) return '只读 · 已移入最近删除';
  if (state.saveState === 'saving') return '正在保存…';
  if (state.saveState === 'error') return '保存失败';
  return state.lastSavedAt ? `已保存 ${formatClock(state.lastSavedAt)}` : '已保存';
}

function saveIndicatorHtml(note) {
  const stateClass = state.saveState === 'saving' ? 'saving' : state.saveState === 'error' ? 'error' : 'saved';
  const iconHtml =
    stateClass === 'saving'
      ? icon('loader-circle', 11, 2, 'spin')
      : stateClass === 'error'
        ? icon('triangle-alert', 11, 2)
        : icon('check', 11, 2.6);
  const title = state.saveError ?? '所有更改都会自动保存到本机';
  return `<span class="save-indicator save-${stateClass}" id="save-indicator" title="${esc(title)}" aria-live="polite">${iconHtml}${esc(saveLabelText(note))}</span>`;
}

function statusbarHtml(note) {
  return `${saveIndicatorHtml(note)}
    <span class="statusbar-right">
      <span>${countWords(note.text)} 字</span>
      <span class="statusbar-divider">/</span>
      <span>${String(note.text ?? '').length} 字符</span>
    </span>`;
}

function buildEditorHtml(note) {
  const isTrash = note.deletedAt !== null;
  const folderName = folderNameFor(note.folderId);
  return `
    <div class="editor-topbar">
      ${
        isTrash
          ? `<div class="trash-toolbar-label">${icon('trash-2', 14, 1.8)}<span>最近删除</span></div>`
          : formatToolbarHtml()
      }
      <div class="editor-actions">
        ${
          isTrash
            ? `<button type="button" class="text-action restore-action" data-action="note-restore" title="将备忘录恢复到原文件夹">${icon('rotate-ccw', 14, 1.9)}恢复</button>
               <button type="button" class="text-action danger-text" data-action="note-delete-forever">${icon('trash-2', 14, 1.9)}永久删除</button>`
            : `<button type="button" class="chrome-button editor-action${note.pinned ? ' is-active' : ''}" data-action="note-pin" aria-label="${note.pinned ? '取消置顶' : '置顶'}" title="${note.pinned ? '取消置顶' : '置顶'}">${icon('pin', 16, 1.9)}</button>
               <button type="button" class="chrome-button editor-action" data-action="note-trash" aria-label="移到最近删除" title="移到最近删除">${icon('trash-2', 16, 1.8)}</button>
               <button type="button" class="chrome-button editor-action" data-action="note-more" aria-label="更多操作" title="更多操作">${icon('ellipsis', 17, 2)}</button>`
        }
      </div>
    </div>
    <div class="editor-scroll">
      <article class="note-paper">
        <div class="note-meta">${metaHtml(note, folderName)}</div>
        <textarea class="note-title-input" placeholder="标题" rows="1" spellcheck="true" aria-label="备忘录标题" ${isTrash ? 'readonly' : ''}></textarea>
        <div class="editor-body">
          <div class="notes-prosemirror" contenteditable="${isTrash ? 'false' : 'true'}" spellcheck="true" aria-label="备忘录正文" aria-multiline="true" role="textbox" data-placeholder="开始书写…"></div>
        </div>
      </article>
    </div>
    <footer class="editor-statusbar">${statusbarHtml(note)}</footer>
    <input type="file" accept="image/png,image/jpeg,image/webp,image/gif,image/avif" class="visually-hidden" aria-label="选择图片" />`;
}

function destroyEditor() {
  if (editorController) {
    editorController.destroy();
    editorController = null;
  }
  state.editingNoteId = null;
  state.editingEditable = true;
}

function autoGrowTitle() {
  const titleEl = editorPane?.querySelector('.note-title-input');
  if (!titleEl) return;
  titleEl.style.height = 'auto';
  titleEl.style.height = `${titleEl.scrollHeight}px`;
}

function updateSaveIndicator() {
  const note = selectedNote();
  const indicator = editorPane?.querySelector('#save-indicator');
  if (!indicator || !note) return;
  const wrapper = document.createElement('div');
  wrapper.innerHTML = saveIndicatorHtml(note);
  const next = wrapper.firstElementChild;
  if (next) indicator.replaceWith(next);
}

function updateStatusbar(note) {
  const footer = editorPane?.querySelector('.editor-statusbar');
  if (!footer) return;
  footer.innerHTML = statusbarHtml(note);
}

function updateToolbarState() {
  const pane = editorPane;
  if (!pane || !editorController) return;
  const fmt = editorController.getFormatState();
  pane.querySelectorAll('.format-button[data-fmt]').forEach((button) => {
    const key = button.dataset.fmt;
    const active = Boolean(fmt[key]);
    button.classList.toggle('is-active', active);
    button.setAttribute('aria-pressed', String(active));
  });
  const linkButton = pane.querySelector('[data-action="open-link"]');
  if (linkButton) {
    const mod = modifyBadge();
    const label = fmt.link ? `编辑链接 (${mod}+K)` : `添加链接 (${mod}+K)`;
    linkButton.title = label;
    linkButton.setAttribute('aria-label', label);
  }
  const tableButton = pane.querySelector('[data-action="table-menu"]');
  if (tableButton) {
    const label = fmt.inTable ? '表格选项' : '插入表格';
    tableButton.title = label;
    tableButton.setAttribute('aria-label', label);
  }
  const styleLabel = fmt.codeBlock
    ? '等宽'
    : fmt.heading1
      ? '标题'
      : fmt.heading2
        ? '小标题'
        : fmt.heading3
          ? '标题 3'
          : '正文';
  const stylePickerLabel = pane.querySelector('.style-picker-label');
  if (stylePickerLabel) stylePickerLabel.textContent = styleLabel;
}

function updateEditorChrome(note) {
  if (!editorPane || state.editingNoteId !== note.id) return;
  const folderName = folderNameFor(note.folderId);
  const meta = editorPane.querySelector('.note-meta');
  if (meta) meta.innerHTML = metaHtml(note, folderName);
  updateStatusbar(note);
  const pinButton = editorPane.querySelector('[data-action="note-pin"]');
  if (pinButton) {
    pinButton.classList.toggle('is-active', note.pinned);
    const label = note.pinned ? '取消置顶' : '置顶';
    pinButton.title = label;
    pinButton.setAttribute('aria-label', label);
  }
  const titleEl = editorPane.querySelector('.note-title-input');
  if (titleEl && document.activeElement !== titleEl && titleEl.value !== note.title) {
    titleEl.value = note.title;
  }
  autoGrowTitle();
}

function renderEditor() {
  if (!editorPane) return;
  const note = selectedNote();
  if (!note) {
    destroyEditor();
    editorPane.className = 'editor-pane is-empty';
    editorPane.innerHTML = `<div class="editor-empty">
      <div class="editor-empty-art">${icon('notebook-pen', 34, 1.35)}</div>
      <h2>选一条备忘录，或者写下新的想法</h2>
      <p>你的文字只保存在这台电脑上，并且随时可以全文搜索。</p>
      <button type="button" class="empty-action" data-action="empty-new-note">${icon('notebook-pen', 14, 1.9)}新建备忘录</button>
      <kbd class="empty-shortcut">${modifyBadge()} N</kbd>
    </div>`;
    return;
  }

  const isTrash = note.deletedAt !== null;
  const nowEditable = !isTrash;
  if (state.editingNoteId === note.id && editorController && state.editingEditable === nowEditable) {
    updateEditorChrome(note);
    return;
  }

  destroyEditor();
  editorPane.className = `editor-pane${isTrash ? ' is-trash' : ''}`;
  editorPane.innerHTML = buildEditorHtml(note);
  state.editingNoteId = note.id;
  state.editingEditable = nowEditable;

  const titleEl = editorPane.querySelector('.note-title-input');
  if (titleEl) titleEl.value = note.title;
  autoGrowTitle();

  const rootEl = editorPane.querySelector('.notes-prosemirror');
  editorController = createEditor(rootEl, {
    assetBase: state.assetBase,
    editable: nowEditable,
    initialContent: note.content || '',
    onChange: (html, text) => {
      const current = selectedNote();
      if (!current || current.id !== note.id || current.deletedAt !== null) return;
      if (current.content === html && current.text === text) return;
      updateNote(note.id, { content: html, text });
    },
    onSaveImage: handleEditorImage,
    onNotify: notify,
    onOpenExternal: (url) => {
      invoke('open_external', { url }).catch(() => {});
    },
  });

  editorController.setSearchHighlights(isSearchActive() ? state.searchTokens : []);
  updateToolbarState();

  if (nowEditable && !note.title.trim() && !note.text.trim()) {
    requestAnimationFrame(() => {
      if (state.editingNoteId === note.id) titleEl?.focus();
    });
  }
}

function refreshAll() {
  if (!state.data) return;
  applyTheme();
  applyShellAppearance();
  syncSelection();
  renderSidebar();
  renderNoteList();
  renderEditor();
  updateTitleBar();
  renderModals();
}

// ---------------------------------------------------------------------------
// Editor integration: toolbar menus, links, images
// ---------------------------------------------------------------------------

function withEditorSelection(fn) {
  const editor = editorController;
  if (!editor) return;
  editor.restoreSelection();
  fn(editor);
  updateToolbarState();
}

function runFormat(fmt) {
  const editor = editorController;
  if (!editor) return;
  switch (fmt) {
    case 'bold':
      editor.toggleBold();
      break;
    case 'italic':
      editor.toggleItalic();
      break;
    case 'underline':
      editor.toggleUnderline();
      break;
    case 'strike':
      editor.toggleStrike();
      break;
    case 'highlight':
      editor.toggleHighlight();
      break;
    case 'bulletList':
      editor.toggleBulletList();
      break;
    case 'orderedList':
      editor.toggleOrderedList();
      break;
    case 'taskList':
      editor.toggleTaskList();
      break;
    case 'blockquote':
      editor.toggleBlockquote();
      break;
    default:
      break;
  }
  updateToolbarState();
}

function openStyleMenu(anchor) {
  const editor = editorController;
  if (!editor) return;
  editor.saveSelection();
  const fmt = editor.getFormatState();
  const apply = (fn) => () =>
    withEditorSelection((ed) => {
      fn(ed);
    });
  openMenu({
    anchor,
    width: 196,
    label: '段落样式',
    items: [
      {
        iconHtml: '<span class="style-glyph style-glyph-h1">H1</span>',
        label: '标题',
        checked: fmt.heading1,
        onSelect: apply((ed) => ed.setHeading(1)),
      },
      {
        iconHtml: '<span class="style-glyph">H2</span>',
        label: '小标题',
        checked: fmt.heading2,
        onSelect: apply((ed) => ed.setHeading(2)),
      },
      {
        iconHtml: '<span class="style-glyph">H3</span>',
        label: '标题 3',
        checked: fmt.heading3,
        onSelect: apply((ed) => ed.setHeading(3)),
      },
      {
        iconHtml: '<span class="style-glyph">¶</span>',
        label: '正文',
        checked: fmt.paragraph,
        onSelect: apply((ed) => ed.setParagraph()),
      },
      {
        iconHtml: '<span class="style-glyph style-glyph-mono">Aa</span>',
        label: '等宽',
        checked: fmt.codeBlock,
        onSelect: apply((ed) => ed.toggleCodeBlock()),
      },
    ],
  });
}

function tableOptionItems(editor, alignMenu) {
  const apply = (action) => () =>
    withEditorSelection((ed) => {
      ed.tableAction(action);
    });
  return [
    ...(alignMenu ? [{ type: 'label', label: '表格' }] : []),
    { label: '在下方添加行', onSelect: apply('addRowBelow') },
    { label: '在右侧添加列', onSelect: apply('addColumnAfter') },
    ...(alignMenu ? [{ type: 'separator' }] : []),
    { label: '删除当前行', onSelect: apply('deleteRow') },
    { label: '删除当前列', onSelect: apply('deleteColumn') },
    ...(alignMenu ? [{ type: 'separator' }] : []),
    { label: '删除表格', destructive: true, onSelect: apply('deleteTable') },
  ];
}

function openTableOptionsMenu(anchor) {
  const editor = editorController;
  if (!editor) return;
  editor.saveSelection();
  openMenu({ anchor, align: 'end', width: 204, label: '表格选项', items: tableOptionItems(editor, true) });
}

function openOverflowMenu(anchor) {
  const editor = editorController;
  if (!editor) return;
  editor.saveSelection();
  const fmt = editor.getFormatState();
  const mod = modifyBadge();
  const items = [
    {
      iconHtml: icon('highlighter', 14, 1.9),
      label: '高亮',
      checked: fmt.highlight,
      onSelect: () => withEditorSelection((ed) => ed.toggleHighlight()),
    },
    {
      iconHtml: icon('quote', 14, 1.9),
      label: '引用',
      checked: fmt.blockquote,
      onSelect: () => withEditorSelection((ed) => ed.toggleBlockquote()),
    },
    {
      iconHtml: icon('link-2', 14, 1.9),
      label: fmt.link ? '编辑链接' : '添加链接',
      onSelect: () => openLinkDialog(),
    },
    {
      iconHtml: icon('image-plus', 14, 1.9),
      label: '插入图片',
      onSelect: () => editorPane.querySelector('input[type="file"]')?.click(),
    },
    {
      iconHtml: icon('table-2', 14, 1.9),
      label: '插入表格',
      onSelect: () => withEditorSelection((ed) => ed.insertTable(3, 3)),
    },
  ];
  if (fmt.inTable) {
    items.push(...tableOptionItems(editor, false).map((item) =>
      item.type ? item : { ...item, onSelect: item.onSelect },
    ));
    // Prefix a label for the table section
    items.splice(5, 0, { type: 'label', label: '表格' });
  }
  void mod;
  openMenu({ anchor, align: 'end', width: 196, label: '更多格式', items });
}

function openMoreMenu(anchor) {
  const note = selectedNote();
  if (!note) return;
  const apply = (fn) => () => fn();
  const items = [
    { iconHtml: icon('copy', 14, 1.9), label: '复制备忘录', onSelect: () => duplicateNote(note.id) },
    { iconHtml: icon('circle-check', 14, 1.9), label: '复制为纯文本', onSelect: () => void copyPlainText() },
    { type: 'separator' },
    { iconHtml: icon('file-text', 14, 1.9), label: '导出为 HTML…', onSelect: () => void exportNote('html') },
    { iconHtml: icon('printer', 14, 1.9), label: '导出为 PDF…', onSelect: () => void exportNote('pdf') },
    { type: 'separator' },
    { type: 'label', label: '移到文件夹' },
    ...folders().map((folder) => ({
      iconHtml: icon('folder-closed', 14, 1.9),
      label: folder.name,
      checked: folder.id === note.folderId,
      disabled: folder.id === note.folderId,
      onSelect: apply(() => moveNoteToFolder(note.id, folder.id)),
    })),
    { type: 'separator' },
    {
      iconHtml: icon('trash-2', 14, 1.9),
      label: '移到最近删除',
      destructive: true,
      onSelect: () => moveNoteToTrash(note.id),
    },
  ];
  openMenu({ anchor, align: 'end', width: 236, label: '备忘录操作', items });
}

/** Right-click menu for a note row in the middle list. */
function openNoteContextMenu(note, anchor) {
  if (note.deletedAt !== null) {
    openMenu({
      anchor,
      width: 184,
      label: '备忘录操作',
      items: [
        {
          iconHtml: icon('rotate-ccw', 14, 1.9),
          label: '恢复',
          onSelect: () => restoreNote(note.id),
        },
        { type: 'separator' },
        {
          iconHtml: icon('trash-2', 14, 1.9),
          label: '永久删除',
          destructive: true,
          onSelect: () => openConfirm({ kind: 'delete-note', noteId: note.id }),
        },
      ],
    });
    return;
  }
  openMenu({
    anchor,
    width: 184,
    label: '备忘录操作',
    items: [
      {
        iconHtml: icon('pin', 14, 1.9),
        label: note.pinned ? '取消置顶' : '置顶',
        onSelect: () => updateNote(note.id, { pinned: !note.pinned }),
      },
      { iconHtml: icon('copy', 14, 1.9), label: '复制备忘录', onSelect: () => duplicateNote(note.id) },
      { type: 'separator' },
      {
        iconHtml: icon('trash-2', 14, 1.9),
        label: '移到最近删除',
        destructive: true,
        onSelect: () => moveNoteToTrash(note.id),
      },
    ],
  });
}

function openFolderMenu(folder, anchor) {
  const canDelete = folders().length > 1;
  openMenu({
    anchor,
    width: 220,
    label: '文件夹操作',
    items: [
      {
        iconHtml: icon('pencil', 14, 1.9),
        label: '重命名文件夹',
        onSelect: () => {
          const fresh = folders().find((entry) => entry.id === folder.id) || folder;
          openRenameFolderDialog(fresh);
        },
      },
      { iconHtml: icon('folder-plus', 14, 1.9), label: '新建文件夹', onSelect: () => openNewFolderDialog() },
      { type: 'separator' },
      {
        iconHtml: icon('trash', 14, 1.9),
        label: '删除文件夹',
        destructive: true,
        disabled: !canDelete,
        onSelect: () => openConfirm({ kind: 'delete-folder', folderId: folder.id }),
      },
    ],
  });
}

function openSortMenu(anchor) {
  const settings = state.data.settings;
  const apply = (sortBy, sortDir) => {
    updateSettings({ sortBy, sortDir });
  };
  openMenu({
    anchor,
    align: 'end',
    label: '排序备忘录',
    items: [
      { type: 'label', label: '排序方式' },
      { label: '编辑日期', checked: settings.sortBy === 'updatedAt', onSelect: () => apply('updatedAt', settings.sortDir) },
      { label: '创建日期', checked: settings.sortBy === 'createdAt', onSelect: () => apply('createdAt', settings.sortDir) },
      { label: '标题', checked: settings.sortBy === 'title', onSelect: () => apply('title', settings.sortDir) },
      { type: 'separator' },
      { label: '最新优先', checked: settings.sortDir === 'desc', onSelect: () => apply(settings.sortBy, 'desc') },
      { label: '最早优先', checked: settings.sortDir === 'asc', onSelect: () => apply(settings.sortBy, 'asc') },
    ],
  });
}

function openLinkDialog() {
  const editor = editorController;
  if (!editor) return;
  editor.saveSelection();
  const info = editor.getLinkInfo();
  state.linkDialog = {
    url: info.href || 'https://',
    label: info.text || '',
    hasSelection: info.hasSelection,
    inLink: info.inLink,
    error: '',
  };
  state.folderDialog = null;
  state.confirm = null;
  state.preferencesOpen = false;
  renderModals();
}

function applyLinkDialog() {
  const dialog = state.linkDialog;
  const editor = editorController;
  if (!dialog || !editor) return;
  const result = normalizeLinkUrl(dialog.url);
  if (result.error) {
    dialog.error = result.error;
    const modalRoot = $('#modal-root');
    let errorEl = $('#link-error', modalRoot);
    if (!errorEl) {
      errorEl = document.createElement('p');
      errorEl.className = 'field-error';
      errorEl.id = 'link-error';
      modalRoot?.querySelector('.modal-content')?.appendChild(errorEl);
    }
    errorEl.textContent = dialog.error;
    return;
  }
  const label = String(dialog.label ?? '').trim() || result.url;
  const hasSelection = dialog.hasSelection;
  state.linkDialog = null;
  renderModals();
  editor.applyLink({ url: result.url, label, hasSelection });
  updateToolbarState();
}

function removeLinkDialog() {
  const editor = editorController;
  state.linkDialog = null;
  renderModals();
  if (!editor) return;
  editor.removeLink();
  updateToolbarState();
}

// ---------------------------------------------------------------------------
// Images
// ---------------------------------------------------------------------------

function arrayBufferToBase64(buffer) {
  const bytes = new Uint8Array(buffer);
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode.apply(null, bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

function withExtensionName(fileName, extension) {
  const without = String(fileName || '').replace(/\.[^.]+$/, '');
  return `${without || 'image'}.${extension}`;
}

async function originalAttachment(file) {
  return {
    dataBase64: arrayBufferToBase64(await file.arrayBuffer()),
    fileName: file.name || 'image',
    mimeType: file.type,
  };
}

/** Mirrors renderer/lib/image.ts: shrink large photos to WebP before upload. */
async function prepareImageAttachment(file) {
  const MAX_EDGE = 1800;
  if (!file.type.startsWith('image/')) throw new Error('请选择图片文件。');
  if (file.type === 'image/gif') return originalAttachment(file);
  try {
    const bitmap = await createImageBitmap(file);
    const longestEdge = Math.max(bitmap.width, bitmap.height);
    if (longestEdge <= MAX_EDGE && file.size <= 900 * 1024) {
      bitmap.close();
      return originalAttachment(file);
    }
    const scale = Math.min(1, MAX_EDGE / longestEdge);
    const width = Math.max(1, Math.round(bitmap.width * scale));
    const height = Math.max(1, Math.round(bitmap.height * scale));
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext('2d');
    if (!context) {
      bitmap.close();
      return originalAttachment(file);
    }
    context.imageSmoothingEnabled = true;
    context.imageSmoothingQuality = 'high';
    context.drawImage(bitmap, 0, 0, width, height);
    bitmap.close();
    const blob = await new Promise((resolve) => canvas.toBlob(resolve, 'image/webp', 0.88));
    if (!blob || blob.size >= file.size) return originalAttachment(file);
    return {
      dataBase64: arrayBufferToBase64(await blob.arrayBuffer()),
      fileName: withExtensionName(file.name, 'webp'),
      mimeType: 'image/webp',
    };
  } catch (error) {
    console.warn('[freenotes-rs] Image optimization skipped', error);
    return originalAttachment(file);
  }
}

async function handleEditorImage(file) {
  try {
    const prepared = await prepareImageAttachment(file);
    const result = await invoke('save_attachment', {
      fileName: prepared.fileName,
      mimeType: prepared.mimeType,
      dataBase64: prepared.dataBase64,
    });
    if (!result.ok || !result.url) throw new Error(result.error || '保存图片附件失败');
    editorController?.insertImage(result.url, file.name || '');
  } catch (error) {
    notify(error instanceof Error ? error.message : '插入图片失败');
  }
}

// ---------------------------------------------------------------------------
// Note operations
// ---------------------------------------------------------------------------

let focusRowAfterRender = null;

function selectNote(noteId, options = {}) {
  state.selectedNoteId = noteId;
  focusRowAfterRender = options.focusRow ? noteId : null;
  refreshAll();
  if (focusRowAfterRender) {
    const targetId = focusRowAfterRender;
    focusRowAfterRender = null;
    requestAnimationFrame(() => {
      const row = noteListPane?.querySelector(`.note-row[data-note-id="${CSS.escape(targetId)}"]`);
      row?.focus();
    });
  }
}

function selectView(type, folderId = null) {
  state.view = type === 'folder' ? { type: 'folder', folderId } : { type };
  clearSearchSilently();
  refreshAll();
  applyEditorHighlights();
}

function createNewNote() {
  if (!state.data) return;
  const current = selectedNote();
  const targetFolderId =
    state.view.type === 'folder' ? state.view.folderId : current?.folderId ?? state.data.folders[0]?.id;
  if (!targetFolderId) return;
  const now = Date.now();
  const note = {
    id: uuid(),
    folderId: targetFolderId,
    title: '',
    content: '',
    text: '',
    pinned: false,
    createdAt: now,
    updatedAt: now,
    deletedAt: null,
  };
  clearSearchSilently();
  if (state.view.type === 'trash') state.view = { type: 'all' };
  state.selectedNoteId = note.id;
  mutate((previous) => ({ ...previous, notes: [note, ...previous.notes] }));
}

function moveNoteToTrash(noteId) {
  updateNote(noteId, { deletedAt: Date.now() });
  notify('已移到最近删除');
}

function restoreNote(noteId) {
  updateNote(noteId, { deletedAt: null });
  notify('备忘录已恢复');
}

function moveNoteToFolder(noteId, folderId) {
  const target = folders().find((folder) => folder.id === folderId);
  updateNote(noteId, { folderId });
  if (target) notify(`已移到“${target.name}”`);
}

function duplicateNote(noteId) {
  if (!state.data) return;
  const original = state.data.notes.find((note) => note.id === noteId);
  if (!original) return;
  const now = Date.now();
  const copy = {
    ...original,
    id: uuid(),
    title: original.title.trim() ? `${original.title} 副本` : '',
    pinned: false,
    createdAt: now,
    updatedAt: now,
    deletedAt: null,
  };
  clearSearchSilently();
  if (!(state.view.type === 'all' || (state.view.type === 'folder' && state.view.folderId === copy.folderId))) {
    state.view = { type: 'folder', folderId: copy.folderId };
  }
  state.selectedNoteId = copy.id;
  mutate((previous) => ({ ...previous, notes: [copy, ...previous.notes] }));
  notify('已复制备忘录');
}

function togglePin() {
  const note = selectedNote();
  if (!note) return;
  updateNote(note.id, { pinned: !note.pinned });
}

function toggleTheme() {
  updateSettings({ theme: resolvedTheme() === 'dark' ? 'light' : 'dark' });
}

async function copyText(text) {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // fall through to legacy copy
  }
  try {
    const textarea = document.createElement('textarea');
    textarea.value = text;
    textarea.setAttribute('readonly', '');
    textarea.style.position = 'fixed';
    textarea.style.opacity = '0';
    textarea.style.pointerEvents = 'none';
    document.body.appendChild(textarea);
    textarea.select();
    const copied = document.execCommand('copy');
    document.body.removeChild(textarea);
    return copied;
  } catch {
    return false;
  }
}

async function copyPlainText() {
  const note = selectedNote();
  if (!note) return;
  const text = [note.title.trim(), note.text.trim()].filter(Boolean).join('\n\n');
  const copied = await copyText(text || '（空白备忘录）');
  notify(copied ? '已复制到剪贴板' : '复制失败');
}

async function exportNote(kind) {
  const note = selectedNote();
  if (!note) return;
  const title = displayNoteTitle(note);
  const settings = state.data.settings;
  const content = editorController ? editorController.getHtml() : note.content;
  try {
    const html = await invoke('build_export_html', {
      title,
      content,
      fontFamily: settings.fontFamily,
      fontSize: settings.fontSize,
    });
    const result =
      kind === 'html'
        ? await invoke('export_note_html', { html, suggestedName: title })
        : await invoke('export_note_pdf', { html, suggestedName: title });
    if (result.ok) notify(kind === 'html' ? '已导出 HTML' : '已导出 PDF');
    else if (!result.canceled) notify(result.error || '导出失败');
  } catch (error) {
    console.error('[freenotes-rs] Export failed', error);
    notify('导出失败');
  }
}

async function exportBackup() {
  if (!state.data) return;
  try {
    const result = await invoke('export_backup', { data: state.data });
    if (result.ok) notify('完整备份已导出');
    else if (!result.canceled) notify(result.error || '导出备份失败');
  } catch (error) {
    console.error('[freenotes-rs] Backup export failed', error);
    notify('导出备份失败');
  }
}

async function restoreBackup() {
  if (!state.data) return;
  try {
    const result = await invoke('restore_backup', { currentData: state.data });
    if (result.ok && result.data) {
      destroyEditor();
      state.data = result.data;
      state.view = { type: 'all' };
      clearSearchSilently();
      state.selectedNoteId = null;
      state.folderDialog = null;
      state.confirm = null;
      state.preferencesOpen = false;
      state.linkDialog = null;
      state.saveState = 'saved';
      state.lastSavedAt = Date.now();
      notify('备份已恢复');
      refreshAll();
      applyEditorHighlights();
    } else if (!result.canceled) {
      notify(result.error || '恢复备份失败');
    }
  } catch (error) {
    console.error('[freenotes-rs] Restore failed', error);
    notify('恢复备份失败');
  }
}

// ---------------------------------------------------------------------------
// Global actions (data-action attributes)
// ---------------------------------------------------------------------------

async function handleAction(element, event) {
  const action = element.dataset.action;
  try {
    switch (action) {
      case 'win-close':
        await requestClose();
        break;
      case 'win-min':
        await invoke('window_minimize');
        break;
      case 'win-max':
        await invoke('window_toggle_maximize');
        break;
      case 'toggle-sidebar':
        state.sidebarVisible = !state.sidebarVisible;
        renderSidebar();
        updateTitleBar();
        break;
      case 'search-clear':
        clearSearch();
        break;
      case 'select-view':
        selectView(element.dataset.view, element.dataset.folderId || null);
        break;
      case 'new-folder':
        openNewFolderDialog();
        break;
      case 'folder-menu': {
        const folder = folders().find((entry) => entry.id === element.dataset.folderId);
        if (folder) openFolderMenu(folder, element.getBoundingClientRect());
        break;
      }
      case 'open-preferences':
        openPreferences();
        break;
      case 'toggle-theme':
        toggleTheme();
        break;
      case 'empty-trash':
        openConfirm({ kind: 'empty-trash' });
        break;
      case 'sort-menu':
        openSortMenu(element.getBoundingClientRect());
        break;
      case 'new-note':
      case 'empty-new-note':
        createNewNote();
        break;
      case 'fmt':
        runFormat(element.dataset.fmt);
        break;
      case 'style-menu':
        openStyleMenu(element.getBoundingClientRect());
        break;
      case 'table-menu': {
        const editor = editorController;
        if (!editor) break;
        if (editor.getFormatState().inTable) openTableOptionsMenu(element.getBoundingClientRect());
        else {
          editor.saveSelection();
          withEditorSelection((ed) => ed.insertTable(3, 3));
        }
        break;
      }
      case 'overflow-menu':
        openOverflowMenu(element.getBoundingClientRect());
        break;
      case 'open-link':
        openLinkDialog();
        break;
      case 'insert-image':
        editorPane.querySelector('input[type="file"]')?.click();
        break;
      case 'note-pin':
        togglePin();
        break;
      case 'note-trash': {
        const note = selectedNote();
        if (note) moveNoteToTrash(note.id);
        break;
      }
      case 'note-more':
        openMoreMenu(element.getBoundingClientRect());
        break;
      case 'note-restore': {
        const note = selectedNote();
        if (note) restoreNote(note.id);
        break;
      }
      case 'note-delete-forever': {
        const note = selectedNote();
        if (note) openConfirm({ kind: 'delete-note', noteId: note.id });
        break;
      }
      case 'modal-close':
        closeModal();
        break;
      case 'folder-submit':
        submitFolderDialog();
        break;
      case 'confirm-accept':
        acceptConfirm();
        break;
      case 'prefs-done':
        state.preferencesOpen = false;
        renderModals();
        break;
      case 'set-theme':
        updateSettings({ theme: element.dataset.value });
        break;
      case 'set-font-size':
        updateSettings({ fontSize: Number(element.dataset.value) });
        break;
      case 'set-font-family':
        updateSettings({ fontFamily: element.dataset.value });
        break;
      case 'show-data-folder':
        invoke('show_data_folder').catch(() => notify('无法打开数据文件夹'));
        break;
      case 'export-backup':
        await exportBackup();
        break;
      case 'restore-backup':
        await restoreBackup();
        break;
      case 'link-apply':
        applyLinkDialog();
        break;
      case 'link-remove':
        removeLinkDialog();
        break;
      default:
        break;
    }
  } catch (error) {
    console.error('[freenotes-rs] Action failed', action, error);
  }
  void event;
}

// ---------------------------------------------------------------------------
// Event wiring
// ---------------------------------------------------------------------------

function wireStaticEvents() {
  document.addEventListener('click', (event) => {
    const actionEl = event.target.closest?.('[data-action]');
    if (actionEl) {
      handleAction(actionEl, event);
      return;
    }
  });

  // Toolbar buttons must not steal focus/selection from the editor.
  editorPane.addEventListener('mousedown', (event) => {
    if (event.target.closest?.('.format-toolbar button')) event.preventDefault();
  });

  editorPane.addEventListener('click', (event) => {
    void event;
  });

  editorPane.addEventListener('input', (event) => {
    if (event.target.matches?.('.note-title-input')) {
      const note = selectedNote();
      if (!note || note.deletedAt !== null) return;
      updateNote(note.id, { title: event.target.value });
      autoGrowTitle();
    }
  });

  editorPane.addEventListener('keydown', (event) => {
    if (event.target.matches?.('.note-title-input') && event.key === 'Enter') {
      event.preventDefault();
      editorController?.focusStart();
    }
  });

  editorPane.addEventListener('change', (event) => {
    if (event.target.matches?.('input[type="file"]')) {
      const file = event.target.files?.[0];
      event.target.value = '';
      if (file) void handleEditorImage(file);
    }
  });

  // Right-click context menu.
  //
  // On Windows the WebView2 native menu is kept (返回 / 刷新 / 另存为 / 打印 /
  // 更多工具…) and app commands are merged into it: task-list items get
  // "删除该事项", note rows get pin/copy/delete (or restore/delete forever in
  // the trash) and folders get rename/new/delete. On other platforms the
  // built-in HTML menus below are used for note rows and folders.
  const updateContextMenuTarget = (event) => {
    if (state.platform !== 'win32') {
      contextMenuTarget = null;
      return;
    }
    const target = event.target;
    let kind = 'none';
    let next = null;

    const li = target.closest?.('li[data-type="taskItem"]');
    if (li && editorPane.contains(li) && state.editingNoteId && state.editingEditable) {
      kind = 'task-item';
      next = { kind, taskItem: li };
    } else {
      const row = target.closest?.('.note-row');
      const note = row ? state.data?.notes.find((entry) => entry.id === row.dataset.noteId) : null;
      if (note) {
        kind = note.deletedAt !== null ? 'note-trash' : note.pinned ? 'note-pinned' : 'note-active';
        next = { kind, noteId: note.id };
      } else {
        const folderEl = target.closest?.('.sidebar-folder');
        const folder = folderEl ? folders().find((entry) => entry.id === folderEl.dataset.folderId) : null;
        if (folder) {
          kind = folders().length > 1 ? 'folder' : 'folder-no-delete';
          next = { kind, folderId: folder.id };
        }
      }
    }

    contextMenuTarget = next;
    invoke('context_menu_target', { kind }).catch(() => {});
  };
  document.addEventListener(
    'pointerdown',
    (event) => {
      if (event.button === 2) updateContextMenuTarget(event);
    },
    true,
  );
  document.addEventListener('contextmenu', updateContextMenuTarget, true);

  // Called by the Rust side when a native menu command is clicked.
  window.__freenotesContextAction = (action) => {
    const target = contextMenuTarget;
    contextMenuTarget = null;
    if (!target) return;

    if (action === 'delete-task-item') {
      const item = target.taskItem;
      if (item && item.isConnected && editorController && state.editingEditable) {
        editorController.deleteTaskListItem(item);
      }
      return;
    }

    if (target.noteId) {
      const noteId = target.noteId;
      switch (action) {
        case 'pin':
          updateNote(noteId, { pinned: true });
          break;
        case 'unpin':
          updateNote(noteId, { pinned: false });
          break;
        case 'duplicate':
          duplicateNote(noteId);
          break;
        case 'trash':
          moveNoteToTrash(noteId);
          break;
        case 'restore':
          restoreNote(noteId);
          break;
        case 'delete-forever':
          openConfirm({ kind: 'delete-note', noteId });
          break;
        default:
          break;
      }
      return;
    }

    if (target.folderId) {
      const folder = folders().find((entry) => entry.id === target.folderId);
      if (!folder) return;
      if (action === 'rename-folder') openRenameFolderDialog(folder);
      else if (action === 'new-folder') openNewFolderDialog();
      else if (action === 'delete-folder') openConfirm({ kind: 'delete-folder', folderId: folder.id });
    }
  };
  // Backwards-compatible alias used by earlier builds/tests.
  window.__freenotesDeleteContextTaskItem = () => window.__freenotesContextAction('delete-task-item');

  invoke('install_native_context_menu').catch((error) => {
    console.warn('[freenotes-rs] native context menu unavailable', error);
  });

  // Note list: selection, keyboard navigation, dragging
  noteListPane.addEventListener('click', (event) => {
    if (event.target.closest?.('[data-action]')) return;
    const row = event.target.closest?.('.note-row');
    if (row?.dataset.noteId) selectNote(row.dataset.noteId);
  });

  noteListPane.addEventListener('keydown', (event) => {
    const row = event.target.closest?.('.note-row');
    if (!row) return;
    const noteId = row.dataset.noteId;
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      selectNote(noteId, { focusRow: true });
      return;
    }
    if (['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) {
      event.preventDefault();
      const rows = $$('.note-row', noteListPane);
      const currentIndex = rows.indexOf(row);
      let nextIndex = currentIndex;
      if (event.key === 'ArrowDown') nextIndex = Math.min(rows.length - 1, currentIndex + 1);
      if (event.key === 'ArrowUp') nextIndex = Math.max(0, currentIndex - 1);
      if (event.key === 'Home') nextIndex = 0;
      if (event.key === 'End') nextIndex = rows.length - 1;
      const nextRow = rows[nextIndex];
      const nextId = nextRow?.dataset.noteId;
      if (nextId) selectNote(nextId, { focusRow: true });
    }
  });

  noteListPane.addEventListener('dragstart', (event) => {
    const row = event.target.closest?.('.note-row');
    if (!row) return;
    if (row.getAttribute('draggable') !== 'true') {
      event.preventDefault();
      return;
    }
    const noteId = row.dataset.noteId;
    event.dataTransfer.setData(NOTE_DRAG_MIME, noteId);
    event.dataTransfer.setData('text/plain', noteId);
    event.dataTransfer.effectAllowed = 'move';
    dragNoteId = noteId;
  });
  noteListPane.addEventListener('dragend', () => {
    dragNoteId = null;
    clearDropTargets();
  });

  // Note list: right-click on a row. On Windows the actions are merged into
  // the WebView2 native menu; elsewhere the in-app HTML menu is used.
  noteListPane.addEventListener('contextmenu', (event) => {
    const row = event.target.closest?.('.note-row');
    if (!row || state.platform === 'win32') return;
    const note = state.data?.notes.find((entry) => entry.id === row.dataset.noteId);
    if (!note) return;
    event.preventDefault();
    const anchor = anchorAtPoint(event.clientX, event.clientY);
    if (state.selectedNoteId !== note.id) selectNote(note.id);
    openNoteContextMenu(note, anchor);
  });

  // Sidebar: drag & drop targets for folders and trash
  const dropSelector = '.sidebar-folder, .sidebar-trash';
  const clearDropTargets = (keep = null) => {
    $$(dropSelector, sidebarEl).forEach((el) => {
      if (el !== keep) el.classList.remove('is-drop-target');
    });
  };
  sidebarEl.addEventListener('dragover', (event) => {
    const target = event.target.closest?.(dropSelector);
    if (!target) return;
    const types = Array.from(event.dataTransfer?.types ?? []);
    if (!dragNoteId && !types.includes(NOTE_DRAG_MIME)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = 'move';
    clearDropTargets(target);
    target.classList.add('is-drop-target');
  });
  sidebarEl.addEventListener('dragleave', (event) => {
    const target = event.target.closest?.(dropSelector);
    if (!target) return;
    const related = event.relatedTarget;
    if (!related || !target.contains(related)) target.classList.remove('is-drop-target');
  });
  sidebarEl.addEventListener('drop', (event) => {
    const target = event.target.closest?.(dropSelector);
    if (!target) return;
    event.preventDefault();
    event.stopPropagation();
    const noteId = event.dataTransfer?.getData(NOTE_DRAG_MIME) || dragNoteId;
    dragNoteId = null;
    clearDropTargets();
    if (!noteId || !state.data) return;
    const note = state.data.notes.find((entry) => entry.id === noteId);
    if (!note) return;
    if (target.classList.contains('sidebar-folder')) {
      const folderId = target.dataset.folderId;
      if (folderId && note.folderId !== folderId) moveNoteToFolder(noteId, folderId);
    } else if (target.classList.contains('sidebar-trash')) {
      if (note.deletedAt === null) moveNoteToTrash(noteId);
    }
  });

  // Sidebar: right-click on a folder. On Windows the actions are merged into
  // the WebView2 native menu; elsewhere the in-app HTML menu is used.
  sidebarEl.addEventListener('contextmenu', (event) => {
    const folderEl = event.target.closest?.('.sidebar-folder');
    if (!folderEl || state.platform === 'win32') return;
    const folder = folders().find((entry) => entry.id === folderEl.dataset.folderId);
    if (!folder) return;
    event.preventDefault();
    openFolderMenu(folder, anchorAtPoint(event.clientX, event.clientY));
  });

  // Title bar: search, drag, window focus
  searchInput.addEventListener('input', () => {
    state.searchQuery = searchInput.value;
    onSearchQueryChanged();
  });
  searchInput.addEventListener('focus', () => searchField.classList.add('is-focused'));
  searchInput.addEventListener('blur', () => searchField.classList.remove('is-focused'));
  searchInput.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      if (isSearchActive()) clearSearch();
      else searchInput.blur();
    }
  });

  const dragRegion = $('#drag-region');
  dragRegion.addEventListener('mousedown', (event) => {
    if (event.button === 0) invoke('window_start_dragging').catch(() => {});
  });
  dragRegion.addEventListener('dblclick', () => {
    invoke('window_toggle_maximize').catch(() => {});
  });
  titlebar.addEventListener('mousedown', (event) => {
    if (event.button !== 0) return;
    if (event.target === titlebar || event.target.classList.contains('titlebar-left')) {
      invoke('window_start_dragging').catch(() => {});
    }
  });

  // Window focus drives the traffic-light colours. WebView2 can miss or delay
  // the first focus event right after startup, which used to leave the three
  // buttons grey until the window was blurred and focused again. Ask the
  // native window for its state at launch and follow native focus events.
  const setWindowFocused = (focused) => {
    document.querySelector('.traffic-lights')?.classList.toggle('window-focused', Boolean(focused));
  };
  const syncWindowFocus = () => {
    invoke('window_focus_state')
      .then((focused) => setWindowFocused(focused))
      .catch(() => setWindowFocused(document.hasFocus()));
  };
  setWindowFocused(document.hasFocus());
  window.addEventListener('focus', () => setWindowFocused(true));
  window.addEventListener('blur', () => setWindowFocused(false));
  requestAnimationFrame(syncWindowFocus);
  [60, 200, 500, 1000].forEach((delay) => setTimeout(syncWindowFocus, delay));
  tauri?.event
    ?.listen('freenotes-window-focus', (event) => setWindowFocused(Boolean(event.payload)))
    .catch((error) => console.warn('[freenotes-rs] focus listener failed', error));
  window.addEventListener('pointerdown', () => setWindowFocused(true), true);
  window.addEventListener('keydown', () => setWindowFocused(true), true);

  // Toolbar state follows the selection
  document.addEventListener('selectionchange', () => {
    if (editorController && state.editingNoteId) updateToolbarState();
  });

  // Theme changes from the OS while "follow system" is selected
  window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
    applyTheme();
    if (state.data) renderSidebar();
  });

  // Global keyboard shortcuts
  window.addEventListener('keydown', (event) => {
    const modalOpen = hasOpenModal();
    if (event.key === 'Escape') {
      if (activeMenuCloser) return;
      if (modalOpen) {
        event.preventDefault();
        closeModal();
        return;
      }
    }
    const modifier = event.ctrlKey || event.metaKey;
    if (!modifier || event.altKey || modalOpen) return;
    const key = event.key.toLowerCase();
    if (key === 'f') {
      event.preventDefault();
      searchInput.focus();
      searchInput.select();
      return;
    }
    if (key === ',') {
      event.preventDefault();
      openPreferences();
      return;
    }
    if (key === 'w' || key === 'q') {
      event.preventDefault();
      void requestClose();
      return;
    }
    if (key === 'n' && !event.shiftKey) {
      event.preventDefault();
      createNewNote();
    } else if (key === 'n' && event.shiftKey) {
      event.preventDefault();
      openNewFolderDialog();
    } else if (key === 's') {
      event.preventDefault();
      notify('所有更改都会自动保存到本机');
    } else if (key === 'k') {
      const active = document.activeElement;
      if (active && active.classList?.contains('notes-prosemirror') && editorController) {
        event.preventDefault();
        openLinkDialog();
      }
    }
  });

  // Native-close handshake: flush pending edits before the window goes away.
  tauri?.event
    ?.listen('freenotes-close-requested', async () => {
      try {
        await flushNow();
      } finally {
        invoke('window_destroy').catch(() => {});
      }
    })
    .catch((error) => console.warn('[freenotes-rs] close listener failed', error));

  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') void flushNow();
  });
}

// ---------------------------------------------------------------------------
// Boot
// ---------------------------------------------------------------------------

function renderBoot() {
  const root = $('#root');
  root.innerHTML = `<div class="boot-screen">
    <div class="boot-icon">${icon('notebook-pen', 28, 1.5)}</div>
    <div class="boot-title">备忘录</div>
    <div class="boot-spinner" aria-label="正在载入"></div>
  </div>`;
}

function renderBootError(message) {
  const root = $('#root');
  root.innerHTML = `<div class="boot-screen boot-error">
    <div class="boot-icon error-icon">${icon('triangle-alert', 26, 1.6)}</div>
    <div class="boot-title">无法打开备忘录</div>
    <p>${esc(message || '本地数据不可用。')}</p>
    <button type="button" class="empty-action" id="reload-button">重新载入</button>
  </div>`;
  $('#reload-button')?.addEventListener('click', () => window.location.reload());
}

async function init() {
  renderBoot();

  try {
    const info = await invoke('app_info');
    state.version = info.version || state.version;
    state.dataPath = info.dataPath || '';
    state.dataDir = info.dataDir || '';
    state.platform = info.platform === 'darwin' ? 'darwin' : info.platform === 'win32' ? 'win32' : 'linux';
    state.assetBase = info.assetBase || state.assetBase;

    const loaded = await invoke('load');
    const data = loaded.data;
    if (!data) throw new Error('本地数据不可用。');
    state.data = data;
    state.dataPath = loaded.dataPath || state.dataPath;
    state.version = loaded.version || state.version;
  } catch (error) {
    console.error('[freenotes-rs] Failed to load notebook', error);
    renderBootError(error instanceof Error || typeof error === 'string' ? String(error.message ?? error) : '无法读取本地备忘录，请检查数据目录权限。');
    return;
  }

  applyTheme();
  buildShell();
  wireStaticEvents();
  refreshAll();

  // Mirror the original auto-save after load (creates the daily snapshot).
  scheduleSave();
}

init();
