// The background agent in a browser: are mistakes underlined exactly under the word, and does Accept
// fix it? Covers a plain textarea and a rich-text editor (contenteditable with inline formatting, as
// in Obsidian, Gmail or WhatsApp Web). Chromium is also what Electron apps run on.
//
//   cargo build -p mypal-agent && node tests/browser-e2e.mjs
//
// Opens its own Google Chrome window with an empty profile and pins a separate agent to it. Needs
// Accessibility access for the app running this script. Do not type while it runs.
import { chromium } from '../app/node_modules/playwright-core/index.mjs'
import { execSync, spawn } from 'node:child_process'
import { readFileSync, mkdtempSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import { join, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..')
const HOME = process.env.MYPAL_HOME ?? join(homedir(), 'Library/Application Support/mypal')
const PORT = 7425
let passed = 0, failed = 0
const check = (name, ok, detail = '') => { ok ? passed++ : failed++; console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${ok && !detail ? '' : `  ${detail}`}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const profile = mkdtempSync(join(tmpdir(), 'mypal-chrome-'))
const browser = await chromium.launchPersistentContext(profile, { channel: 'chrome', headless: false, viewport: null })
const pid = execSync(`pgrep -f -- "--user-data-dir=${profile}"`).toString().trim().split('\n').map(Number)
  .find((p) => !execSync(`ps -o command= -p ${p} || true`).toString().includes('--type='))
const agent = spawn(join(ROOT, 'target/debug/mypal-agent'), { env: { ...process.env, MYPAL_WATCH_PID: String(pid), MYPAL_PORT: String(PORT), MYPAL_HEADLESS: '0' }, stdio: 'ignore' })
let token = ''
const call = (path, body) => fetch(`http://127.0.0.1:${PORT}/api${path}`, {
  method: body ? 'POST' : 'GET', headers: { 'x-mypal-token': token, 'content-type': 'application/json' }, body: body && JSON.stringify(body),
}).then((r) => r.json())

try {
  for (let i = 0; i < 50; i++) {
    await sleep(200)
    try { token = readFileSync(join(HOME, 'api-token'), 'utf8').trim(); await call('/status'); break } catch { /* starting */ }
  }
  const page = browser.pages()[0] ?? await browser.newPage()
  await page.setContent(`<style>body{font:18px/1.6 sans-serif;margin:40px} #f{width:500px;height:90px;display:block;font:inherit}</style>
    <textarea id="f"></textarea>
    <div id="r" contenteditable="true" style="width:500px;margin-top:30px;border:1px solid"><p>We <b>go</b> there often.</p><p><br></p><p><i>Second</i> line, go on.</p><p><br></p></div>`)
  await page.bringToFront()

  for (const [name, id] of [['textarea', 'f'], ['rich text', 'r']]) {
    await page.locator(`#${id}`).click()
    if (id === 'r') await page.keyboard.press('Meta+ArrowDown')
    await sleep(2500) // text already there is not checked: let the agent see the field first
    await page.keyboard.type('She go home every day.', { delay: 30 })
    let mark
    for (let i = 0; i < 60 && !mark; i++) { await sleep(500); mark = (await call('/agent'))?.marks?.find((m) => m.original === 'go') }
    check(`${name}: mistake found`, !!mark, mark ? '' : JSON.stringify(await call('/agent')))
    if (!mark) continue
    check(`${name}: has a position on screen`, !!mark.rect)
    if (mark.rect && id === 'r') {
      // Where the word really is, in the same screen coordinates (bottom-left origin).
      const real = await page.evaluate(() => {
        const w = document.createTreeWalker(document.querySelector('#r'), NodeFilter.SHOW_TEXT)
        let n; while ((n = w.nextNode()) && !n.data.includes('She go')) ;
        const r = document.createRange(); r.setStart(n, n.data.indexOf('go')); r.setEnd(n, n.data.indexOf('go') + 2)
        const b = r.getBoundingClientRect()
        return { x: screenX + (outerWidth - innerWidth) / 2 + b.x, w: b.width }
      })
      const off = Math.abs(mark.rect[0] - real.x) + Math.abs(mark.rect[2] - real.w)
      check(`${name}: the line is under the word`, off <= 4, `agent x=${mark.rect[0]} w=${mark.rect[2]}, page x=${real.x.toFixed(1)} w=${real.w.toFixed(1)}`)
    }
    const i = (await call('/agent')).marks.findIndex((m) => m.original === 'go')
    await call('/agent/act', { action: 'open', index: i }); await sleep(700)
    await call('/agent/act', { action: 'accept' }); await sleep(1200)
    const text = await page.locator(`#${id}`).evaluate((e) => e.value ?? e.innerText)
    check(`${name}: Accept fixes the word`, text.includes('She goes home every day.'), JSON.stringify(text))
    if (id === 'r') check('rich text: the rest is untouched', text.includes('We go there often.') && text.includes('Second line, go on.'), JSON.stringify(text))
    await page.keyboard.type(' Ok.')
    const after = await page.locator(`#${id}`).evaluate((e) => e.value ?? e.innerText)
    check(`${name}: the caret is back at the end`, after.replace(/\u00a0/g, ' ').trimEnd().endsWith('every day. Ok.'), JSON.stringify(after))

    // Tab takes the suggestion next to the caret.
    await page.keyboard.type(' He go to work.', { delay: 30 })
    let tab
    for (let i = 0; i < 60 && !tab; i++) { await sleep(500); tab = (await call('/agent'))?.marks?.find((m) => m.original === 'go' && m.tab) }
    check(`${name}: the suggestion by the caret is the Tab one`, !!tab, tab ? '' : JSON.stringify(await call('/agent')))
    await call('/agent/act', { action: 'tab' }); await sleep(1500)
    const tabbed = await page.locator(`#${id}`).evaluate((e) => e.value ?? e.innerText)
    check(`${name}: Tab fixes it`, tabbed.includes('He goes to work.'), JSON.stringify(tabbed))
  }

  // F1-AC12: better words in the textarea. Judged by mechanics: the wording depends on the model.
  const f = page.locator('#f')
  const value = () => f.evaluate((e) => e.value)
  const waitMark = async (pred, polls = 20) => {
    for (let i = 0; i < polls; i++) { await sleep(500); const m = (await call('/agent'))?.marks?.find(pred); if (m) return m }
  }
  // An empty field, focused anew: the agent forgets what it checked there, so a sentence typed
  // before is checked again.
  const fresh = async (s) => {
    await page.locator('#r').click(); await f.evaluate((e) => { e.value = '' }); await f.click(); await sleep(2500)
    await page.keyboard.type(s, { delay: 30 })
  }
  // Records are written in the background (an embedding and a model call), so one from the steps
  // above may still land: look for rows of this section's own sentences, not at the newest row.
  const stored = async (...sentences) => (await call('/mistakes?limit=20')).filter((m) => sentences.includes(m.sentence))
  const S1 = 'The new office is very big.'
  await fresh(S1)
  const w1 = await waitMark((m) => m.category === 'word')
  check('word: a better word is marked, with its chip', !!w1?.chip, JSON.stringify(w1 ?? (await call('/agent')).marks))
  if (w1) {
    await call('/agent/act', { action: 'tab' }); await sleep(1500)
    const v = await value()
    check('word: Tab replaces only that word', v === S1.replace(w1.original, w1.correction), JSON.stringify(v))
    await sleep(1500)
    const rows = await stored(S1, v)
    check('word: nothing is stored', rows.length === 0, JSON.stringify(rows))
  }

  // Review focus 1: a better word inside a sentence that also has a clearer version.
  const S3 = 'I think that the new office is very big and really nice for all of us.'
  await fresh(S3)
  const w3 = await waitMark((m) => m.category === 'word', 40)
  if (w3) {
    const marks = (await call('/agent')).marks
    const clearer = marks.some((m) => m.category === 'clarity')
    await call('/agent/act', { action: 'open', index: marks.findIndex((m) => m.category === 'word') }); await sleep(700)
    await call('/agent/act', { action: 'accept' }); await sleep(1500)
    const v = await value()
    check('word in a long sentence: only that word changes', v === S3.replace(w3.original, w3.correction), JSON.stringify(v))
    check('word in a long sentence: the clearer mark is gone', !(await call('/agent')).marks.some((m) => m.category === 'clarity'),
      clearer ? '' : '(the model offered no clearer sentence this time)')
  } else {
    check('word in a long sentence: a better word is marked', false, JSON.stringify((await call('/agent')).marks))
  }

  // Review focus 2: a dismissed pair is not offered again this session, also after an edit.
  await fresh(S1)
  const w2 = await waitMark((m) => m.category === 'word')
  if (w2) {
    const pair = (m) => m.category === 'word' && m.original === w2.original && m.correction === w2.correction
    await call('/agent/act', { action: 'open', index: (await call('/agent')).marks.findIndex(pair) }); await sleep(700)
    await call('/agent/act', { action: 'dismiss' }); await sleep(700)
    const n = (await call('/agent')).checked_sentences
    await f.evaluate((e) => { const i = e.value.indexOf('new'); e.setSelectionRange(i, i + 3) })
    await page.keyboard.type('old', { delay: 30 })
    for (let i = 0; i < 20 && (await call('/agent')).checked_sentences <= n; i++) await sleep(500)
    await sleep(4000) // the re-check's result
    const offered = (await call('/words', { text: await value() })).words?.some(pair)
    check('word: a dismissed pair stays hidden after an edit', !(await call('/agent')).marks.some(pair),
      offered ? '' : '(the model did not offer that pair again, so this run proves little)')
    const rows = await stored(S1, await value())
    check('word: Dismiss stores nothing', rows.length === 0, JSON.stringify(rows))
  } else {
    check('word: dismiss a better word', false, 'no word mark')
  }

  // F1-AC13: the pal badge on the textarea: count, place, list, pick, window move, hidden at 0.
  const S4 = 'He have two cat.'
  await fresh(S4)
  let ag
  for (let i = 0; i < 40 && !ag?.badge; i++) { await sleep(500); ag = await call('/agent') }
  // Mistakes come first, suggestions (better words, clearer sentence) later: wait until the count holds for 3 s.
  for (let i = 0, n = -1, same = 0; i < 40 && same < 6; i++) { await sleep(500); ag = await call('/agent'); same = ag.marks.length === n ? same + 1 : 0; n = ag.marks.length }
  const count = ag.marks.length
  check('badge: shows the number of suggestions', ag.badge?.count === count && count >= 1, JSON.stringify({ badge: ag.badge, marks: count }))
  if (ag.badge) {
    // The textarea's frame in the agent's screen coordinates (Cocoa: bottom-left origin).
    const fr = await f.evaluate((e) => {
      const r = e.getBoundingClientRect(), left = screenX + (outerWidth - innerWidth) / 2 + r.x
      const top = screen.height - (screenY + outerHeight - innerHeight + r.y)
      return { left, right: left + r.width, top, bottom: top - r.height }
    })
    const [x, y, w, h] = ag.badge.rect
    const ok = x >= fr.left - 2 && x + w <= fr.right + 2 && y + h <= fr.top + 2 && y >= fr.bottom - 2 && fr.right - (x + w) <= 8 && fr.top - (y + h) <= 8
    check('badge: inside the textarea, at its top right', ok, JSON.stringify({ badge: ag.badge.rect, field: fr }))

    await call('/agent/act', { action: 'badge' }); await sleep(700)
    const list = (await call('/agent')).card_list ?? []
    check('badge: the card lists every suggestion', list.length === count, JSON.stringify(list))
    // The list holds chip texts in reading order; a word fix's chip text is its correction.
    const picked = ag.marks.find((m) => m.original === 'cat') ?? ag.marks.find((m) => m.category !== 'clarity' && m.correction)
    await call('/agent/act', { action: 'pick', index: list.indexOf(picked?.category === 'word' ? `Better: ${picked.correction}` : picked?.correction) }); await sleep(1500)
    const v = await value(), after = await call('/agent')
    check('badge: picking one accepts it', v.includes(picked.correction) && v !== S4, JSON.stringify({ v, picked }))
    check('badge: the count goes down', (after.badge?.count ?? 0) === count - 1, JSON.stringify(after.badge))
    check('badge: the field keeps focus', await page.evaluate(() => document.activeElement?.id === 'f'))

    if (after.badge) {
      const cdp = await browser.newCDPSession(page)
      const { windowId, bounds } = await cdp.send('Browser.getWindowForTarget')
      await cdp.send('Browser.setWindowBounds', { windowId, bounds: { left: bounds.left + 120 } })
      let moved
      for (let i = 0; i < 10; i++) { await sleep(100); moved = (await call('/agent')).badge; if (moved && Math.abs(moved.rect[0] - after.badge.rect[0] - 120) <= 2) break }
      check('badge: follows a window move within a second', moved && Math.abs(moved.rect[0] - after.badge.rect[0] - 120) <= 2, JSON.stringify({ before: after.badge.rect, after: moved?.rect }))
      await cdp.send('Browser.setWindowBounds', { windowId, bounds: { left: bounds.left } }); await sleep(700)

      // Scrolling the page moves the field up by 60 px: the badge follows (Cocoa y grows). Room
      // above keeps the field inside the page's visible part, so the badge is not clamped.
      await page.evaluate(() => { document.body.style.padding = '200px 0 2000px'; scrollTo(0, 0) }); await sleep(700)
      const top = (await call('/agent')).badge
      await page.evaluate(() => scrollBy(0, 60))
      let scrolled
      for (let i = 0; i < 10; i++) { await sleep(100); scrolled = (await call('/agent')).badge; if (top && scrolled && Math.abs(scrolled.rect[1] - top.rect[1] - 60) <= 2) break }
      check('badge: follows scrolling within a second', top && scrolled && Math.abs(scrolled.rect[1] - top.rect[1] - 60) <= 2, JSON.stringify({ before: top?.rect, after: scrolled?.rect }))
      await page.evaluate(() => { document.body.style.padding = ''; scrollTo(0, 0) }); await sleep(700)
      for (let i = 0; i < 5 && (await call('/agent')).badge; i++) {
        await call('/agent/act', { action: 'badge' }); await sleep(500)
        await call('/agent/act', { action: 'pick', index: 0 }); await sleep(1500)
      }
    }
    check('badge: hidden at 0', (await call('/agent')).badge === null, JSON.stringify((await call('/agent')).badge))
  }

  // The badge is gone when focus leaves the field (to the page itself, which is not editable).
  await fresh(S4)
  let shown
  for (let i = 0; i < 40 && !shown; i++) { await sleep(500); shown = (await call('/agent')).badge }
  if (shown) {
    await f.evaluate((e) => e.blur())
    let gone = false
    for (let i = 0; i < 20 && !gone; i++) { await sleep(100); gone = (await call('/agent')).badge === null }
    check('badge: hidden when focus leaves the field', gone, JSON.stringify((await call('/agent')).badge))
  } else {
    check('badge: hidden when focus leaves the field', false, 'no badge to begin with')
  }

  // suggest_words off: no better-word request, so no word mark (F1-AC12). A pair not dismissed above.
  const S5 = 'This soup is very good.'
  const was = (await call('/config')).suggest_words
  const put = (body) => fetch(`http://127.0.0.1:${PORT}/api/config`, { method: 'PUT', headers: { 'x-mypal-token': token, 'content-type': 'application/json' }, body: JSON.stringify(body) })
  try {
    await put({ suggest_words: false })
    await fresh(S5) // a newly focused field starts with nothing checked
    for (let i = 0; i < 20 && !((await call('/agent')).checked_sentences >= 1); i++) await sleep(500)
    await sleep(6000) // as long as a suggestion would take to arrive
    const offered = (await call('/words', { text: S5 })).words?.length > 0
    check('suggest_words off: no word mark', !(await call('/agent')).marks.some((m) => m.category === 'word'),
      offered ? '' : '(the model offers no better word here anyway, so this run proves little)')
  } finally {
    await put({ suggest_words: was })
  }
} finally {
  agent.kill()
  await browser.close()
}
console.log(`\n${passed} passed, ${failed} failed`)
process.exit(failed ? 1 : 0)
