<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Check, Copy } from '@lucide/vue'
import { api, LANGUAGES } from '../api'
import { route, setQuery } from '../route'

interface Translation { source_lang: string; target_lang: string; formality: string; text: string }

const targets = LANGUAGES
const names = Object.fromEntries(targets)
const to = computed(() => route.value.query.to ?? 'en')
const formality = computed(() => route.value.query.formality ?? 'default')

// Target language as a searchable field: the platform's datalist filters as you type; a name or
// code that matches is applied, anything else puts the current language back.
const toText = ref(names[to.value] ?? to.value)
watch(to, (c) => { toText.value = names[c] ?? c })
function pickTarget() {
  const q = toText.value.trim().toLowerCase()
  const hit = targets.find(([c, n]) => n.toLowerCase() === q || c === q)
  if (hit) setQuery({ to: hit[0] })
  toText.value = names[hit?.[0] ?? to.value] ?? to.value
}

const source = ref('')
const result = ref<Translation | null>(null)
const busy = ref(false)
const error = ref('')
const picked = ref<{ index: number; word: string; alts: string[] | null; error?: string } | null>(null)

let timer = 0
let ctl: AbortController | null = null
// Translate as you type, after a pause; a newer request cancels the older one (F5-AC4).
function schedule() {
  clearTimeout(timer)
  timer = window.setTimeout(run, 700)
}
async function run() {
  ctl?.abort()
  picked.value = null
  if (!source.value.trim()) { result.value = null; busy.value = false; return }
  ctl = new AbortController()
  busy.value = true
  error.value = ''
  try {
    result.value = await api<Translation>('/translate', { body: { text: source.value, to: to.value, formality: formality.value }, signal: ctl.signal })
  } catch (e) {
    if ((e as Error).name !== 'AbortError') error.value = (e as Error).message
  } finally { busy.value = false }
}
watch(source, schedule)
watch([to, formality], run)

const words = computed(() => (result.value?.text ?? '').split(/(\s+)/))

async function alternatives(index: number) {
  const word = words.value[index].replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, '')
  if (!word || !result.value) return
  picked.value = { index, word, alts: null }
  try {
    const { alternatives: alts } = await api<{ alternatives: string[] }>('/alternatives', { body: { phrase: word, translation: result.value.text, to: to.value } })
    if (picked.value?.index === index) picked.value.alts = alts
  } catch (e) { if (picked.value) picked.value.error = (e as Error).message }
}

function use(alt: string) {
  if (!result.value || !picked.value) return
  const w = [...words.value]
  w[picked.value.index] = w[picked.value.index].replace(picked.value.word, alt)
  result.value = { ...result.value, text: w.join('') }
  picked.value = null
}

const copied = ref(false)
async function copy() {
  if (!result.value) return
  await navigator.clipboard.writeText(result.value.text)
  copied.value = true
  setTimeout(() => (copied.value = false), 1500)
}
</script>

<template>
  <section aria-labelledby="tr-h" class="stack">
    <h1 id="tr-h" class="visually-hidden">Translate</h1>

    <div class="toolbar">
      <label class="field field--inline">
        <span>Into</span>
        <input v-model="toText" name="to" type="text" list="to-langs" autocomplete="off" spellcheck="false" placeholder="Search a language" @focus="($event.target as HTMLInputElement).select()" @change="pickTarget" />
        <datalist id="to-langs"><option v-for="[c, n] in targets" :key="c" :value="n" /></datalist>
      </label>
      <fieldset class="seg">
        <legend class="visually-hidden">Formality</legend>
        <template v-for="[v, t] in [['default', 'Natural'], ['formal', 'Formal'], ['informal', 'Informal']]" :key="v">
          <input :id="`f${v}`" type="radio" name="formality" :value="v" :checked="formality === v" @change="setQuery({ formality: v })" />
          <label :for="`f${v}`">{{ t }}</label>
        </template>
      </fieldset>
    </div>

    <div class="panes">
      <div class="pane">
        <label for="tr-src" class="pane__label">{{ result ? `Detected: ${names[result.source_lang] ?? result.source_lang}` : 'Your text' }}</label>
        <textarea id="tr-src" v-model="source" name="source" rows="10" placeholder="Type or paste text to translate" spellcheck="false" />
      </div>
      <div class="pane pane--out" :aria-busy="busy">
        <p class="pane__label">{{ names[to] }}<span v-if="busy" class="muted">, translating</span></p>
        <div class="pane__body" aria-live="polite">
          <p v-if="error" class="error-text">Translation failed: {{ error }}. <button type="button" class="link" @click="run">Try again</button></p>
          <p v-else-if="!result" class="muted">The translation appears here as you type.</p>
          <p v-else class="out-text">
            <template v-for="(w, i) in words" :key="i">
              <button v-if="w.trim()" type="button" class="word" :aria-pressed="picked?.index === i" @click="alternatives(i)">{{ w }}</button>
              <template v-else>{{ w }}</template>
            </template>
          </p>
        </div>
        <div v-if="result" class="pane__foot">
          <button type="button" class="icon-btn" :aria-label="copied ? 'Copied' : 'Copy translation'" :title="copied ? 'Copied' : 'Copy translation'" @click="copy"><component :is="copied ? Check : Copy" aria-hidden="true" /></button>
          <span class="visually-hidden" role="status">{{ copied ? 'Copied' : '' }}</span>
        </div>
      </div>
    </div>

    <div v-if="picked" class="well alts" role="region" aria-label="Alternatives">
      <p class="small">Instead of <strong>{{ picked.word }}</strong></p>
      <p v-if="picked.error" class="error-text small">{{ picked.error }}</p>
      <p v-else-if="!picked.alts" class="muted small" aria-busy="true">Looking for alternatives</p>
      <p v-else-if="!picked.alts.length" class="muted small">No better alternative found.</p>
      <div v-else class="actions">
        <button v-for="a in picked.alts" :key="a" type="button" class="btn btn--quiet btn--s" @click="use(a)">{{ a }}</button>
      </div>
    </div>
  </section>
</template>
