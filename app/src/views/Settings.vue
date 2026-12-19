<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { api, CATEGORIES, label, type Config, type Provider, type Status } from '../api'
import ProviderPicker from '../components/ProviderPicker.vue'
import { onWindows } from '../platform'

const vault = onWindows ? 'Credential Manager' : 'Keychain'

const props = defineProps<{ status: Status | null }>()
const emit = defineEmits<{ changed: [] }>()

const cfg = ref<Config | null>(null)
const agent = ref<{ trusted?: boolean; watching?: boolean; paused?: boolean; headless?: boolean } | null>(null)
const error = ref('')
const saved = ref('')
const denylist = ref('')
const providers = ref<Provider[]>([])
const codes = ref<string[]>([])

async function load() {
  try {
    cfg.value = await api<Config>('/config')
    denylist.value = cfg.value.denylist.join('\n')
    providers.value = await api<Provider[]>('/providers')
    codes.value = await api<string[]>('/languages')
    agent.value = await api('/agent')
  } catch (e) { error.value = (e as Error).message }
}
const loadProviders = async () => { providers.value = await api<Provider[]>('/providers') }
const providerName = (id?: string) => providers.value.find((p) => p.id === id)?.name ?? id ?? ''

// Languages (F7-AC12): every language the core detects, named by the platform, plus any configured
// code it does not detect. The last one cannot be unchecked.
const names = new Intl.DisplayNames(['en'], { type: 'language' })
const langList = computed(() => [...new Set([...codes.value, ...(cfg.value?.languages ?? [])])]
  .map((c) => [c, names.of(c) ?? c] as [string, string])
  .sort((a, b) => a[1].localeCompare(b[1])))
const langQuery = ref('')
const langShown = computed(() => {
  const q = langQuery.value.trim().toLowerCase()
  return q ? langList.value.filter(([c, n]) => n.toLowerCase().includes(q) || c === q) : langList.value
})
function toggleLanguage(c: string, on: boolean) {
  if (!cfg.value) return
  const next = on ? [...new Set([...cfg.value.languages, c])] : cfg.value.languages.filter((x) => x !== c)
  save({ languages: next }, 'Languages updated')
}

// A new embeddings provider or model rebuilds the stored vectors from your data (F8-AC10).
const saving = ref('')
async function saveModel(kind: 'chat' | 'embed', patch: Record<string, string>) {
  saving.value = kind
  await save(patch, kind === 'chat' ? 'Chat model saved' : 'Embeddings saved')
  if (kind === 'embed' && !error.value) await setup()
  saving.value = ''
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
          <div><dt>AI provider</dt>
          <dd>{{ status ? `${providerName(status.llm.chat_provider)} for chat, ${providerName(status.llm.embed_provider)} for embeddings: ` + (status.llm.ok ? (status.llm_key ? 'running' : 'needs a key') : `down. ${status.llm.fix}`) : 'unknown' }}</dd></div>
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
            <button type="button" class="btn" :disabled="setting" :aria-busy="setting" @click="setup">{{ setting ? 'Connecting' : status?.llm_key && status?.embed_dim ? 'Check connection' : 'Set up myPal' }}</button>
          </div>
          <p class="helper small" role="status">{{ setupResult }}</p>
        </form>
      </section>

      <section class="setting" aria-labelledby="s-ai">
        <h2 id="s-ai" class="label">AI model</h2>
        <p class="muted small">Meridian, or any OpenAI-compatible provider: OpenAI, Gemini, Claude, DeepSeek, OpenRouter, Ollama, vLLM. Others (Token Router, a gateway of your own) go under Custom. Keys stay in the {{ vault }}.</p>
        <fieldset class="group">
          <legend>Chat</legend>
          <ProviderPicker v-if="providers.length" kind="chat" :providers="providers" :provider="cfg.chat_provider" :url="cfg.chat_url" :model="cfg.chat_model" :busy="saving === 'chat'" @save="saveModel('chat', $event)" @keys="loadProviders" />
        </fieldset>
        <fieldset class="group">
          <legend>Embeddings</legend>
          <p class="muted small">Embeddings group your mistakes into patterns. Claude and DeepSeek have none. Changing them rebuilds the vectors of your {{ props.status?.counts.mistakes ?? 0 }} mistakes; nothing is deleted.</p>
          <ProviderPicker v-if="providers.length" kind="embed" :providers="providers" :provider="cfg.embed_provider" :url="cfg.embed_url" :model="cfg.embed_model" :busy="saving === 'embed' || setting" @save="saveModel('embed', $event)" @keys="loadProviders" />
        </fieldset>
        <p class="helper small" role="status">{{ setupResult }}</p>
      </section>

      <section class="setting" aria-labelledby="s-ax">
        <h2 id="s-ax" class="label">Reading what you type</h2>
        <template v-if="onWindows">
          <p class="small">On Windows, myPal checks your writing in its own window for now: Improve and Translate.</p>
          <p class="muted small">Checking inside other apps comes in a later version.</p>
        </template>
        <template v-else-if="agent?.headless">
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
        <label v-if="!onWindows" class="check">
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
        <fieldset class="checks">
          <legend>Languages you write in ({{ cfg.languages.length }} chosen)</legend>
          <label class="field"><span>Find a language</span><input v-model="langQuery" name="lang-search" type="search" autocomplete="off" placeholder="Japanese, de, …" /></label>
          <div class="checks-scroll" role="group" aria-label="Languages">
            <p v-if="!langShown.length" class="muted small">No language matches “{{ langQuery }}”.</p>
            <label v-for="[c, n] in langShown" :key="c" class="check">
              <input type="checkbox" :name="`lang-${c}`" :value="c" :checked="cfg.languages.includes(c)" :disabled="cfg.languages.length === 1 && cfg.languages.includes(c)" @change="toggleLanguage(c, ($event.target as HTMLInputElement).checked)" />
              <span>{{ n }}</span>
            </label>
          </div>
        </fieldset>
        <form class="form" @submit.prevent="save({ debounce_ms: String(cfg.debounce_ms) }, 'Saved')">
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
