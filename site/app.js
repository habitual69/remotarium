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
// The new look spreads from the button, see "spread" in style.css. Without that, it is just there.
function flow(from, change) {
  if (!document.startViewTransition || matchMedia('(prefers-reduced-motion: reduce)').matches) return change()
  const at = from.getBoundingClientRect()
  const [x, y] = [at.left + at.width / 2, at.top + at.height / 2]
  const far = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y))
  root.style.setProperty('--x', `${x}px`)
  root.style.setProperty('--y', `${y}px`)
  // The inner part of the circle has to get to the last corner.
  root.style.setProperty('--reach', `${far * 1.53}px`)
  document.startViewTransition(async () => {
    change()
    // Pictures of the other look may not be here yet. The page stands still only for a moment.
    const seen = all('main img').filter(i => i.offsetParent && i.getBoundingClientRect().top < innerHeight && i.getBoundingClientRect().bottom > 0)
    await Promise.race([Promise.allSettled(seen.map(i => i.decode())), new Promise(r => setTimeout(r, 350))])
  })
}
for (const b of all('[data-look]')) {
  b.onclick = () => {
    const name = b.dataset.look
    if (name === root.dataset.theme) return
    try { localStorage.setItem('theme', name) } catch {}
    flow(b, () => look(name))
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
  { end: '-linux-x64.tar.gz', os: 'linux', cli: true, name: 'Command line, Linux', what: 'For servers and terminals' },
  { end: '-windows-x64.zip', os: 'windows', cli: true, name: 'Command line, Windows', what: 'For servers and terminals' },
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
  app: {
    windows: [`irm ${PAGE}install.ps1 | iex`, 'Paste it into PowerShell.'],
    mac: [SHELL, 'Paste it into Terminal.'],
    linux: [SHELL, 'Paste it into a terminal.'],
  },
  cli: {
    windows: [`irm ${PAGE}cli.ps1 | iex`, 'Paste it into PowerShell.'],
    mac: [SHELL, 'On a Mac it comes with the app, at Remotarium.app/Contents/MacOS/remotarium-cli.'],
    linux: [`${SHELL} -s -- --server`, 'Paste it into a terminal.'],
  },
}
let chosen = system() || 'windows'
let kind = 'app'
let found = null

function choose(name, as = kind) {
  chosen = name
  kind = as
  for (const b of all('[data-system]')) b.setAttribute('aria-pressed', b.dataset.system === name)
  for (const b of all('[data-kind]')) b.setAttribute('aria-pressed', b.dataset.kind === kind)
  const [command, where] = COMMANDS[kind][name]
  $('command').textContent = command
  $('command').scrollLeft = 0
  // Browsers don't tell which chip a Mac has, so there the person chooses from the list.
  const file = name !== 'mac' && found?.files.find(f => f.os === name && !f.cli === (kind === 'app'))
  $('main').href = file ? file.url : '#files-title'
  $('about').textContent = file ? `${where} Version ${found.version}, ${file.size}` : where
}
for (const b of all('[data-system]')) b.onclick = () => choose(b.dataset.system)
for (const b of all('[data-kind]')) b.onclick = () => choose(chosen, b.dataset.kind)
$('to-cli').onclick = () => choose(chosen, 'cli')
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
  $('kinds').hidden = $('to-cli').hidden = !files.some(f => f.cli)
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
