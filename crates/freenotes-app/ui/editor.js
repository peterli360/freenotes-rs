// editor.js — contentEditable rich-text engine for FreeNotes RS.
//
// A small vanilla-JS replacement for TipTap/ProseMirror covering the same
// feature set: headings, bold/italic/underline/strike/highlight, bullet,
// ordered and task lists, blockquotes, code blocks, links, images and tables.
// Content is stored as TipTap-compatible HTML so existing FreeNotes databases
// open unchanged.

const ASSET_PREFIX = 'freenotes-asset:///';

function escapeHtml(value) {
  return String(value ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#039;');
}

function escapeAttr(value) {
  return escapeHtml(value);
}

function unwrapElement(element) {
  const parent = element.parentNode;
  if (!parent) return;
  while (element.firstChild) parent.insertBefore(element.firstChild, element);
  parent.removeChild(element);
}

function renameElement(element, tagName) {
  const replacement = document.createElement(tagName);
  for (const attr of Array.from(element.attributes)) {
    try {
      replacement.setAttribute(attr.name, attr.value);
    } catch {
      // ignore invalid attribute names
    }
  }
  while (element.firstChild) replacement.appendChild(element.firstChild);
  element.replaceWith(replacement);
  return replacement;
}

function extractText(root) {
  const LEAF_BLOCKS = new Set(['P', 'H1', 'H2', 'H3', 'H4', 'H5', 'H6', 'LI', 'BLOCKQUOTE', 'PRE', 'TD', 'TH']);
  let out = '';
  function walk(node) {
    if (node.nodeType === Node.TEXT_NODE) {
      out += node.nodeValue;
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    const tag = node.tagName;
    if (tag === 'BR') {
      out += '\n';
      return;
    }
    if (tag === 'INPUT' || tag === 'SCRIPT' || tag === 'STYLE') return;
    for (const child of node.childNodes) walk(child);
    if (LEAF_BLOCKS.has(tag) && out && !out.endsWith('\n')) out += '\n';
  }
  walk(root);
  return out
    .replace(/\u00a0/g, ' ')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

export function createEditor(root, options = {}) {
  const {
    assetBase = 'http://freenotes-asset.localhost/',
    editable = true,
    initialContent = '',
    onChange,
    onSaveImage,
    onNotify,
    onOpenExternal,
  } = options;

  let destroyed = false;
  let savedRange = null;
  let lastHtml = null;
  let lastText = null;

  // ---------------------------------------------------------------- URLs ----
  function resolveAssetUrls(html) {
    if (!html) return html;
    return html.replace(/freenotes-asset:\/\/\/([^"'\s<>]+)/g, (_match, path) => assetBase + String(path).replace(/^\/+/, ''));
  }

  function canonicalizeAssetUrls(html) {
    if (!html || !assetBase) return html;
    return html.split(assetBase).join(ASSET_PREFIX);
  }

  // ------------------------------------------------------- DOM sanitizing ---
  function sanitizeDom(container) {
    container.querySelectorAll('script, style, iframe, object, embed, link, meta').forEach((el) => el.remove());
    container.querySelectorAll('*').forEach((el) => {
      for (const attr of Array.from(el.attributes)) {
        const name = attr.name.toLowerCase();
        if (name.startsWith('on')) {
          el.removeAttribute(attr.name);
          continue;
        }
        if ((name === 'href' || name === 'src' || name === 'xlink:href') && /^\s*javascript:/i.test(attr.value)) {
          el.removeAttribute(attr.name);
        }
      }
    });
  }

  function enhanceTaskListItems() {
    root.querySelectorAll('ul[data-type="taskList"]').forEach((list) => {
      for (const li of Array.from(list.children)) {
        if (li.tagName !== 'LI') continue;
        li.dataset.type = 'taskItem';
        let label = li.querySelector(':scope > label');
        if (!label) {
          label = document.createElement('label');
          const input = document.createElement('input');
          input.type = 'checkbox';
          const span = document.createElement('span');
          label.append(input, span);
          li.prepend(label);
        }
        label.setAttribute('contenteditable', 'false');
        let input = label.querySelector('input[type="checkbox"]');
        if (!input) {
          input = document.createElement('input');
          input.type = 'checkbox';
          label.prepend(input);
        }
        const checked = li.dataset.checked === 'true' || input.hasAttribute('checked') || input.checked;
        li.dataset.checked = checked ? 'true' : 'false';
        input.checked = checked;
        if (checked) input.setAttribute('checked', 'checked');
        else input.removeAttribute('checked');

        let div = li.querySelector(':scope > div');
        if (!div) {
          div = document.createElement('div');
          const rest = [];
          for (const child of Array.from(li.childNodes)) {
            if (child === label) continue;
            rest.push(child);
          }
          for (const child of rest) div.appendChild(child);
          li.appendChild(div);
        }
        if (!div.firstElementChild) {
          const p = document.createElement('p');
          p.innerHTML = div.innerHTML && div.innerHTML !== '<br>' ? div.innerHTML : '<br>';
          div.innerHTML = '';
          div.appendChild(p);
        }
      }
    });
  }

  function enhanceDom() {
    enhanceTaskListItems();
    root.querySelectorAll('a').forEach((anchor) => {
      anchor.setAttribute('target', '_blank');
      anchor.setAttribute('rel', 'noopener noreferrer');
    });
  }

  function normalizeTags() {
    root.querySelectorAll('b').forEach((el) => renameElement(el, 'strong'));
    root.querySelectorAll('i').forEach((el) => renameElement(el, 'em'));
    root.querySelectorAll('strike').forEach((el) => renameElement(el, 's'));
  }

  function normalizeAnchors() {
    root.querySelectorAll('a').forEach((anchor) => {
      anchor.setAttribute('target', '_blank');
      anchor.setAttribute('rel', 'noopener noreferrer');
    });
  }

  // ---------------------------------------------------------- init DOM ------
  root.innerHTML = resolveAssetUrls(initialContent || '<p><br></p>');
  sanitizeDom(root);
  enhanceDom();
  root.classList.toggle('is-empty', computeEmpty());
  {
    const snap = serialize();
    lastHtml = snap.html;
    lastText = snap.text;
  }
  try {
    document.execCommand('defaultParagraphSeparator', false, 'p');
    document.execCommand('styleWithCSS', false, false);
  } catch {
    // ignore unsupported execCommand flags
  }

  // -------------------------------------------------------- serialization ---
  function computeEmpty() {
    if (root.querySelector('img, table, hr, ul, ol, pre, blockquote')) return false;
    return (root.textContent || '').replace(/\u200b/g, '').trim() === '';
  }

  function serialize() {
    if (computeEmpty()) return { html: '', text: '' };
    return {
      html: canonicalizeAssetUrls(root.innerHTML),
      text: extractText(root),
    };
  }

  function notifyChange(force = false) {
    if (!editable || destroyed) return;
    root.classList.toggle('is-empty', computeEmpty());
    const { html, text } = serialize();
    if (!force && html === lastHtml && text === lastText) return;
    lastHtml = html;
    lastText = text;
    onChange?.(html, text);
  }

  // ------------------------------------------------------------ selection ---
  function selectionInRoot() {
    const sel = window.getSelection();
    if (!sel || sel.rangeCount === 0) return false;
    return root.contains(sel.getRangeAt(0).commonAncestorContainer);
  }

  function saveSelection() {
    const sel = window.getSelection();
    if (sel && sel.rangeCount > 0) {
      const range = sel.getRangeAt(0);
      if (root.contains(range.commonAncestorContainer)) savedRange = range.cloneRange();
    }
  }

  function ensureFocusInEditor() {
    if (!selectionInRoot()) restoreSelection();
    else root.focus();
  }

  function restoreSelection() {
    if (destroyed) return;
    root.focus();
    const sel = window.getSelection();
    if (savedRange && root.contains(savedRange.commonAncestorContainer)) {
      sel.removeAllRanges();
      try {
        sel.addRange(savedRange);
      } catch {
        // ignore stale range
      }
      return;
    }
    const last = root.lastElementChild;
    if (last) placeCaretAtEnd(last);
  }

  function placeCaret(node, offset = 0) {
    if (!node) return;
    root.focus();
    const sel = window.getSelection();
    const range = document.createRange();
    try {
      range.setStart(node, Math.min(offset, node.nodeType === Node.TEXT_NODE ? node.nodeValue.length : node.childNodes.length));
    } catch {
      range.selectNodeContents(node);
      range.collapse(true);
    }
    range.collapse(true);
    sel.removeAllRanges();
    sel.addRange(range);
    savedRange = range.cloneRange();
  }

  function placeCaretAtEnd(node) {
    if (!node) return;
    root.focus();
    const sel = window.getSelection();
    const range = document.createRange();
    range.selectNodeContents(node);
    range.collapse(false);
    sel.removeAllRanges();
    sel.addRange(range);
    savedRange = range.cloneRange();
  }

  function closestInRoot(node, selector) {
    let el = node && node.nodeType === Node.TEXT_NODE ? node.parentElement : node;
    while (el && el !== root) {
      if (el.nodeType === Node.ELEMENT_NODE && el.matches(selector)) return el;
      el = el.parentElement;
    }
    return null;
  }

  function topBlockOf(node) {
    let el = node && node.nodeType === Node.TEXT_NODE ? node.parentElement : node;
    if (!el || !root.contains(el)) return root.lastElementChild;
    if (el === root) return root.lastElementChild;
    while (el && el.parentElement && el.parentElement !== root) el = el.parentElement;
    return el && el.parentElement === root ? el : null;
  }

  function selectedTopBlocks() {
    const sel = window.getSelection();
    if (!sel || sel.rangeCount === 0 || !selectionInRoot()) return [];
    const range = sel.getRangeAt(0);
    return Array.from(root.children).filter((child) => {
      if (child.contains(range.commonAncestorContainer)) return true;
      if (range.collapsed) return false;
      try {
        return range.intersectsNode(child);
      } catch {
        return false;
      }
    });
  }

  function queryState(command) {
    try {
      return document.queryCommandState(command);
    } catch {
      return false;
    }
  }

  // -------------------------------------------------------- format state ----
  function getFormatState() {
    const state = {
      bold: false,
      italic: false,
      underline: false,
      strike: false,
      highlight: false,
      bulletList: false,
      orderedList: false,
      taskList: false,
      blockquote: false,
      link: false,
      paragraph: false,
      heading1: false,
      heading2: false,
      heading3: false,
      codeBlock: false,
      inTable: false,
    };
    const sel = window.getSelection();
    if (!sel || sel.rangeCount === 0) return state;
    const range = sel.getRangeAt(0);
    if (!root.contains(range.commonAncestorContainer)) return state;
    const node = range.startContainer;
    state.bold = Boolean(closestInRoot(node, 'strong, b') || queryState('bold'));
    state.italic = Boolean(closestInRoot(node, 'em, i') || queryState('italic'));
    state.underline = Boolean(closestInRoot(node, 'u') || queryState('underline'));
    state.strike = Boolean(closestInRoot(node, 's, strike, del') || queryState('strikeThrough'));
    state.highlight = Boolean(closestInRoot(node, 'mark'));
    state.taskList = Boolean(closestInRoot(node, 'ul[data-type="taskList"]'));
    state.bulletList = !state.taskList && Boolean(closestInRoot(node, 'ul'));
    state.orderedList = Boolean(closestInRoot(node, 'ol'));
    state.blockquote = Boolean(closestInRoot(node, 'blockquote'));
    state.link = Boolean(closestInRoot(node, 'a'));
    state.codeBlock = Boolean(closestInRoot(node, 'pre'));
    state.inTable = Boolean(closestInRoot(node, 'table'));
    const block = topBlockOf(node);
    if (block) {
      const tag = block.tagName;
      state.heading1 = tag === 'H1';
      state.heading2 = tag === 'H2';
      state.heading3 = tag === 'H3';
      state.paragraph = tag === 'P';
      if (tag === 'PRE') state.codeBlock = true;
    }
    return state;
  }

  function getLinkInfo() {
    const sel = window.getSelection();
    if (!sel || sel.rangeCount === 0) {
      return { href: '', text: '', hasSelection: false, inLink: false };
    }
    const range = sel.getRangeAt(0);
    const anchor = closestInRoot(range.commonAncestorContainer, 'a');
    const hasSelection = !range.collapsed;
    return {
      href: anchor ? anchor.getAttribute('href') || '' : '',
      text: hasSelection ? range.toString() : '',
      hasSelection,
      inLink: Boolean(anchor),
    };
  }

  // -------------------------------------------------------------- commands ---
  function exec(command, value = null) {
    ensureFocusInEditor();
    let ok = false;
    try {
      ok = document.execCommand(command, false, value);
    } catch (error) {
      console.warn('[editor] execCommand failed', command, error);
    }
    return ok;
  }

  function toggleInline(command) {
    exec(command);
    normalizeTags();
    notifyChange(true);
  }

  function toggleHighlight() {
    ensureFocusInEditor();
    const sel = window.getSelection();
    if (!sel || sel.rangeCount === 0) return;
    const range = sel.getRangeAt(0);
    const existing = closestInRoot(range.commonAncestorContainer, 'mark');
    if (existing) {
      unwrapElement(existing);
      notifyChange(true);
      return;
    }
    if (range.collapsed) return;
    try {
      const mark = document.createElement('mark');
      const contents = range.extractContents();
      mark.appendChild(contents);
      range.insertNode(mark);
      const nextRange = document.createRange();
      nextRange.selectNodeContents(mark);
      sel.removeAllRanges();
      sel.addRange(nextRange);
      savedRange = nextRange.cloneRange();
    } catch (error) {
      console.warn('[editor] highlight failed', error);
    }
    notifyChange(true);
  }

  function currentTopTag() {
    const sel = window.getSelection();
    if (!sel || sel.rangeCount === 0) return '';
    const block = topBlockOf(sel.getRangeAt(0).startContainer);
    return block ? block.tagName : '';
  }

  function setBlock(tag) {
    ensureFocusInEditor();
    const current = currentTopTag();
    if (tag === 'BLOCKQUOTE') {
      exec('formatBlock', current === 'BLOCKQUOTE' ? 'P' : 'BLOCKQUOTE');
    } else if (tag === 'PRE') {
      exec('formatBlock', current === 'PRE' ? 'P' : 'PRE');
    } else {
      exec('formatBlock', tag);
    }
    notifyChange(true);
  }

  function toggleBulletList() {
    ensureFocusInEditor();
    if (closestInRoot(window.getSelection()?.anchorNode, 'ul[data-type="taskList"]')) {
      convertSelectedTaskLists('ul');
      notifyChange(true);
      return;
    }
    exec('insertUnorderedList');
    notifyChange(true);
  }

  function toggleOrderedList() {
    ensureFocusInEditor();
    if (closestInRoot(window.getSelection()?.anchorNode, 'ul[data-type="taskList"]')) {
      convertSelectedTaskLists('ol');
      notifyChange(true);
      return;
    }
    exec('insertOrderedList');
    notifyChange(true);
  }

  function createTaskItem(html, checked) {
    const li = document.createElement('li');
    li.dataset.type = 'taskItem';
    li.dataset.checked = checked ? 'true' : 'false';
    const label = document.createElement('label');
    label.setAttribute('contenteditable', 'false');
    const input = document.createElement('input');
    input.type = 'checkbox';
    if (checked) {
      input.checked = true;
      input.setAttribute('checked', 'checked');
    }
    const span = document.createElement('span');
    label.append(input, span);
    const div = document.createElement('div');
    const p = document.createElement('p');
    p.innerHTML = html && html !== '<br>' ? html : '<br>';
    div.appendChild(p);
    li.append(label, div);
    return li;
  }

  function convertSelectedTaskLists(mode) {
    const sel = window.getSelection();
    if (!sel || sel.rangeCount === 0) return;
    const target = closestInRoot(sel.getRangeAt(0).commonAncestorContainer, 'ul[data-type="taskList"]');
    if (!target) return;
    unwrapTaskList(target, mode);
  }

  function unwrapTaskList(list, mode) {
    const items = Array.from(list.children).filter((li) => li.tagName === 'LI');
    if (mode === 'ul' || mode === 'ol') {
      const replacement = document.createElement(mode);
      for (const li of items) {
        const newLi = document.createElement('li');
        const div = li.querySelector(':scope > div');
        newLi.innerHTML = div ? div.innerHTML : escapeHtml(li.textContent || '');
        replacement.appendChild(newLi);
      }
      list.replaceWith(replacement);
      const firstP = replacement.querySelector('li p, li');
      if (firstP) placeCaretAtEnd(firstP);
      return;
    }
    const fragment = document.createDocumentFragment();
    let firstParagraph = null;
    for (const li of items) {
      const div = li.querySelector(':scope > div');
      const p = document.createElement('p');
      if (div) {
        const innerPs = Array.from(div.children).filter((c) => c.tagName === 'P');
        if (innerPs.length === 1 && div.children.length === 1) p.innerHTML = innerPs[0].innerHTML;
        else p.innerHTML = div.innerHTML;
      }
      if (!p.innerHTML) p.innerHTML = '<br>';
      if (!firstParagraph) firstParagraph = p;
      fragment.appendChild(p);
    }
    list.replaceWith(fragment);
    if (firstParagraph) placeCaretAtEnd(firstParagraph);
  }

  function toggleTaskList() {
    ensureFocusInEditor();
    const sel = window.getSelection();
    if (!sel || sel.rangeCount === 0) return;
    if (closestInRoot(sel.getRangeAt(0).commonAncestorContainer, 'ul[data-type="taskList"]')) {
      convertSelectedTaskLists('paragraphs');
      notifyChange(true);
      return;
    }
    const blocks = selectedTopBlocks();
    if (!blocks.length) return;

    const items = [];
    for (const block of blocks) {
      const tag = block.tagName;
      if (tag === 'UL' || tag === 'OL') {
        for (const li of Array.from(block.children).filter((c) => c.tagName === 'LI')) {
          const p = li.querySelector('p');
          items.push({ html: p ? p.innerHTML : li.innerHTML, checked: li.dataset.checked === 'true' });
        }
      } else if (tag !== 'TABLE') {
        items.push({ html: block.innerHTML, checked: false });
      }
    }
    if (!items.length) return;

    const taskList = document.createElement('ul');
    taskList.dataset.type = 'taskList';
    for (const item of items) taskList.appendChild(createTaskItem(item.html, item.checked));

    const first = blocks[0];
    first.parentNode.insertBefore(taskList, first);
    for (const block of blocks) block.remove();

    const firstP = taskList.querySelector('li div p');
    if (firstP) placeCaretAtEnd(firstP);
    notifyChange(true);
  }

  /** Remove one task-list entry (used by the right-click "删除该事项" action). */
  function deleteTaskListItem(item) {
    if (!editable || destroyed || !item || !root.contains(item)) return;
    const list = item.parentElement;
    if (!list) return;
    const next = item.nextElementSibling || item.previousElementSibling;
    item.remove();
    let caretTarget = null;
    if (!list.children.length) {
      const paragraph = document.createElement('p');
      paragraph.innerHTML = '<br>';
      list.replaceWith(paragraph);
      caretTarget = paragraph;
    } else if (next && next.isConnected) {
      caretTarget = next.querySelector(':scope > div > p') || next.querySelector(':scope > div') || next;
    }
    if (caretTarget) placeCaretAtEnd(caretTarget);
    notifyChange(true);
  }

  // ---------------------------------------------------------------- tables ---
  function insertTable(rows = 3, cols = 3) {
    ensureFocusInEditor();
    const existing = new Set(Array.from(root.querySelectorAll('table')));
    let html = '<table class="notes-table"><tbody>';
    for (let r = 0; r < rows; r++) {
      html += '<tr>';
      for (let c = 0; c < cols; c++) {
        const tag = r === 0 ? 'th' : 'td';
        html += `<${tag}><p><br></p></${tag}>`;
      }
      html += '</tr>';
    }
    html += '</tbody></table><p><br></p>';
    let ok = false;
    try {
      ok = document.execCommand('insertHTML', false, html);
    } catch {
      ok = false;
    }
    let table = Array.from(root.querySelectorAll('table')).find((t) => !existing.has(t));
    if (!table) {
      topBlockOf(window.getSelection()?.anchorNode)?.insertAdjacentHTML('afterend', html);
      table = Array.from(root.querySelectorAll('table')).find((t) => !existing.has(t));
    }
    if (!ok && !table) return;
    if (table) {
      const cell = table.querySelector('th p, td p, th, td');
      if (cell) placeCaretAtEnd(cell);
    }
    notifyChange(true);
  }

  function deleteTable(table) {
    const p = document.createElement('p');
    p.innerHTML = '<br>';
    table.replaceWith(p);
    if (!root.children.length) root.appendChild(p);
    placeCaretAtEnd(p);
  }

  function currentCell() {
    const sel = window.getSelection();
    if (!sel || sel.rangeCount === 0) return null;
    return closestInRoot(sel.getRangeAt(0).startContainer, 'td, th');
  }

  function tableAction(action) {
    const cell = currentCell();
    if (!cell) return;
    const table = closestInRoot(cell, 'table');
    if (!table) return;
    const row = cell.parentElement;
    const rows = Array.from(table.querySelectorAll('tr'));
    const colIndex = Array.from(row.children).indexOf(cell);

    if (action === 'addRowBelow') {
      const newRow = document.createElement('tr');
      const count = row.children.length;
      for (let i = 0; i < count; i++) {
        const td = document.createElement('td');
        td.innerHTML = '<p><br></p>';
        newRow.appendChild(td);
      }
      row.after(newRow);
      const target = newRow.children[Math.min(colIndex, count - 1)];
      if (target) placeCaretAtEnd(target.querySelector('p') || target);
    } else if (action === 'addColumnAfter') {
      for (const r of rows) {
        const cells = Array.from(r.children);
        const ref = cells[Math.min(colIndex, cells.length - 1)];
        if (!ref) continue;
        const newCell = document.createElement(ref.tagName === 'TH' ? 'th' : 'td');
        newCell.innerHTML = '<p><br></p>';
        ref.after(newCell);
      }
      const moved = cell.nextElementSibling;
      if (moved) placeCaretAtEnd(moved.querySelector('p') || moved);
    } else if (action === 'deleteRow') {
      if (rows.length <= 1) {
        deleteTable(table);
      } else {
        const next = row.nextElementSibling || row.previousElementSibling;
        row.remove();
        const nextRow = next && next.isConnected ? next : table.querySelector('tr');
        const target = nextRow && (nextRow.children[Math.min(colIndex, nextRow.children.length - 1)] || nextRow.children[0]);
        if (target) placeCaretAtEnd(target.querySelector('p') || target);
      }
    } else if (action === 'deleteColumn') {
      const columnCount = Math.max(...rows.map((r) => r.children.length));
      if (columnCount <= 1) {
        deleteTable(table);
      } else {
        for (const r of rows) {
          const target = r.children[colIndex];
          if (target) target.remove();
        }
        const activeRow = row.isConnected ? row : table.querySelector('tr');
        const target = activeRow && (activeRow.children[Math.min(colIndex, activeRow.children.length - 1)] || activeRow.children[0]);
        if (target) placeCaretAtEnd(target.querySelector('p') || target);
      }
    } else if (action === 'deleteTable') {
      deleteTable(table);
    }
    notifyChange(true);
  }

  // ----------------------------------------------------------------- links ---
  function applyLink({ url, label, hasSelection }) {
    restoreSelection();
    if (hasSelection) {
      document.execCommand('createLink', false, url);
      normalizeAnchors();
    } else {
      const anchorHtml = `<a href="${escapeAttr(url)}" target="_blank" rel="noopener noreferrer">${escapeHtml(label || url)}</a>`;
      if (!document.execCommand('insertHTML', false, anchorHtml)) {
        root.insertAdjacentHTML('beforeend', anchorHtml);
      }
      normalizeAnchors();
    }
    notifyChange(true);
    saveSelection();
  }

  function removeLink() {
    restoreSelection();
    try {
      document.execCommand('unlink');
    } catch {
      // ignore
    }
    normalizeAnchors();
    notifyChange(true);
  }

  // ---------------------------------------------------------------- images ---
  function insertImage(url, alt = '') {
    ensureFocusInEditor();
    const html = `<img src="${escapeAttr(url)}" alt="${escapeAttr(alt)}">`;
    if (!document.execCommand('insertHTML', false, html)) {
      const target = topBlockOf(window.getSelection()?.anchorNode);
      if (target) target.insertAdjacentHTML('afterend', html);
      else root.insertAdjacentHTML('beforeend', html);
    }
    notifyChange(true);
  }

  // ------------------------------------------------------- search highlight ---
  const HIGHLIGHT_NAME = 'macnotes-search';
  function clearSearchHighlights() {
    try {
      if (typeof CSS !== 'undefined' && CSS.highlights) CSS.highlights.delete(HIGHLIGHT_NAME);
    } catch {
      // ignore
    }
  }

  function setSearchHighlights(tokens) {
    clearSearchHighlights();
    if (!tokens || tokens.length === 0 || destroyed) return;
    if (typeof CSS === 'undefined' || !CSS.highlights || typeof Highlight === 'undefined') return;
    const pattern = tokens
      .filter(Boolean)
      .slice()
      .sort((a, b) => b.length - a.length)
      .map((term) => term.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
      .join('|');
    if (!pattern) return;
    const matcher = new RegExp(pattern, 'gi');
    const ranges = [];
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    let current = walker.nextNode();
    while (current && ranges.length < 600) {
      const content = current.nodeValue || '';
      if (content) {
        matcher.lastIndex = 0;
        let match = matcher.exec(content);
        while (match && ranges.length < 600) {
          if (match[0].length > 0) {
            const range = document.createRange();
            range.setStart(current, match.index);
            range.setEnd(current, match.index + match[0].length);
            ranges.push(range);
          }
          if (match.index + match[0].length >= content.length) break;
          match = matcher.exec(content);
        }
      }
      current = walker.nextNode();
    }
    if (!ranges.length) return;
    try {
      CSS.highlights.set(HIGHLIGHT_NAME, new Highlight(...ranges));
    } catch (error) {
      console.warn('[editor] search highlight unsupported', error);
      return;
    }
    const scrollContainer = root.closest('.editor-scroll');
    if (scrollContainer) {
      const rect = ranges[0].getBoundingClientRect();
      const containerRect = scrollContainer.getBoundingClientRect();
      if (rect.top < containerRect.top + 40 || rect.bottom > containerRect.bottom - 60) {
        const top = scrollContainer.scrollTop + rect.top - containerRect.top - 150;
        scrollContainer.scrollTo({ top: Math.max(0, top), behavior: 'smooth' });
      }
    }
  }

  // --------------------------------------------------------------- events ----
  function onInput() {
    root.classList.toggle('is-empty', computeEmpty());
    notifyChange(false);
  }

  function onKeyDown(event) {
    if (event.isComposing) return;
    const li = closestInRoot(event.target, 'li[data-type="taskItem"]');
    if (!li) return;
    const contentHost = li.querySelector(':scope > div > p') || li.querySelector(':scope > div');
    const text = contentHost ? (contentHost.textContent || '').trim() : '';
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      const list = li.parentElement;
      if (!text) {
        const paragraph = document.createElement('p');
        paragraph.innerHTML = '<br>';
        list.parentNode.insertBefore(paragraph, list.nextSibling);
        list.removeChild(li);
        if (!list.children.length) list.remove();
        placeCaret(paragraph, 0);
      } else {
        const newItem = createTaskItem('', false);
        li.after(newItem);
        const p = newItem.querySelector('p');
        placeCaret(p, 0);
      }
      notifyChange(true);
      return;
    }
    if (event.key === 'Backspace' && !event.shiftKey && !text) {
      const sel = window.getSelection();
      if (sel && sel.isCollapsed) {
        event.preventDefault();
        const list = li.parentElement;
        const paragraph = document.createElement('p');
        paragraph.innerHTML = '<br>';
        list.parentNode.insertBefore(paragraph, list.nextSibling);
        list.removeChild(li);
        if (!list.children.length) list.remove();
        placeCaret(paragraph, 0);
        notifyChange(true);
      }
    }
  }

  function onClick(event) {
    const target = event.target;
    if (target instanceof HTMLInputElement && target.type === 'checkbox') {
      const li = target.closest('li[data-type="taskItem"]');
      if (li && root.contains(li)) {
        li.dataset.checked = target.checked ? 'true' : 'false';
        if (target.checked) target.setAttribute('checked', 'checked');
        else target.removeAttribute('checked');
        notifyChange(true);
      }
      return;
    }
    const anchor = target.closest && target.closest('a');
    if (anchor && root.contains(anchor) && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      const href = anchor.getAttribute('href');
      if (href) onOpenExternal?.(href);
    }
  }

  function onPaste(event) {
    if (!editable || !event.clipboardData) return;
    const items = Array.from(event.clipboardData.items || []);
    const item = items.find((entry) => entry.kind === 'file' && entry.type.startsWith('image/'));
    if (item) {
      const file = item.getAsFile();
      if (file) {
        event.preventDefault();
        event.stopPropagation();
        onSaveImage?.(file);
        return;
      }
    }
    // Strip inline styles/scripts from pasted HTML while keeping structure.
    const html = event.clipboardData.getData('text/html');
    if (html) {
      event.preventDefault();
      const template = document.createElement('template');
      template.innerHTML = html;
      sanitizeDom(template.content);
      template.content.querySelectorAll('[style]').forEach((el) => el.removeAttribute('style'));
      document.execCommand('insertHTML', false, template.innerHTML);
      notifyChange(true);
    }
  }

  function onDrop(event) {
    if (!editable || !event.dataTransfer) return;
    const files = Array.from(event.dataTransfer.files || []);
    const file = files.find((entry) => entry.type.startsWith('image/'));
    if (!file) return;
    event.preventDefault();
    const caret = document.caretRangeFromPoint ? document.caretRangeFromPoint(event.clientX, event.clientY) : null;
    if (caret && root.contains(caret.startContainer)) {
      const sel = window.getSelection();
      sel.removeAllRanges();
      sel.addRange(caret);
      savedRange = caret.cloneRange();
    }
    onSaveImage?.(file);
  }

  function onMouseDown(event) {
    if (!editable) return;
    const label = event.target.closest && event.target.closest('ul[data-type="taskList"] li > label');
    if (!label) return;
    // Let the checkbox itself toggle, but keep other label clicks from
    // moving the caret inside the non-editable label.
    const input = label.querySelector('input[type="checkbox"]');
    if (event.target !== input) event.preventDefault();
  }

  function onSelectionChange() {
    if (selectionInRoot()) saveSelection();
  }

  root.addEventListener('input', onInput);
  root.addEventListener('keydown', onKeyDown);
  root.addEventListener('click', onClick);
  root.addEventListener('paste', onPaste);
  root.addEventListener('drop', onDrop);
  root.addEventListener('mousedown', onMouseDown);
  document.addEventListener('selectionchange', onSelectionChange);

  return {
    root,
    getHtml() {
      return serialize().html;
    },
    getText() {
      return serialize().text;
    },
    focus() {
      ensureFocusInEditor();
    },
    focusStart() {
      const first = root.firstElementChild || root;
      root.focus();
      const sel = window.getSelection();
      const range = document.createRange();
      range.selectNodeContents(first);
      range.collapse(true);
      sel.removeAllRanges();
      sel.addRange(range);
      savedRange = range.cloneRange();
    },
    focusEnd() {
      const last = root.lastElementChild || root;
      placeCaretAtEnd(last);
    },
    saveSelection,
    restoreSelection,
    getFormatState,
    getLinkInfo,
    toggleBold: () => toggleInline('bold'),
    toggleItalic: () => toggleInline('italic'),
    toggleUnderline: () => toggleInline('underline'),
    toggleStrike: () => toggleInline('strikeThrough'),
    toggleHighlight,
    toggleBulletList,
    toggleOrderedList,
    toggleTaskList,
    deleteTaskListItem,
    setParagraph: () => setBlock('P'),
    setHeading: (level) => setBlock(`H${level}`),
    toggleCodeBlock: () => setBlock('PRE'),
    toggleBlockquote: () => setBlock('BLOCKQUOTE'),
    insertTable,
    tableAction,
    applyLink,
    removeLink,
    insertImage,
    setSearchHighlights,
    destroy() {
      destroyed = true;
      clearSearchHighlights();
      root.removeEventListener('input', onInput);
      root.removeEventListener('keydown', onKeyDown);
      root.removeEventListener('click', onClick);
      root.removeEventListener('paste', onPaste);
      root.removeEventListener('drop', onDrop);
      root.removeEventListener('mousedown', onMouseDown);
      document.removeEventListener('selectionchange', onSelectionChange);
    },
  };
}
