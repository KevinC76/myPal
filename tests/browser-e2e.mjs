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
} finally {
  agent.kill()
  await browser.close()
}
console.log(`\n${passed} passed, ${failed} failed`)
process.exit(failed ? 1 : 0)
