import { oneDark } from '@codemirror/theme-one-dark'
import { CrepeBuilder } from '@milkdown/crepe/builder'
import { blockEdit } from '@milkdown/crepe/feature/block-edit'
import { codeMirror, setCodeMirrorTheme } from '@milkdown/crepe/feature/code-mirror'
import { cursor } from '@milkdown/crepe/feature/cursor'
import { imageBlock } from '@milkdown/crepe/feature/image-block'
import { linkTooltip } from '@milkdown/crepe/feature/link-tooltip'
import { listItem } from '@milkdown/crepe/feature/list-item'
import { placeholder } from '@milkdown/crepe/feature/placeholder'
import { table } from '@milkdown/crepe/feature/table'
import { keymapRef, toolbar } from '@milkdown/crepe/feature/toolbar'
import { editorViewCtx, parserCtx, remarkCtx, remarkStringifyOptionsCtx, serializerCtx } from '@milkdown/kit/core'
import { bulletListSchema, hardbreakSchema, listItemSchema } from '@milkdown/kit/preset/commonmark'
import { remarkGFMPlugin } from '@milkdown/kit/preset/gfm'
import { wrapIn } from '@milkdown/kit/prose/commands'
import { InputRule } from '@milkdown/kit/prose/inputrules'
import { liftListItem } from '@milkdown/kit/prose/schema-list'
import { NodeSelection, Plugin, PluginKey } from '@milkdown/kit/prose/state'
import { Decoration, DecorationSet } from '@milkdown/kit/prose/view'
import { $inputRule, $prose, $remark, $useKeymap } from '@milkdown/kit/utils'
import { defaultHandlers } from 'mdast-util-to-markdown'
import '@milkdown/crepe/theme/common/prosemirror.css'
import '@milkdown/crepe/theme/common/reset.css'
import '@milkdown/crepe/theme/common/block-edit.css'
import '@milkdown/crepe/theme/common/code-mirror.css'
import '@milkdown/crepe/theme/common/cursor.css'
import '@milkdown/crepe/theme/common/image-block.css'
import '@milkdown/crepe/theme/common/link-tooltip.css'
import '@milkdown/crepe/theme/common/list-item.css'
import '@milkdown/crepe/theme/common/placeholder.css'
import '@milkdown/crepe/theme/common/toolbar.css'
import '@milkdown/crepe/theme/common/table.css'
import './style.css'
import { contractView } from './odcs.js'
import { breaksInCells, cellBreak } from './cells.js'
import { added } from './changed.js'
import { parseLog, parsePatch, parseStatus } from './gitparse.js'
import { connect, MAKE_KEY, unlock } from './sealed.js'
import { cutHeader, splice, styleOf } from './splice.js'

const REWRITE = 'a save rewrites the whole file in the style of the editor.'
const BULLET = '• '
const BULLET_ICON =
  '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><circle cx="4.5" cy="6" r="1.5"/><circle cx="4.5" cy="12" r="1.5"/><circle cx="4.5" cy="18" r="1.5"/><path d="M8.5 5h12v2h-12zm0 6h12v2h-12zm0 6h12v2h-12z"/></svg>'
const $ = (id) => document.getElementById(id)
const h = (tag, props = {}, ...kids) => {
  const element = Object.assign(document.createElement(tag), props)
  element.append(...kids)
  return element
}
const hash = new URLSearchParams(location.hash.slice(1))
const token = hash.get('t') ?? ''
const secret = hash.get('k')
const scheme = matchMedia('(prefers-color-scheme: dark)')

let crepe = null
let doc = null
let viewing = null
let mermaidReady = null
let drawn = 0
let checking = false
let pictures = []
let send = secret ? locked : plain

function api(method, route, query = {}, options = {}) {
  const search = Object.entries(query)
    .map(([key, value]) => `${key}=${encodeURIComponent(value)}`)
    .join('&')
  return send(method, `${route}?${search}`, options)
}

function plain(method, url, { version, body }) {
  const headers = { 'X-Token': token }
  if (version) headers['X-Version'] = version
  return fetch(`/api/${url}`, { method, headers, body })
}

function locked() {
  throw new Error('this page is locked. Reload it to unlock it with your key.')
}

function note(text = '', ...actions) {
  $('notice').hidden = !text
  $('notice').replaceChildren(text, ...actions.map(([label, act]) => h('button', { type: 'button', textContent: label, onclick: guard(act) })))
}

function guard(act) {
  return async (...args) => {
    try {
      await act(...args)
    } catch (error) {
      note(`Something went wrong: ${error.message ?? error}`)
    }
  }
}

const inEditor = (act) => crepe.editor.action(act)
const normalize = (text) => inEditor((ctx) => ctx.get(serializerCtx)(ctx.get(parserCtx)(text)))
const spansOf = (text) =>
  inEditor((ctx) =>
    ctx
      .get(remarkCtx)
      .parse(text)
      .children.map((node) => ({ start: node.position.start.offset, end: node.position.end.offset })),
  )
const blocksOf = (text) => spansOf(text).map((span) => text.slice(span.start, span.end))

const unitKeys = new WeakMap()

function unitsOf(root) {
  const units = []
  root.descendants((node, pos, parent, index) => {
    if (!node.isTextblock && !node.isAtom) return true
    if (node.isAtom || node.content.size) {
      if (!unitKeys.has(node)) unitKeys.set(node, JSON.stringify(node.toJSON(), (name, value) => (name === 'id' ? undefined : value)))
      const checked = index === 0 && parent.type.name === 'list_item' ? parent.attrs.checked : ''
      units.push({ from: pos, to: pos + node.nodeSize, key: unitKeys.get(node) + checked })
    }
    return false
  })
  return units
}

const changes = new PluginKey('changes')
const marking = $prose(
  () =>
    new Plugin({
      key: changes,
      state: {
        init: () => ({ base: null, marks: DecorationSet.empty }),
        apply(tr, value, _before, state) {
          const base = tr.getMeta(changes) ?? value.base
          if (!base || (base === value.base && !tr.docChanged)) return { base, marks: value.marks }
          const units = unitsOf(state.doc)
          const fresh = added(base, units.map((unit) => unit.key))
          const marks = units.filter((_, at) => fresh.has(at)).map((unit) => Decoration.node(unit.from, unit.to, { class: 'changed' }))
          return { base, marks: DecorationSet.create(state.doc, marks) }
        },
      },
      props: { decorations: (state) => changes.getState(state).marks },
    }),
)

const CELL = /^table_(cell|header)$/
const inCell = ($pos) => $pos.depth > 1 && CELL.test($pos.node(-1).type.name)
const picksWholeCell = (tr) => !tr.docChanged && tr.selection instanceof NodeSelection && CELL.test(tr.selection.$from.parent.type.name)
const caretInCell = $prose(() => new Plugin({ filterTransaction: (tr) => !picksWholeCell(tr) }))

function lineStart($pos) {
  let start = 0
  $pos.parent.forEach((node, offset) => {
    if (node.type.name === 'hardbreak' && offset < $pos.parentOffset) start = offset + 1
  })
  return $pos.start() + start
}

function inBullets($pos) {
  for (let depth = $pos.depth; depth > 0; depth--) {
    const name = $pos.node(depth).type.name
    if (name.endsWith('_list')) return name === 'bullet_list'
  }
  return false
}

function hasBullet(state) {
  const { $from } = state.selection
  if (!inCell($from)) return inBullets($from)
  const at = lineStart($from)
  return state.doc.textBetween(at, Math.min(at + BULLET.length, $from.end())) === BULLET
}

const toggleBullet = (ctx) => (state, dispatch) => {
  const { $from } = state.selection
  if (!inCell($from)) {
    const act = inBullets($from) ? liftListItem(listItemSchema.type(ctx)) : wrapIn(bulletListSchema.type(ctx))
    return act(state, dispatch)
  }
  const at = lineStart($from)
  dispatch?.(hasBullet(state) ? state.tr.delete(at, at + BULLET.length) : state.tr.insertText(BULLET, at))
  return true
}

const cellBreaks = $remark('cellBreaks', () => () => (tree) => breaksInCells(tree))
const cellBullet = $inputRule(
  () =>
    new InputRule(/[-+*] $/, (state, _match, start, end) => {
      const $at = state.doc.resolve(start)
      if (!inCell($at) || ($at.nodeBefore && $at.nodeBefore.type.name !== 'hardbreak')) return null
      return state.tr.insertText(BULLET, start, end)
    }),
)
const keys = $useKeymap('folioKeys', {
  ToggleBullet: { shortcuts: 'Mod-Shift-8', command: toggleBullet },
  BreakInCell: {
    shortcuts: 'Shift-Enter',
    priority: 100,
    command: (ctx) => (state, dispatch) => {
      const { $from, $to } = state.selection
      if (!inCell($from) || !$from.sameParent($to)) return false
      dispatch?.(state.tr.replaceSelectionWith(hardbreakSchema.type(ctx).create(), false).scrollIntoView())
      return true
    },
  },
})

async function markChanges(row, before) {
  if (doc.contract) return
  const editor = crepe
  if (row) {
    const response = await api('GET', 'show', { rev: row.sha, path: row.name })
    if (response.ok) before = cutHeader(decode(await response.arrayBuffer()).text).body
  }
  if (crepe !== editor || before === null) return
  inEditor((ctx) => {
    const view = ctx.get(editorViewCtx)
    view.dispatch(view.state.tr.setMeta(changes, unitsOf(ctx.get(parserCtx)(before)).map((unit) => unit.key)))
  })
}

function mapSource(body) {
  const spans = spansOf(body)
  const base = crepe.getMarkdown()
  const shown = blocksOf(base)
  let used = 0
  const keys = spans.map((span) => {
    let visible = true
    try {
      visible = normalize(body.slice(span.start, span.end)).trim() !== ''
    } catch {
      visible = true
    }
    return visible ? (shown[used++] ?? '') : null
  })
  return { spans, keys, base, mapped: used === shown.length }
}

function loadMermaid() {
  mermaidReady ??= new Promise((resolve, reject) => {
    const onload = () => {
      globalThis.mermaid.initialize({ startOnLoad: false, securityLevel: 'strict' })
      resolve(globalThis.mermaid)
    }
    document.head.append(h('script', { src: '/mermaid.js', onload, onerror: () => reject(new Error('the diagram code did not load')) }))
  })
  return mermaidReady
}

function renderPreview(language, content, apply) {
  if (language !== 'mermaid') return null
  loadMermaid()
    .then((mermaid) => mermaid.render(`diagram-${drawn++}`, content))
    .then(
      ({ svg }) => apply(svg),
      (error) => apply(h('pre', { className: 'diagram-error', textContent: String(error.message ?? error) })),
    )
}

function imageAddress(url) {
  if (/^([a-z][a-z0-9+.-]*:|\/\/)/i.test(url) || !doc) return url
  const folder = doc.path.split('/').slice(0, -1).map(encodeURIComponent).join('/')
  return '/raw' + new URL(url, `http://folio.invalid/${folder}${folder ? '/' : ''}`).pathname
}

async function sealedImage(url) {
  const address = imageAddress(url)
  if (!address.startsWith('/raw/')) return address
  const response = await send('GET', address.slice(1), {})
  const picture = URL.createObjectURL(await response.blob())
  pictures.push(picture)
  return picture
}

async function mount(body, readonly) {
  if (crepe) await crepe.destroy()
  for (const picture of pictures.splice(0)) URL.revokeObjectURL(picture)
  if (doc.contract) {
    crepe = null
    $('editor').replaceChildren(contractView(h, body))
    return showPage()
  }
  $('editor').replaceChildren()
  const style = styleOf(body)
  crepe = new CrepeBuilder({ root: $('editor'), defaultValue: body })
    .addFeature(codeMirror, { previewOnlyByDefault: true, renderPreview, theme: isDark() ? oneDark : [] })
    .addFeature(imageBlock, { proxyDomURL: secret ? sealedImage : imageAddress })
    .addFeature(blockEdit)
    .addFeature(cursor, { virtual: false })
    .addFeature(linkTooltip)
    .addFeature(listItem)
    .addFeature(placeholder)
    .addFeature(table)
    .addFeature(toolbar, {
      buildToolbar: (builder) =>
        builder.addGroup('list', 'List').addItem('bullet', {
          icon: BULLET_ICON,
          label: 'Bullet list',
          keymap: keymapRef(keys.key, 'ToggleBullet'),
          active: (ctx) => hasBullet(ctx.get(editorViewCtx).state),
          onRun: (ctx) => {
            const view = ctx.get(editorViewCtx)
            toggleBullet(ctx)(view.state, view.dispatch)
          },
        }),
    })
  crepe.editor.config((ctx) => {
    ctx.update(remarkStringifyOptionsCtx, (options) => ({
      ...options,
      bullet: style.bullet,
      rule: style.rule,
      handlers: { ...options.handlers, break: cellBreak(defaultHandlers.break) },
    }))
    ctx.set(remarkGFMPlugin.options.key, { tablePipeAlign: false })
  })
  crepe.editor.use(marking).use(caretInCell).use(cellBreaks).use(cellBullet).use(keys)
  await crepe.create()
  crepe.setReadonly(readonly)
  crepe.on((listener) => listener.markdownUpdated(refresh))
  showPage()
}

function showPage() {
  $('editor').hidden = false
  $('diff').hidden = true
}

function showPatch(pieces, empty) {
  const kinds = { add: 'ins', del: 'del' }
  const parts = pieces.map((piece) =>
    h(kinds[piece.kind] ?? 'span', { className: piece.kind, textContent: piece.text + (piece.kind === 'hunk' ? '\n' : '') }),
  )
  $('diff').replaceChildren(...(parts.length ? parts : [empty]))
  $('editor').hidden = true
  $('diff').hidden = false
}

const isDirty = () =>
  Boolean(doc) && !viewing && !doc.locked && (crepe.getMarkdown() !== doc.base || $('yaml').value !== doc.header)

function refresh() {
  const state = !doc ? '' : viewing ? 'Old version' : doc.locked ? 'Read-only' : isDirty() ? 'Unsaved' : 'Saved'
  $('state').textContent = state
  $('state').dataset.state = state
  $('save').disabled = state !== 'Unsaved'
  $('name').textContent = doc ? doc.path : 'Pick a file on the left'
  for (const link of $('files').querySelectorAll('button')) link.classList.toggle('open', link.dataset.path === doc?.path)
}

function decode(bytes) {
  try {
    return { text: new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes), valid: true }
  } catch {
    return { text: new TextDecoder('utf-8', { ignoreBOM: true }).decode(bytes), valid: false }
  }
}

function showHeader(header, readonly) {
  $('yaml').value = header
  $('yaml').readOnly = readonly
  $('yaml').rows = Math.min(header.split('\n').length, 14)
  $('header').hidden = !header
}

async function openFile(path) {
  const response = await api('GET', 'file', { path })
  if (!response.ok) return note(`Cannot open ${path}: ${await response.text()}`)
  const { text, valid } = decode(await response.arrayBuffer())
  const contract = /\.odcs(?:\.ya?ml)?$/i.test(path)
  const { header, body } = contract ? { header: '', body: text } : cutHeader(text)
  viewing = null
  doc = { path, contract, body, version: response.headers.get('X-Version'), header, whole: false, locked: true, opened: body, rows: [] }
  await mount(body, true)
  if (!contract) Object.assign(doc, mapSource(body))
  showHeader(header, !valid)
  if (!valid) {
    note('This file is not valid UTF-8, so it is read-only here.')
  } else if (contract) {
    note()
  } else if (!doc.mapped) {
    note(`folio cannot line this file up with the editor block by block. If you edit it, ${REWRITE}`, ['Edit anyway', unlockWhole])
  } else {
    doc.locked = false
    crepe.setReadonly(false)
    note()
  }
  hash.set('f', path)
  history.replaceState(null, '', '#' + hash)
  refresh()
  await loadTimeline()
}

function unlockWhole() {
  doc.locked = false
  doc.whole = true
  crepe.setReadonly(false)
  note()
  refresh()
}

async function put(text, version) {
  const response = await api('PUT', 'file', { path: doc.path }, { body: text, version })
  if (response.status === 409 && version !== 'new') {
    const overwrite = confirm('This file changed on disk after you opened it.\n\nOK: overwrite it with your version.\nCancel: keep editing; nothing is saved.')
    return overwrite ? put(text, response.headers.get('X-Version')) : null
  }
  if (!response.ok) {
    note(`Not saved: ${await response.text()}`)
    return null
  }
  return response.headers.get('X-Version')
}

async function save() {
  if (!isDirty()) return Boolean(doc) && !viewing
  const shown = crepe.getMarkdown()
  let body = shown
  if (!doc.whole) {
    body = splice(doc.body, doc.spans, doc.keys, blocksOf(shown))
    if (normalize(body) !== normalize(shown)) {
      if (!confirm(`folio cannot keep the untouched parts of this file byte for byte. If you go on, ${REWRITE}\n\nSave anyway?`)) return false
      body = shown
    }
  }
  const header = $('yaml').value && !$('yaml').value.endsWith('\n') ? $('yaml').value + '\n' : $('yaml').value
  const version = await put(header + body, doc.version)
  if (!version) return false
  $('yaml').value = header
  Object.assign(doc, mapSource(body), { body, header, version })
  if (!doc.mapped) doc.whole = true
  note()
  refresh()
  await loadTimeline()
  return true
}

async function checkDisk() {
  if (!doc || viewing || document.hidden || checking) return
  checking = true
  try {
    const response = await api('GET', 'file', { path: doc.path })
    if (!response.ok || response.headers.get('X-Version') === doc.version) return
    if (isDirty()) note('This file changed on disk while you have unsaved edits. Saving will ask which version to keep.')
    else await openFile(doc.path)
  } finally {
    checking = false
  }
}

function fileTree(paths) {
  const top = h('div')
  const folders = new Map([['', top]])
  const folderOf = (name) => {
    if (!folders.has(name)) {
      const box = h('details', { open: true }, h('summary', { textContent: name.split('/').at(-1) }))
      folderOf(name.split('/').slice(0, -1).join('/')).append(box)
      folders.set(name, box)
    }
    return folders.get(name)
  }
  for (const path of paths) {
    const parts = path.split('/')
    const link = h('button', { type: 'button', textContent: parts.at(-1), title: path, onclick: guard(() => pick(path)) })
    link.dataset.path = path
    folderOf(parts.slice(0, -1).join('/')).append(link)
  }
  return top
}

async function loadFiles() {
  const response = await api('GET', 'files')
  if (!response.ok) return note('Open the link that "folio start" printed: this page needs its token.')
  const listed = await response.text()
  const paths = listed ? listed.split('\0') : []
  $('files').replaceChildren(paths.length ? fileTree(paths) : h('p', { textContent: 'No Markdown or ODCS files here yet.' }))
  refresh()
}

async function pick(path) {
  if (isDirty() && !confirm(`Leave ${doc.path} without saving your changes?`)) return
  await openFile(path)
}

async function newNote() {
  if (isDirty() && !confirm(`Leave ${doc.path} without saving your changes?`)) return
  const path = prompt('Path of the new note, ending in .md', 'untitled.md')?.trim()
  if (!path) return
  const title = path.split('/').at(-1).replace(/\.(md|markdown)$/i, '')
  const response = await api('PUT', 'file', { path }, { body: `# ${title}\n`, version: 'new' })
  if (!response.ok) return note(`Cannot create ${path}: ${await response.text()}`)
  await loadFiles()
  await openFile(path)
}

function stamp(date) {
  return new Date(date).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' })
}

async function loadTimeline() {
  const opened = doc
  const path = doc.path
  const [status, log] = await Promise.all([api('GET', 'status', { path }), api('GET', 'log', { path })])
  if (doc !== opened) return
  if (status.status === 404) {
    $('working').replaceChildren(h('p', { textContent: 'This folder is not a git repository, so there is no timeline.' }))
    $('commits').replaceChildren()
    return markChanges(null, doc.opened)
  }
  const state = parseStatus(await status.text())
  const rows = parseLog(await log.text())
  const words = { clean: 'no changes since the last commit', changed: 'changed, not committed', new: 'new, not committed' }
  const tools = []
  if (state !== 'clean') {
    tools.push(h('button', { type: 'button', textContent: 'Show changes', onclick: guard(() => showWorkingChanges(state)) }))
    if (!doc.contract) {
      const message = h('input', { type: 'text', placeholder: 'Commit message', ariaLabel: 'Commit message' })
      tools.push(message, h('button', { type: 'button', textContent: 'Commit this file', onclick: guard(() => commit(message.value)) }))
    }
  }
  const backToWork = () => (viewing ? openFile(path) : showPageAndClear())
  $('working').replaceChildren(rowButton('', 'Working copy', words[state], backToWork), ...tools)
  $('commits').replaceChildren(
    ...rows.map((row) =>
      h('li', {}, rowButton(row.sha, row.subject, `${row.sha.slice(0, 7)} · ${stamp(row.date)} · ${row.author}`, () => view(row))),
    ),
  )
  markViewed()
  doc.rows = rows
  await markChanges(rows[0], doc.opened)
}

function rowButton(sha, title, detail, act) {
  const row = h('button', { type: 'button', className: 'row', onclick: guard(act) }, h('b', { textContent: title }), h('span', { textContent: detail }))
  row.dataset.sha = sha
  return row
}

function markViewed() {
  for (const row of $('timeline').querySelectorAll('.row')) row.classList.toggle('open', row.dataset.sha === (viewing?.sha ?? ''))
}

async function showWorkingChanges(state) {
  if (isDirty() && !(await save())) return
  if (state === 'new') {
    showPatch([{ kind: 'add', text: doc.header + doc.body }], '')
  } else {
    const response = await api('GET', 'patch', { path: doc.path })
    showPatch(parsePatch(await response.text()), 'No changes since the last commit.')
  }
  note('Changes in the working copy since the last commit.', ['Back to the page', showPageAndClear])
}

function showPageAndClear() {
  showPage()
  note()
}

async function commit(message) {
  if (!message.trim()) return note('Write a commit message first.')
  if (!(await save())) return
  const response = await api('POST', 'commit', { path: doc.path }, { body: message })
  const said = await response.text()
  note(response.ok ? `Committed: ${message.trim()}` : `Git did not commit: ${said}`)
  await loadTimeline()
}

async function view(row) {
  if (isDirty()) return note('Save your changes before you look at an older version.')
  const response = await api('GET', 'show', { rev: row.sha, path: row.name })
  if (!response.ok) return note(`Cannot read that version: ${await response.text()}`)
  const bytes = await response.arrayBuffer()
  const text = decode(bytes).text
  const { header, body } = doc.contract ? { header: '', body: text } : cutHeader(text)
  viewing = { ...row, bytes }
  await mount(body, true)
  showHeader(header, true)
  viewBanner()
  refresh()
  markViewed()
  await markChanges(doc.rows[doc.rows.indexOf(row) + 1], null)
}

function viewBanner() {
  note(
    `Version ${viewing.sha.slice(0, 7)} of ${stamp(viewing.date)}: ${viewing.subject}`,
    ['Back to the working copy', () => openFile(doc.path)],
    ['Show changes', showCommitChanges],
    ...(doc.contract ? [] : [['Restore this version', restore]]),
  )
}

async function showCommitChanges() {
  const response = await api('GET', 'patch', { rev: viewing.sha, path: viewing.name })
  showPatch(parsePatch(await response.text()), 'This commit did not change the text of this file.')
  note(
    `What commit ${viewing.sha.slice(0, 7)} changed: ${viewing.subject}`,
    ['Show the page', () => (showPage(), viewBanner())],
    ['Back to the working copy', () => openFile(doc.path)],
  )
}

async function restore() {
  const sure = confirm(`Put version ${viewing.sha.slice(0, 7)} back as ${doc.path}?\n\nThe file on disk is replaced. Nothing is committed, so git can still undo it.`)
  if (!sure) return
  const check = await api('GET', 'file', { path: doc.path })
  const version = await put(viewing.bytes, check.ok ? check.headers.get('X-Version') : 'new')
  if (version) await openFile(doc.path)
}

function isDark() {
  return (hash.get('theme') ?? (scheme.matches ? 'dark' : 'light')) === 'dark'
}

function paint() {
  const dark = isDark()
  document.documentElement.dataset.theme = dark ? 'dark' : 'light'
  $('dark').setAttribute('aria-pressed', dark)
  crepe?.editor.action(setCodeMirrorTheme(dark ? oneDark : []))
}

$('save').onclick = guard(save)
$('new').onclick = guard(newNote)
$('yaml').oninput = refresh
for (const [side, usual] of [['tree', true], ['timeline', false]]) {
  const button = $(`toggle-${side}`)
  const show = (open) => {
    $(side).hidden = !open
    button.setAttribute('aria-expanded', open)
    if (open === usual) hash.delete(side)
    else hash.set(side, open ? 'on' : 'off')
    history.replaceState(null, '', '#' + hash)
  }
  button.onclick = () => show($(side).hidden)
  show(hash.has(side) ? hash.get(side) === 'on' : usual)
}
$('dark').onclick = () => {
  hash.set('theme', isDark() ? 'light' : 'dark')
  history.replaceState(null, '', '#' + hash)
  paint()
}
scheme.onchange = paint
paint()
addEventListener('keydown', (event) => {
  if ((event.metaKey || event.ctrlKey) && event.key === 's') {
    event.preventDefault()
    guard(save)()
  }
})
addEventListener('beforeunload', (event) => {
  if (isDirty()) event.preventDefault()
})
addEventListener('focus', guard(checkDisk))
document.addEventListener('visibilitychange', guard(checkDisk))

function askForKey() {
  if (!crypto.subtle) throw new Error('encrypted messages need an https:// address or localhost.')
  note('This page is locked. Reload it to unlock it with your key.')
  $('make-key').textContent = MAKE_KEY
  $('unlock').showModal()
  return new Promise((resolve) => {
    $('unlock').querySelector('form').onsubmit = async (event) => {
      event.preventDefault()
      $('refused').textContent = ''
      try {
        send = await connect(await unlock(await $('key').files[0].text(), $('passphrase').value), secret)
      } catch (error) {
        $('refused').textContent = error.message
        return
      }
      $('passphrase').value = ''
      $('unlock').close()
      note()
      resolve()
    }
  })
}

guard(async () => {
  if (secret) await askForKey()
  await loadFiles()
  if (hash.get('f')) await openFile(hash.get('f'))
})()
