<script setup lang="ts">
import { computed, ref } from 'vue'
import { api, label, type Span } from '../api'
import { route, setQuery } from '../route'

const emit = defineEmits<{ changed: [] }>()
const tones = ['neutral', 'formal', 'casual', 'concise']
const tone = computed(() => route.value.query.tone ?? 'neutral')

const text = ref('')
const spans = ref<Span[] | null>(null)
const rewrites = ref<string[] | null>(null)
const busy = ref<'' | 'check' | 'rewrite'>('')
const handled = ref(0)
const error = ref('')

async function check() {
  busy.value = 'check'; error.value = ''; rewrites.value = null; handled.value = 0
  try { spans.value = await api<Span[]>('/check', { body: { text: text.value } }) }
  catch (e) { error.value = (e as Error).message }
  finally { busy.value = '' }
}

async function rewrite() {
  busy.value = 'rewrite'; error.value = ''; spans.value = null
  try { rewrites.value = await api<string[]>('/improve', { body: { text: text.value, tone: tone.value } }) }
  catch (e) { error.value = (e as Error).message }
  finally { busy.value = '' }
}

/** Replace the span (API offsets are UTF-16, the same units as JS string indices), then remember it. */
async function fix(s: Span) {
  const u = text.value
  const at = s.offset
  if (u.slice(at, at + s.original.length) === s.original) {
    text.value = u.slice(0, at) + s.correction + u.slice(at + s.original.length)
    const delta = s.correction.length - s.original.length
    spans.value = (spans.value ?? []).filter((x) => x !== s).map((x) => (x.offset > s.offset ? { ...x, offset: x.offset + delta } : x))
  }
  handled.value++
  await api('/record', { body: { span: s, app: 'myPal', outcome: 'accepted' } })
  emit('changed')
}

async function dismiss(s: Span) {
  spans.value = (spans.value ?? []).filter((x) => x !== s)
  handled.value++
  await api('/record', { body: { span: s, app: 'myPal', outcome: 'dismissed' } })
}

const empty = computed(() => !text.value.trim())
</script>

<template>
  <section aria-labelledby="im-h" class="stack">
    <div class="head-row">
      <h1 id="im-h">Check and improve</h1>
      <p class="muted">Find the mistakes in a passage, or get rewrites in another tone. Fixes you accept are remembered.</p>
    </div>

    <label for="im-text" class="visually-hidden">Text</label>
    <textarea id="im-text" v-model="text" name="text" rows="7" placeholder="Paste a sentence or a paragraph" spellcheck="false" />

    <div class="toolbar">
      <button type="button" class="btn" :disabled="empty || !!busy" :aria-busy="busy === 'check'" @click="check">{{ busy === 'check' ? 'Checking' : 'Find mistakes' }}</button>
      <fieldset class="seg">
        <legend class="visually-hidden">Tone</legend>
        <template v-for="t in tones" :key="t">
          <input :id="`t${t}`" type="radio" name="tone" :value="t" :checked="tone === t" @change="setQuery({ tone: t })" />
          <label :for="`t${t}`">{{ t[0].toUpperCase() + t.slice(1) }}</label>
        </template>
      </fieldset>
      <button type="button" class="btn btn--quiet" :disabled="empty || !!busy" :aria-busy="busy === 'rewrite'" @click="rewrite">{{ busy === 'rewrite' ? 'Rewriting' : 'Rewrite' }}</button>
    </div>

    <div v-if="error" class="state state--error" role="alert"><p>{{ error }}</p></div>

    <div v-if="spans" aria-live="polite">
      <p v-if="!spans.length" class="state">{{ handled ? 'All handled. Accepted fixes are remembered.' : 'No mistakes found.' }}</p>
      <ul v-else class="ruled-list">
        <li v-for="(s, i) in spans" :key="i" class="fix-row">
          <div>
            <p class="pair big"><del>{{ s.original }}</del> <ins>{{ s.correction }}</ins></p>
            <p class="muted small">{{ s.explanation }} {{ label(s.category) }}, {{ s.language }}.</p>
          </div>
          <div class="actions">
            <button type="button" class="btn btn--quiet btn--s" @click="fix(s)">Fix</button>
            <button type="button" class="link small" @click="dismiss(s)">Not a mistake</button>
          </div>
        </li>
      </ul>
    </div>

    <div v-if="rewrites" aria-live="polite">
      <ul class="ruled-list">
        <li v-for="(r, i) in rewrites" :key="i" class="fix-row">
          <p>{{ r }}</p>
          <div class="actions">
            <button type="button" class="btn btn--quiet btn--s" @click="text = r; rewrites = null">Use this</button>
          </div>
        </li>
      </ul>
    </div>
  </section>
</template>
