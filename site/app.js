'use strict'
const $ = id => document.getElementById(id)
const all = q => [...document.querySelectorAll(q)]
const root = document.documentElement

// Dark or light, as in the app's settings.
function look(name) {
  root.dataset.theme = name
  for (const b of all('[data-look]')) b.setAttribute('aria-pressed', b.dataset.look === name)
}
look(root.dataset.theme)
for (const b of all('[data-look]')) {
  b.onclick = () => {
    look(b.dataset.look)
    try { localStorage.setItem('theme', b.dataset.look) } catch {}
  }
}

// Screens, one at a time. Arrow keys move between them.
const tabs = all('[role=tab]')
function open(tab) {
  for (const t of tabs) {
    const on = t === tab
    t.setAttribute('aria-selected', on)
    t.tabIndex = on ? 0 : -1
    $(t.getAttribute('aria-controls')).hidden = !on
  }
  // On a phone they don't all fit in the row, which scrolls. Only sideways, never the page.
  const row = tab.parentElement
  row.scrollLeft = tab.offsetLeft - row.offsetLeft - (row.clientWidth - tab.offsetWidth) / 2
}
tabs.forEach((t, i) => {
  t.onclick = () => open(t)
  t.onkeydown = e => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key]
    if (!step) return
    const next = tabs[(i + step + tabs.length) % tabs.length]
    open(next)
    next.focus()
  }
})

const WHEN = {
  hand: 'It runs only when you press Run.',
  once: 'It runs on one day, at the time you choose.',
  repeat: 'It runs daily, weekly, monthly, or every few hours or minutes.',
  changes: 'It runs whenever a file is added or changed in the folder, or in the folders inside it.',
}
for (const r of all('[name=when]')) r.onchange = () => { $('when').textContent = WHEN[r.value] }

for (const b of all('[data-widget]')) {
  b.onclick = () => {
    $('widget-shot').src = `img/widget-${b.dataset.widget}.webp`
    for (const o of all('[data-widget]')) o.setAttribute('aria-pressed', o === b)
  }
}

// The bar marks the part of the page that is being read.
const links = all('.bar nav a')
function mark(link) {
  for (const a of links) {
    a.classList.toggle('on', a === link)
    if (a === link) a.setAttribute('aria-current', 'true')
    else a.removeAttribute('aria-current')
  }
}
const seen = new IntersectionObserver(entries => {
  for (const e of entries) {
    if (e.isIntersecting) mark(links.find(a => a.hash === '#' + e.target.id))
  }
}, { rootMargin: '-30% 0px -60%' })
for (const a of links) seen.observe(document.querySelector(a.hash))
// The last part may be too short to get that far up.
addEventListener('scroll', () => {
  if (innerHeight + scrollY >= root.scrollHeight - 4) mark(links.at(-1))
}, { passive: true })

// What each file of a release is, by the end of its name.
const KINDS = [
  { end: '-windows-x64-setup.exe', os: 'windows', name: 'Windows', what: 'Installer' },
  { end: '-windows-x64-portable.zip', os: 'windows', name: 'Windows, portable', what: 'Everything in one folder' },
  { end: '-macos-arm64.dmg', os: 'mac', name: 'macOS, Apple chip', what: 'M1 or newer' },
  { end: '-macos-x64.dmg', os: 'mac', name: 'macOS, Intel', what: 'Disk image' },
  { end: '-linux-x64.AppImage', os: 'linux', name: 'Linux', what: 'AppImage' },
  { end: '-linux-x64.tar.gz', os: 'server', name: 'Linux server', what: 'Without a window' },
  { end: '-windows-x64.zip', os: '', name: 'Windows server', what: 'Without a window' },
]

function system() {
  const p = navigator.userAgent
  if (/Android|iPhone|iPad/.test(p)) return ''
  return /Windows/.test(p) ? 'windows' : /Mac/.test(p) ? 'mac' : /Linux|X11/.test(p) ? 'linux' : ''
}

function make(tag, text, name) {
  const e = document.createElement(tag)
  if (text) e.textContent = text
  if (name) e.className = name
  return e
}

// The command for each system, and the button beside it.
const PAGE = 'https://habitual69.github.io/remotarium/'
const SHELL = `curl -fsSL ${PAGE}install.sh | sh`
const COMMANDS = {
  windows: [`irm ${PAGE}install.ps1 | iex`, 'Paste it into PowerShell.'],
  mac: [SHELL, 'Paste it into Terminal.'],
  linux: [SHELL, 'Paste it into a terminal.'],
  server: [`${SHELL} -s -- --server`, 'Without a window. Paste it into a terminal.'],
}
let chosen = system() || 'windows'
let found = null

function choose(name) {
  chosen = name
  for (const b of all('[data-system]')) b.setAttribute('aria-pressed', b.dataset.system === name)
  const [command, where] = COMMANDS[name]
  $('command').textContent = command
  $('command').scrollLeft = 0
  // Browsers don't tell which chip a Mac has, so there the person chooses from the list.
  const file = name !== 'mac' && found?.files.find(f => f.os === name)
  $('main').href = file ? file.url : '#files-title'
  $('about').textContent = file ? `${where} Version ${found.version}, ${file.size}` : where
}
for (const b of all('[data-system]')) b.onclick = () => choose(b.dataset.system)
choose(chosen)

let copied
$('copy').onclick = async () => {
  const mark = (icon, label) => {
    $('copy').classList.toggle('done', icon === 'done')
    $('copy').querySelector('use').setAttribute('href', `#i-${icon}`)
    $('copy').setAttribute('aria-label', label)
  }
  try {
    await navigator.clipboard.writeText($('command').textContent)
    mark('done', 'Copied')
  } catch {
    // Without permission, it is at least ready for Ctrl+C.
    getSelection().selectAllChildren($('command'))
    return
  }
  clearTimeout(copied)
  copied = setTimeout(() => mark('copy', 'Copy the command'), 2000)
}

const size = bytes => `${(bytes / 1e6).toFixed(1)} MB`

function show(release) {
  const files = KINDS.flatMap(kind => {
    const file = release.assets.find(a => a.name.endsWith(kind.end))
    return file ? [{ ...kind, url: file.browser_download_url, size: size(file.size) }] : []
  })
  const version = release.tag_name.replace(/^v/, '')
  const day = new Date(release.published_at)
    .toLocaleDateString('en', { day: 'numeric', month: 'long', year: 'numeric' })
  $('state').textContent = `Version ${version}, ${day}`

  $('files').replaceChildren(...files.map(f => {
    const a = make('a')
    a.href = f.url
    const text = make('span')
    text.append(make('b', f.name), make('span', f.what, 'muted small'))
    a.append(text, make('span', f.size, 'muted small'))
    const li = make('li')
    li.append(a)
    return li
  }))

  found = { version, files }
  $('news').textContent = `What’s new in version ${version}`
  const servers = files.some(f => f.os === 'server')
  document.querySelector('[data-system=server]').hidden = !servers
  choose(chosen)

  const sums = release.assets.find(a => a.name === 'SHA256SUMS')
  if (sums) {
    $('sums').hidden = false
    $('sums').querySelector('a').href = sums.browser_download_url
  }
}

async function latest() {
  // Made by .github/workflows/pages.yml, which also puts the files next to this page.
  const answer = await fetch('release.json', { cache: 'no-cache' })
  if (answer.status === 404) {
    $('state').textContent = 'The first version isn’t out yet. It will appear here as soon as it is.'
    $('main').hidden = true
    return
  }
  if (!answer.ok) throw new Error(answer.status)
  show(await answer.json())
}
latest().catch(() => {
  $('state').textContent = 'The list can’t be loaded right now. Reload the page to try again.'
})
