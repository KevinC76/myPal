// UI end-to-end: drives every view of the built app (app/dist) in headless Chrome against a real
// headless agent, stack and LLM. Fails on any failed step or page error. Data it creates (mistakes,
// dismissals, patterns) is deleted at the end.
//
//   npm --prefix app run build && node tests/ui-e2e.mjs      (needs Google Chrome, `make build`)
import { chromium } from '../app/node_modules/playwright-core/index.mjs'
import { spawn } from 'node:child_process'
import { readdirSync, readFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..')
const HOME = process.env.MYPAL_HOME ?? join(homedir(), 'Library/Application Support/mypal')
const PORT = 7424
const BASE = `http://127.0.0.1:${PORT}`
const LLM = { timeout: 120_000 } // local model: checks and rewrites take seconds
let passed = 0, failed = 0

const agent = spawn(join(ROOT, 'target/debug/mypal-agent'), { env: { ...process.env, MYPAL_HEADLESS: '1', MYPAL_PORT: String(PORT) }, stdio: 'ignore' })
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
let token = ''
for (let i = 0; i < 50 && !token; i++) {
  await sleep(200)
  try { token = readFileSync(join(HOME, 'api-token'), 'utf8').trim(); await fetch(`${BASE}/api/status`, { headers: { 'x-mypal-token': token } }) } catch { token = '' }
}
const api = (path, body) => fetch(`${BASE}/api${path}`, {
  method: body ? 'POST' : 'GET', headers: { 'x-mypal-token': token, 'content-type': 'application/json' }, body: body && JSON.stringify(body),
}).then((r) => r.json())

const before = { mistakes: new Set((await api('/mistakes?limit=100000')).map((m) => m.id)), patterns: new Set((await api('/patterns?all=true')).map((p) => p.id)) }
const cfg0 = await api('/config')

const browser = await chromium.launch({ channel: 'chrome', headless: true })
const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, permissions: ['clipboard-read', 'clipboard-write'] })
const clipboard = () => page.evaluate(() => navigator.clipboard.readText())
await page.addInitScript(pageHelpers)
const tourSeen = () => localStorage.setItem('mypal-tour', 'seen')
await page.addInitScript(tourSeen)
const errors = []
page.on('pageerror', (e) => errors.push(e.message))
page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))

async function step(name, fn) {
  try { await fn(); passed++; console.log(`PASS  ${name}`) } catch (e) { failed++; console.log(`FAIL  ${name}: ${e.message.split('\n')[0]}`) }
}
const expect = (ok, msg) => { if (!ok) throw new Error(msg) }
const srcFiles = (dir) => readdirSync(dir, { recursive: true }).filter((f) => /\.(vue|css)$/.test(f)).map((f) => join(dir, f))

// In the page: colours through a canvas (computed styles may be rgb() or oklch()), WCAG ratios.
function pageHelpers() {
  const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true })
  window.rgba = (c) => { ctx.clearRect(0, 0, 1, 1); ctx.fillStyle = '#0000'; ctx.fillStyle = c; ctx.fillRect(0, 0, 1, 1); const d = ctx.getImageData(0, 0, 1, 1).data; return [d[0], d[1], d[2], d[3] / 255] }
  const over = (top, under) => top.slice(0, 3).map((v, i) => v * top[3] + under[i] * (1 - top[3])).concat(1)
  const lum = (c) => c.slice(0, 3).map((v) => (v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4).reduce((s, v, i) => s + v * [0.2126, 0.7152, 0.0722][i], 0)
  window.ratio = (fg, bg) => { const a = lum(over(fg, bg)), b = lum(bg); return Math.round(((Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)) * 100) / 100 }
  // The opaque colour behind el: its own and its ancestors' backgrounds, composed down to the first opaque one.
  window.backdrop = (el) => {
    const layers = []
    for (let e = el; e; e = e.parentElement) { const c = rgba(getComputedStyle(e).backgroundColor); if (c[3]) layers.push(c); if (c[3] === 1) break }
    return layers.reverse().reduce((under, top) => over(top, under), [255, 255, 255, 1])
  }
  // Every visible element with its own text, below 4.5:1; disabled controls are exempt (WCAG 1.4.3).
  window.contrastFailures = () => [...document.querySelectorAll('body *')].filter((el) => {
    if (![...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim())) return false
    const r = el.getBoundingClientRect(), cs = getComputedStyle(el)
    return r.width > 1 && r.height > 1 && cs.visibility === 'visible' && !el.closest(':disabled, [aria-disabled="true"]')
  }).map((el) => ({ el, r: ratio(rgba(getComputedStyle(el).color), backdrop(el)) })).filter((x) => x.r < 4.5)
    .map(({ el, r }) => `${el.tagName.toLowerCase()}${el.className && typeof el.className === 'string' ? '.' + el.className.trim().split(/\s+/).join('.') : ''} "${el.textContent.trim().slice(0, 24)}": ${r}`)
}

try {
  await step('mistakes: ledger loads', async () => {
    await page.goto(`${BASE}/#/mistakes`)
    await page.getByRole('heading', { name: 'Your recurring mistakes' }).waitFor()
    await page.locator('.ledger > li, .state').first().waitFor()
    expect(await page.locator('.ledger > li').count() > 0, 'no patterns shown')
  })
  await step('mistakes: examples of correct use', async () => {
    await page.getByRole('button', { name: 'Examples' }).first().click()
    await page.locator('.examples__list li, .examples .error-text').first().waitFor(LLM)
    expect(await page.locator('.examples__list li').count() > 0, 'no examples')
  })
  await step('mistakes: not a mistake, then flag again', async () => {
    const first = page.locator('.ledger > li').first()
    const id = (await api('/patterns'))[0].id
    await first.getByRole('button', { name: 'Not a mistake' }).click()
    await page.getByRole('button', { name: 'Undo' }).waitFor()
    expect((await api('/patterns?all=true')).find((p) => p.id === id)?.suppressed, 'pattern not suppressed')
    await page.getByRole('button', { name: 'Undo' }).click()
    await page.waitForTimeout(500)
    expect(!(await api('/patterns?all=true')).find((p) => p.id === id)?.suppressed, 'undo did not restore')
  })
  await step('mistakes: tick a pattern off, see it in Achieved, put it back', async () => {
    const row = page.locator('.ledger > li.mrow').last()
    const title = await row.locator('.mrow__title').textContent()
    await row.locator('.tick').click()
    await page.getByRole('button', { name: 'Undo' }).waitFor()
    await page.getByRole('tab', { name: /Achieved/ }).click()
    await page.locator('.mrow--done').first().waitFor()
    expect((await page.locator('.mrow--done .mrow__title').allTextContents()).includes(title), 'not in Achieved')
    await page.locator('.mrow--done .tick').first().click()
    await page.waitForTimeout(600)
    expect(!(await api('/patterns?all=true')).some((p) => p.mastered), 'still mastered')
    await page.getByRole('tab', { name: /To work on/ }).click()
    await page.locator('.ledger > li.mrow').first().waitFor()
  })
  await step('mistakes: window filter', async () => {
    await page.locator('label[for="w7"]').click()
    expect(page.url().includes('days=7'), 'window not in URL')
  })

  await step('improve: find mistakes', async () => {
    await page.goto(`${BASE}/#/improve`)
    await page.getByRole('textbox', { name: 'Text' }).fill('She go to school yesterday and buyed a apple.')
    await page.getByRole('button', { name: 'Find mistakes' }).click()
    await page.locator('.fix-row del').first().waitFor(LLM)
    expect(await page.locator('.fix-row').count() >= 2, 'fewer than 2 mistakes found')
  })
  await step('improve: fix and not a mistake are remembered', async () => {
    const n = await page.locator('.fix-row').count()
    await page.getByRole('button', { name: 'Fix', exact: true }).first().click()
    await page.getByRole('button', { name: 'Not a mistake' }).first().click()
    await page.waitForFunction((n) => document.querySelectorAll('.fix-row').length <= n - 2, n, LLM)
    // The rows go at once; the records land when embedding and pattern linking finish.
    let outcomes = []
    for (let i = 0; i < 120 && outcomes.length < 2; i++, await sleep(500)) {
      outcomes = (await api('/mistakes?limit=10')).filter((m) => !before.mistakes.has(m.id)).map((m) => m.outcome).sort()
    }
    expect(JSON.stringify(outcomes) === '["accepted","dismissed"]', `recorded ${outcomes}`)
  })
  await step('improve: rewrite and copy it', async () => {
    const box = page.getByRole('textbox', { name: 'Text' })
    const typed = 'i think we should maybe meet tomorrow if you can'
    await box.fill(typed)
    await page.locator('label[for="tformal"]').click()
    await page.getByRole('button', { name: 'Rewrite' }).click()
    await page.getByRole('button', { name: 'Copy', exact: true }).first().waitFor(LLM)
    const r = await page.locator('.fix-row p').first().textContent()
    await page.getByRole('button', { name: 'Copy', exact: true }).first().click()
    await page.getByRole('button', { name: 'Copied', exact: true }).waitFor()
    expect((await clipboard()) === r, 'rewrite not copied')
    expect((await box.inputValue()) === typed, 'copying changed the text')
  })

  await step('translate: as you type, detected source', async () => {
    await page.goto(`${BASE}/#/translate?to=id`)
    await page.locator('#tr-src').fill('Where is the train station?')
    await page.locator('.out-text .word').first().waitFor(LLM)
    expect(/Detected: English/.test(await page.locator('label[for="tr-src"]').textContent()), 'source not detected')
  })
  await step('translate: copy icon copies the translation', async () => {
    const btn = page.getByRole('button', { name: 'Copy translation' })
    expect(await btn.locator('svg').count() === 1, 'copy is not an icon')
    await btn.click()
    await page.getByRole('button', { name: 'Copied' }).waitFor()
    const shown = (await page.locator('.out-text').textContent()).trim()
    expect((await clipboard()).trim() === shown, 'translation not copied')
  })
  await step('translate: search the target language', async () => {
    const into = page.locator('input[name="to"]')
    expect(await into.inputValue() === 'Indonesian', `target shows "${await into.inputValue()}"`)
    expect(await page.locator('#to-langs option').count() >= 30, 'no language list to search')
    await into.fill('japanese')
    await into.press('Enter')
    await page.waitForFunction(() => location.hash.includes('to=ja'))
    expect(await into.inputValue() === 'Japanese', 'name not shown after picking')
    await into.fill('nowhere')
    await into.blur()
    expect(await into.inputValue() === 'Japanese' && page.url().includes('to=ja'), 'an unknown name changed the target')
    await into.fill('id')
    await into.press('Enter')
    await page.waitForFunction(() => location.hash.includes('to=id'))
  })
  await step('translate: alternatives for a word', async () => {
    await page.locator('.out-text .word').first().click()
    const alts = page.getByRole('region', { name: 'Alternatives' })
    await alts.locator('.btn, .muted, .error-text').last().waitFor(LLM)
    await page.waitForFunction(() => !document.querySelector('.alts [aria-busy="true"]'), null, LLM)
    expect(!(await alts.locator('.error-text').count()), 'alternatives failed')
  })

  await step('goals: progress and drills', async () => {
    const goals = await api('/goals')
    expect(goals.length, 'no goal to practise')
    await page.goto(`${BASE}/#/goals?goal=${goals[0].id}`)
    await page.getByRole('heading', { name: goals[0].text }).waitFor()
    await page.getByRole('button', { name: 'Practise now' }).click()
    await page.locator('.drill, .state.muted, p.error-text').first().waitFor(LLM)
    expect(!(await page.locator('p.error-text').count()), await page.locator('p.error-text').first().textContent().catch(() => ''))
  })
  await step('goals: a drill gets graded', async () => {
    const d = page.locator('.drill').first()
    if (!(await d.count())) return console.log('      (nothing due: skipped)')
    if (await d.locator('form').count()) {
      await d.getByRole('textbox').fill('She went to school yesterday.')
      await d.getByRole('button', { name: 'Check' }).click()
    } else {
      await d.locator('.actions .btn').first().click()
    }
    await d.getByRole('status').waitFor(LLM)
  })

  await step('settings: category toggle persists', async () => {
    await page.goto(`${BASE}/#/settings`)
    const box = page.locator('input[name="cat-style"]')
    await box.waitFor()
    const was = await box.isChecked()
    await box.setChecked(!was)
    await page.waitForTimeout(600)
    expect((await api('/config')).categories.includes('style') === !was, 'not saved')
    await box.setChecked(was)
    await page.waitForTimeout(600)
    expect((await api('/config')).categories.includes('style') === was, 'not restored')
  })
  await step('settings: languages are a scrolling checkbox list that persists', async () => {
    const box = page.locator('.checks-scroll')
    await box.waitFor()
    const n = await box.locator('input[type="checkbox"]').count()
    expect(n >= 60, `${n} languages listed`)
    const { client, scroll } = await box.evaluate((el) => ({ client: el.clientHeight, scroll: el.scrollHeight }))
    expect(scroll > client && client <= 240, `box ${client}px tall of ${scroll}px: not a scroll box`)
    await page.locator('input[name="lang-search"]').fill('japan')
    const found = await box.locator('label.check').allTextContents()
    expect(found.length === 1 && found[0].trim() === 'Japanese', `search "japan" shows ${JSON.stringify(found)}`)
    await page.locator('input[name="lang-search"]').fill('zz-none')
    expect(await box.locator('label.check').count() === 0 && await box.getByText('No language matches').isVisible(), 'no empty-search message')
    await page.locator('input[name="lang-search"]').fill('')
    expect(await box.locator('label.check').count() === n, 'clearing the search does not bring the list back')
    const ja = page.locator('input[name="lang-ja"]')
    const was = await ja.isChecked()
    await ja.scrollIntoViewIfNeeded()
    await ja.setChecked(!was)
    await page.waitForTimeout(600)
    expect((await api('/config')).languages.includes('ja') === !was, 'Japanese not saved')
    await ja.setChecked(was)
    await page.waitForTimeout(600)
    expect(JSON.stringify((await api('/config')).languages) === JSON.stringify(cfg0.languages), 'languages not restored')
  })
  await step('settings: AI model lists every provider, embeddings only those with embeddings', async () => {
    const chat = await page.locator('select[name="chat-provider"] option').allTextContents()
    for (const p of ['GaussMeridian', 'OpenAI', 'Google Gemini', 'Anthropic Claude', 'DeepSeek', 'OpenRouter', 'Ollama', 'vLLM', 'Custom (OpenAI-compatible)'])
      expect(chat.includes(p), `chat has no ${p}`)
    const embed = await page.locator('select[name="embed-provider"] option').allTextContents()
    expect(!embed.includes('Anthropic Claude') && !embed.includes('DeepSeek'), 'embeddings offer a provider without embeddings')
    await page.locator('select[name="chat-provider"]').selectOption('custom')
    expect(await page.locator('input[name="chat-url"]').getAttribute('required') !== null, 'Custom needs a base URL')
    await page.locator('select[name="chat-provider"]').selectOption(cfg0.chat_provider)
    const listed = await api(`/models?provider=${cfg0.chat_provider}&url=`)
    expect(Array.isArray(listed.ids), 'no model list answer')
    const keys = await api('/providers')
    expect(keys.every((p) => !('key' in p) && typeof p.key_set === 'boolean'), 'a key leaks through /providers')
    expect((await api('/config')).chat_provider === cfg0.chat_provider, 'picking a provider saved it without the button')
  })
  await step('settings: Windows copy', async () => {
    // Same agent, a Windows browser: the copy must not mention macOS-only things.
    const winCtx = await browser.newContext({ userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)', viewport: { width: 1280, height: 800 } })
    try {
      const w = await winCtx.newPage()
      await w.addInitScript(tourSeen)
      await w.goto(`${BASE}/#/settings`)
      await w.locator('#s-ax').waitFor()
      await w.waitForFunction(() => !document.querySelector('[aria-busy="true"]'))
      const text = await w.locator('main.screen').innerText()
      expect(text.includes('On Windows, myPal checks your writing in its own window for now: Improve and Translate.'), 'Windows sentence missing')
      expect(text.includes('Checking inside other apps comes in a later version.'), 'later-version sentence missing')
      expect(!text.includes('Accessibility') && !text.includes('⌃⌥⌘P'), 'macOS-only wording on Windows')
      expect(text.includes('Credential Manager') && !text.includes('Keychain'), 'AI model help does not say Credential Manager')
      expect(await w.locator('input[name="paused"]').count() === 0, 'pause checkbox shown on Windows')
    } finally { await winCtx.close() }
  })
  await step('shell: Settings is the last sidebar item, at the bottom', async () => {
    await page.goto(`${BASE}/#/mistakes`)
    const link = page.locator('.side a[href="#/settings"]')
    await page.locator('.side a').last().waitFor()
    expect(await link.count() === 1, `${await link.count()} Settings links in the sidebar`)
    expect(await page.locator('.side a').last().getAttribute('href') === '#/settings', 'Settings is not the last sidebar link')
    const gap = await page.evaluate(() => document.querySelector('.side').getBoundingClientRect().bottom - document.querySelector('.side a[href="#/settings"]').getBoundingClientRect().bottom)
    expect(gap <= 25, `Settings sits ${gap}px above the sidebar's bottom`)
    expect(await page.locator('.topbar a.icon-btn, .topbar .lucide-settings').count() === 0, 'gear still in the top bar')
    expect(await page.locator('.topbar .tag').isVisible() && await page.locator('.topbar .tag').getAttribute('href') === '#/settings', 'status tag missing or not linking to Settings')
    await page.setViewportSize({ width: 800, height: 800 })
    const last = await page.evaluate(() => {
      const r = [...document.querySelectorAll('.side a')].map((a) => a.getBoundingClientRect())
      // Last in the row and right after Goals, not pushed to the far end where it would read as the old gear.
      return r.at(-1).left >= Math.max(...r.slice(0, -1).map((x) => x.right)) && r.at(-1).left - r.at(-2).right <= 24 && Math.abs(r.at(-1).top - r[1].top) < 2
    })
    await page.setViewportSize({ width: 1280, height: 800 })
    expect(last, 'Settings is not the last item of the narrow bar, right after Goals')
    await page.goto(`${BASE}/#/settings`)
    expect(await link.getAttribute('aria-current') === 'page', 'Settings link not current on #/settings')
  })
  await step('settings: stronger words toggle persists', async () => {
    await page.goto(`${BASE}/#/settings`)
    await page.locator('section.setting').first().waitFor()
    const box = page.locator('input[name="suggest_words"]')
    expect(await box.count() === 1, 'no suggest_words checkbox')
    expect('suggest_words' in cfg0, 'backend has no suggest_words')
    await box.setChecked(false)
    await page.waitForTimeout(600)
    await page.reload()
    await box.waitFor()
    expect(!(await box.isChecked()), 'unchecked box came back checked')
    expect((await api('/config')).suggest_words === false, 'not saved')
    await box.setChecked(cfg0.suggest_words)
    await page.waitForTimeout(600)
    expect((await api('/config')).suggest_words === cfg0.suggest_words, 'not restored')
  })
  await step('settings: one item per row', async () => {
    await page.goto(`${BASE}/#/settings`)
    await page.locator('section.setting').first().waitFor()
    const fails = await page.evaluate(() => [...document.querySelectorAll('section.setting')].flatMap((sec) => {
      const sel = 'h2, h3, dl > div, fieldset, .checks-scroll, label.field, label.check, button, label.btn, p, .tag'
      // A fieldset of checkboxes is checked through its checkboxes, the language scroll box as one item;
      // a tag inside its sentence counts as sharing its row.
      const items = [...sec.querySelectorAll(sel)].filter((el) => el.getClientRects().length && !(el.matches('fieldset') && el.querySelector(sel)) && !el.parentElement.closest('.checks-scroll'))
      const out = []
      items.forEach((el, i) => {
        const prev = items[i - 1]
        if (prev && el.getBoundingClientRect().top < prev.getBoundingClientRect().bottom - 1) out.push(`${sec.id || sec.getAttribute('aria-labelledby')}: "${el.textContent.trim().slice(0, 20)}" shares a row with "${prev.textContent.trim().slice(0, 20)}"`)
      })
      const w = sec.getBoundingClientRect().width
      for (const f of sec.querySelectorAll('label.field input, label.field select, label.field textarea')) if (f.getBoundingClientRect().width < w - 2) out.push(`${f.name} is ${Math.round(f.getBoundingClientRect().width)}px of ${Math.round(w)}px`)
      return out
    }))
    expect(!fails.length, fails.join('; '))
  })
  await step('settings: theme picks persist and apply', async () => {
    await page.goto(`${BASE}/#/settings`)
    await page.locator('#th-mypal').waitFor({ state: 'attached' })
    const was = await page.evaluate(() => localStorage.getItem('mypal-theme'))
    const paper = { mypal: [251, 235, 218], light: [250, 250, 250], dark: [26, 26, 26] }
    try {
      for (const t of ['light', 'dark', 'mypal']) {
        await page.locator(`label[for="th-${t}"]`).click()
        await page.reload()
        await page.locator(`#th-${t}`).waitFor({ state: 'attached' })
        expect(await page.locator(`#th-${t}`).isChecked(), `${t} not picked after reload`)
        const got = await page.evaluate(() => ({ theme: document.documentElement.dataset.theme ?? 'mypal', paper: rgba(getComputedStyle(document.body).backgroundColor).slice(0, 3) }))
        expect(got.theme === t && JSON.stringify(got.paper) === JSON.stringify(paper[t]), `${t} not applied: ${JSON.stringify(got)}`)
      }
    } finally {
      await page.evaluate((w) => w === null ? localStorage.removeItem('mypal-theme') : localStorage.setItem('mypal-theme', w), was)
    }
  })
  await step('brand: all text >= 4.5:1, focus ring >= 3:1, in each theme', async () => {
    const tokens = readFileSync(join(ROOT, 'app/src/styles/tokens.css'), 'utf8')
    expect(await page.evaluate(() => ratio([0, 0, 0, 1], [255, 255, 255, 1]) === 21 && ratio([119, 119, 119, 1], [255, 255, 255, 1]) === 4.48), 'ratio self-check')
    const fails = ['#FBEBDA', '#F8BED7', '#C092AD', '#92745B'].filter((a) => !tokens.includes(a)).map((a) => `anchor ${a} missing from tokens.css`)
    for (const f of srcFiles(join(ROOT, 'app/src')).filter((f) => !f.endsWith('tokens.css'))) {
      if (/#[0-9a-f]{3,8}\b|rgba?\(|oklch\(|hsla?\(/i.test(readFileSync(f, 'utf8').replace(/href="#\/[^"]*"/g, ''))) fails.push(`colour literal in ${f}`)
    }
    // The theme attribute as main.ts sets it; hash navigation keeps the document, so set it after each goto anyway.
    const use = (t) => page.evaluate((t) => { if (t === 'mypal') delete document.documentElement.dataset.theme; else document.documentElement.dataset.theme = t }, t)
    for (const theme of ['mypal', 'light', 'dark']) {
      for (const view of ['mistakes', 'translate', 'improve', 'goals', 'settings']) {
        await page.goto(`${BASE}/#/${view}`)
        await use(theme)
        await page.locator('main.screen > *').first().waitFor()
        await page.waitForFunction(() => !document.querySelector('[aria-busy="true"]'))
        await page.waitForTimeout(300)
        for (const f of await page.evaluate(() => contrastFailures())) fails.push(`${theme} ${view} ${f}`)
      }
      await page.goto(`${BASE}/#/mistakes`)
      await use(theme)
      await page.locator('.nav a').first().waitFor()
      await page.focus('.wordmark')
      await page.keyboard.press('Tab')
      const ring = await page.evaluate(() => {
        const a = document.activeElement, side = document.querySelector('.side')
        return a.matches('.nav a') && ratio(rgba(getComputedStyle(a).outlineColor), backdrop(side))
      }).catch(() => 0)
      if (!(ring >= 3)) fails.push(`${theme} focus ring on the sidebar: ${ring}`)
    }
    await use('mypal')
    expect(!fails.length, fails.join('; '))
  })
  await step('tour: first run, steps, Escape, reopen', async () => {
    const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } })
    try {
      const t = await ctx.newPage()
      await t.addInitScript(pageHelpers)
      t.on('pageerror', (e) => errors.push(e.message))
      await t.goto(`${BASE}/#/mistakes`)
      const dialog = t.locator('dialog.tour')
      const button = (name) => dialog.getByRole('button', { name, exact: true })
      await dialog.waitFor({ timeout: 5000 })
      const texts = []
      for (let i = 1; i <= 5; i++) {
        texts.push(await dialog.locator('.tour__text').innerText())
        expect((await dialog.innerText()).includes(`Step ${i} of 5`), `no "Step ${i} of 5"`)
        if (i < 5) await button('Next').click()
      }
      expect(new Set(texts).size === 5 && texts[1].includes('Bring your own AI key') && texts[2].includes('Accessibility'), `steps: ${texts.join(' / ')}`)
      await button('Back').click()
      expect(await dialog.locator('.tour__text').innerText() === texts[3], 'Back does not go back')
      for (const theme of ['mypal', 'light', 'dark']) {
        await t.evaluate((v) => { if (v === 'mypal') delete document.documentElement.dataset.theme; else document.documentElement.dataset.theme = v }, theme)
        await t.waitForTimeout(300)
        const low = await t.evaluate(() => contrastFailures().filter(Boolean))
        expect(!low.length, `${theme}: ${low.join('; ')}`)
      }
      await t.keyboard.press('Escape')
      await dialog.waitFor({ state: 'hidden' })
      await t.reload()
      await t.locator('main.screen > *').first().waitFor()
      expect(!(await dialog.isVisible()), 'the tutorial came back after it was closed')
      await t.getByRole('button', { name: 'Show the tutorial' }).click()
      await dialog.waitFor()
      expect((await dialog.innerText()).includes('Step 1 of 5'), 'reopened tutorial does not start at step 1')
      for (let i = 1; i < 5; i++) await button('Next').click()
      await button('Done').click()
      await dialog.waitFor({ state: 'hidden' })
    } finally { await ctx.close() }
  })
  await step('tour: Windows copy, and blocked storage does not break the app', async () => {
    const ctx = await browser.newContext({ userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)', viewport: { width: 1280, height: 800 } })
    try {
      const t = await ctx.newPage()
      const own = []
      t.on('pageerror', (e) => own.push(e.message))
      await t.addInitScript(() => Object.defineProperty(window, 'localStorage', { get() { throw new Error('storage blocked') } }))
      await t.goto(`${BASE}/#/mistakes`)
      const dialog = t.locator('dialog.tour')
      await dialog.waitFor({ timeout: 5000 })
      for (let i = 1; i < 3; i++) await dialog.getByRole('button', { name: 'Next', exact: true }).click()
      const text = await dialog.locator('.tour__text').innerText()
      expect(text.includes('Improve view') && !text.includes('Accessibility'), `Windows step 3: ${text}`)
      await dialog.getByRole('button', { name: 'Skip', exact: true }).click()
      await dialog.waitFor({ state: 'hidden' })
      await t.locator('main.screen > *').first().waitFor()
      expect(!own.length, own.join(' | '))
    } finally { await ctx.close() }
  })
  await step('no page errors', async () => expect(!errors.length, errors.join(' | ')))
} finally {
  // Clean up what this run created.
  for (const m of await api('/mistakes?limit=100000')) if (!before.mistakes.has(m.id)) await api('/delete', { kind: 'mistake', id: m.id })
  for (const p of await api('/patterns?all=true')) if (!before.patterns.has(p.id)) await api('/delete', { kind: 'pattern', id: p.id })
  await browser.close()
  agent.kill()
}
console.log(`\n${passed} passed, ${failed} failed`)
process.exit(failed ? 1 : 0)
