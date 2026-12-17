<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { api, CATEGORIES, label, type Config, type Status } from '../api'

defineProps<{ status: Status | null }>()
const emit = defineEmits<{ changed: [] }>()

const cfg = ref<Config | null>(null)
const agent = ref<{ trusted?: boolean; watching?: boolean; paused?: boolean; headless?: boolean } | null>(null)
const error = ref('')
const saved = ref('')
const denylist = ref('')
const languages = ref('')

async function load() {
  try {
    cfg.value = await api<Config>('/config')
    denylist.value = cfg.value.denylist.join('\n')
    languages.value = cfg.value.languages.join(', ')
    agent.value = await api('/agent')
  } catch (e) { error.value = (e as Error).message }
}
onMounted(load)

async function save(patch: Record<string, unknown>, what: string) {
  error.value = ''; saved.value = ''
  try {
    cfg.value = await api<Config>('/config', { method: 'PUT', body: patch })
    saved.value = what
    emit('changed')
  } catch (e) { error.value = (e as Error).message }
}

function toggleCategory(c: string, on: boolean) {
  if (!cfg.value) return
  const next = on ? [...new Set([...cfg.value.categories, c])] : cfg.value.categories.filter((x) => x !== c)
  save({ categories: next }, 'Checks updated')
}

// First run: Meridian account and key (Keychain), schema, demo-mode probe.
const setting = ref(false)
const setupResult = ref('')
async function setup() {
  setting.value = true; setupResult.value = ''
  try {
    const r = await api<{ bootstrapped_meridian: boolean; demo_mode: boolean; embed_dim: number }>('/init', { body: {} })
    setupResult.value = r.demo_mode ? 'Connected in demo mode: add an LLM provider to get real answers.' : 'Connected. myPal is ready.'
    emit('changed')
    load()
  } catch (e) { setupResult.value = `Setup failed: ${(e as Error).message}` }
  finally { setting.value = false }
}

// Appearance (F9-AC7): this window only, kept in localStorage; main.ts applies it before mount.
const theme = ref(document.documentElement.dataset.theme ?? 'mypal')
function setTheme(t: string) {
  theme.value = t
  localStorage.setItem('mypal-theme', t)
  if (t === 'mypal') delete document.documentElement.dataset.theme
  else document.documentElement.dataset.theme = t
}

// Data
async function exportData() {
  const data = await api('/export')
  const a = document.createElement('a')
  a.href = URL.createObjectURL(new Blob([JSON.stringify(data, null, 2)], { type: 'application/json' }))
  a.download = `mypal-export-${new Date().toISOString().slice(0, 10)}.json`
  a.click()
  URL.revokeObjectURL(a.href)
}
const importMsg = ref('')
async function importData(ev: Event) {
  const file = (ev.target as HTMLInputElement).files?.[0]
  if (!file) return
  importMsg.value = 'Importing'
  try {
    const r = await api<{ imported: number }>('/import', { body: JSON.parse(await file.text()) })
    importMsg.value = `Imported ${r.imported} records.`
    emit('changed')
  } catch (e) { importMsg.value = `Import failed: ${(e as Error).message}` }
}
const range = ref({ from: '', to: '' })
const deleteMsg = ref('')
async function deleteRange() {
  const from = Date.parse(range.value.from) / 1000
  const to = Date.parse(range.value.to) / 1000 + 86400
  if (!from || !to || !confirm(`Delete every mistake from ${range.value.from} to ${range.value.to}? This cannot be undone.`)) return
  const r = await api<{ deleted: number }>('/delete', { body: { kind: 'range', from, to } })
  deleteMsg.value = `Deleted ${r.deleted} mistakes.`
  emit('changed')
}
async function deleteAll() {
  if (prompt('This deletes every mistake, pattern and goal. Type delete to confirm.') !== 'delete') return
  await api('/delete', { body: { kind: 'all' } })
  deleteMsg.value = 'Everything was deleted.'
  emit('changed')
}
</script>

<template>
  <section aria-labelledby="set-h" class="stack">
    <h1 id="set-h" class="visually-hidden">Settings</h1>
    <p v-if="error" class="state state--error" role="alert">{{ error }}</p>
    <p v-if="saved" class="notice" role="status">{{ saved }}.</p>

    <div v-if="!cfg && !error" class="skeleton well" aria-busy="true" style="min-height: 12rem" />
    <template v-if="cfg">
      <section class="setting" aria-labelledby="s-conn">
        <h2 id="s-conn" class="label">Connection</h2>
        <dl class="facts">
          <div><dt>ChironDB</dt>
          <dd>{{ status?.chirondb.ok ? `running, version ${status.chirondb.version}` : (status?.chirondb.fix ? `down. Run ${status.chirondb.fix}` : 'unknown') }}</dd></div>
          <div><dt>Meridian</dt>
          <dd>{{ status?.meridian.ok ? (status.meridian_key ? 'running, key in Keychain' : 'running, not set up') : (status?.meridian.fix ? `down. Run ${status.meridian.fix}` : 'unknown') }}</dd></div>
          <div><dt>Offline queue</dt>
          <dd class="num">{{ status?.queued ?? 0 }} waiting</dd></div>
        </dl>
        <fieldset class="seg">
          <legend>Where the stack runs</legend>
          <input id="m-b" type="radio" name="mode" value="bundled" :checked="cfg.mode === 'bundled'" @change="save({ mode: 'bundled', meridian_url: 'http://127.0.0.1:8000', chirondb_url: 'http://127.0.0.1:7401' }, 'Switched to this Mac')" />
          <label for="m-b">This Mac</label>
          <input id="m-r" type="radio" name="mode" value="remote" :checked="cfg.mode === 'remote'" @change="save({ mode: 'remote' }, 'Switched to another host')" />
          <label for="m-r">Another host</label>
        </fieldset>
        <p class="muted small">Switching hosts keeps your data where it is. Export here, then import on the other host.</p>
        <form class="form" @submit.prevent="save({ meridian_url: cfg.meridian_url, chirondb_url: cfg.chirondb_url }, 'Endpoints saved')">
          <label class="field"><span>Meridian</span><input v-model="cfg.meridian_url" name="meridian_url" type="url" autocomplete="off" :readonly="cfg.mode === 'bundled'" /></label>
          <label class="field"><span>ChironDB</span><input v-model="cfg.chirondb_url" name="chirondb_url" type="url" autocomplete="off" :readonly="cfg.mode === 'bundled'" /></label>
          <div class="actions">
            <button v-if="cfg.mode === 'remote'" type="submit" class="btn btn--quiet">Save endpoints</button>
            <button type="button" class="btn" :disabled="setting" :aria-busy="setting" @click="setup">{{ setting ? 'Connecting' : status?.meridian_key ? 'Check connection' : 'Set up myPal' }}</button>
          </div>
          <p class="helper small" role="status">{{ setupResult }}</p>
        </form>
      </section>

      <section class="setting" aria-labelledby="s-ax">
        <h2 id="s-ax" class="label">Reading what you type</h2>
        <template v-if="agent?.headless">
          <span class="tag tag--out">off</span>
          <p class="small">The agent is running without its menu-bar part (headless), so it does not read other apps. Start it normally to check as you write.</p>
        </template>
        <template v-else-if="agent?.trusted">
          <span class="tag tag--in">allowed</span>
          <p class="small">myPal can read the text field you are typing in. Password fields and the apps below are never read.</p>
        </template>
        <div v-else class="stack-s">
          <span class="tag tag--out">not allowed yet</span>
          <p class="small">To check your writing in other apps, myPal needs Accessibility access.</p>
          <ol class="steps small">
            <li>Open System Settings, then Privacy and Security, then Accessibility.</li>
            <li>Turn on myPal (add it with the plus button if it is not listed).</li>
            <li>Come back here; the status updates by itself.</li>
          </ol>
          <p class="muted small">myPal reads only the sentence you just wrote, sends only that sentence to check it, and stores only sentences that had a mistake.</p>
        </div>
        <label class="check">
          <input type="checkbox" name="paused" :checked="cfg.paused" @change="save({ paused: String(($event.target as HTMLInputElement).checked) }, 'Checking ' + (cfg.paused ? 'resumed' : 'paused'))" />
          <span>Pause checking (also ⌃⌥⌘P anywhere)</span>
        </label>
      </section>

      <section class="setting" aria-labelledby="s-check">
        <h2 id="s-check" class="label">What to check</h2>
        <fieldset class="checks">
          <legend>Categories</legend>
          <label v-for="c in CATEGORIES" :key="c" class="check">
            <input type="checkbox" :name="`cat-${c}`" :checked="cfg.categories.includes(c)" @change="toggleCategory(c, ($event.target as HTMLInputElement).checked)" />
            <span>{{ label(c) }}</span>
          </label>
        </fieldset>
        <label class="check">
          <input type="checkbox" name="suggest_sentences" :checked="cfg.suggest_sentences" @change="save({ suggest_sentences: String(($event.target as HTMLInputElement).checked) }, 'Saved')" />
          <span>Suggest a clearer version of sentences that have no mistakes</span>
        </label>
        <label class="check">
          <input type="checkbox" name="suggest_words" :checked="cfg.suggest_words" @change="save({ suggest_words: String(($event.target as HTMLInputElement).checked) }, 'Saved')" />
          <span>Suggest stronger words for correct but weak ones</span>
        </label>
        <label class="check">
          <input type="checkbox" name="tab_accepts" :checked="cfg.tab_accepts" @change="save({ tab_accepts: String(($event.target as HTMLInputElement).checked) }, 'Saved')" />
          <span>Tab accepts the suggestion next to the cursor</span>
        </label>
        <form class="form" @submit.prevent="save({ languages: languages, debounce_ms: String(cfg.debounce_ms) }, 'Saved')">
          <label class="field"><span>Languages you write in</span><input v-model="languages" name="languages" autocomplete="off" placeholder="en, id" /></label>
          <label class="field"><span>Pause before checking (ms)</span><input v-model.number="cfg.debounce_ms" name="debounce" type="number" min="200" max="5000" step="100" inputmode="numeric" /></label>
          <button type="submit" class="btn btn--quiet">Save</button>
        </form>
      </section>

      <section class="setting" aria-labelledby="s-deny">
        <h2 id="s-deny" class="label">Apps never read</h2>
        <form class="form" @submit.prevent="save({ denylist: denylist.split('\n').map((s) => s.trim()).filter(Boolean) }, 'App list saved')">
          <label class="field"><span>One bundle id per line</span><textarea v-model="denylist" name="denylist" rows="5" spellcheck="false" /></label>
          <div class="actions"><button type="submit" class="btn btn--quiet">Save app list</button></div>
        </form>
      </section>

      <section class="setting" aria-labelledby="s-look">
        <h2 id="s-look" class="label">Appearance</h2>
        <fieldset class="seg">
          <legend>Theme</legend>
          <template v-for="[key, name] in [['mypal', 'myPal'], ['light', 'Light'], ['dark', 'Dark']]" :key="key">
            <input :id="`th-${key}`" type="radio" name="theme" :value="key" :checked="theme === key" @change="setTheme(key)" />
            <label :for="`th-${key}`">{{ name }}</label>
          </template>
        </fieldset>
      </section>

      <section class="setting" aria-labelledby="s-data">
        <h2 id="s-data" class="label">Your data</h2>
        <div class="actions">
          <button type="button" class="btn btn--quiet" @click="exportData">Export everything</button>
          <label class="btn btn--quiet file">Import an export<input type="file" name="import" accept="application/json" @change="importData" /></label>
        </div>
        <p class="helper small" role="status">{{ importMsg }}</p>
        <form class="form" @submit.prevent="deleteRange">
          <label class="field"><span>From</span><input v-model="range.from" name="from" type="date" required /></label>
          <label class="field"><span>To</span><input v-model="range.to" name="to" type="date" required /></label>
          <button type="submit" class="btn btn--quiet">Delete this range</button>
        </form>
        <div class="actions"><button type="button" class="link small" @click="deleteAll">Delete everything</button></div>
        <p class="helper small" role="status">{{ deleteMsg }}</p>
      </section>
    </template>
  </section>
</template>
