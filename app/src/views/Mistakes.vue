<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { api, CATEGORIES, day, label, type Example, type Mistake, type Pattern } from '../api'
import { route, setQuery } from '../route'
import { onWindows } from '../platform'
import { BookOpen, Check, EyeOff, Trash2, Undo2 } from '@lucide/vue'

const emit = defineEmits<{ changed: [] }>()
const windows = [['7', '7 days'], ['30', '30 days'], ['90', '90 days'], ['all', 'All time']]
const days = computed(() => route.value.query.days ?? '30')
const lang = computed(() => route.value.query.lang ?? '')
const category = computed(() => route.value.query.category ?? '')
const showIgnored = computed(() => route.value.query.ignored === '1')

const tab = computed(() => (route.value.query.tab === 'achieved' ? 'achieved' : 'active'))

/** In the window: what to work on. All time: what was checked off (mastery is not window-bound). */
const patterns = ref<Pattern[] | null>(null)
const allTime = ref<Pattern[] | null>(null)
const recent = ref<Mistake[] | null>(null)
const error = ref('')
const open = ref<Record<string, Example[] | 'loading' | string>>({})
const undo = ref<{ p: Pattern; kind: 'ignored' | 'mastered' } | null>(null)

async function load() {
  error.value = ''
  patterns.value = null
  const q = new URLSearchParams()
  if (lang.value) q.set('lang', lang.value)
  if (category.value) q.set('category', category.value)
  if (showIgnored.value) q.set('all', 'true')
  const w = new URLSearchParams(q)
  if (days.value !== 'all') w.set('days', days.value)
  try {
    const [p, a, m] = await Promise.all([api<Pattern[]>(`/patterns?${w}`), api<Pattern[]>(`/patterns?${q}`), api<Mistake[]>('/mistakes?limit=12')])
    patterns.value = p
    allTime.value = a
    recent.value = m
  } catch (e) { error.value = (e as Error).message }
}
watch(() => route.value.query, load, { immediate: true, deep: true })

const active = computed(() => patterns.value?.filter((p) => !p.mastered) ?? null)
const achieved = computed(() => allTime.value?.filter((p) => p.mastered).sort((x, y) => (y.mastered ?? 0) - (x.mastered ?? 0)) ?? null)
const languages = computed(() => [...new Set((recent.value ?? []).map((m) => m.lang).concat((allTime.value ?? []).map((p) => p.lang)))].sort())

/** Day counts for the bars: the window's days (30 for all time and for achieved), oldest first. */
function strip(p: Pattern) {
  const n = tab.value === 'achieved' || days.value === 'all' ? 30 : Number(days.value)
  const today = Math.floor(Date.now() / 86_400_000)
  const by = new Map(p.trend)
  return Array.from({ length: n }, (_, i) => by.get(today - n + 1 + i) ?? 0)
}
const peak = (p: Pattern) => Math.max(1, ...strip(p))
const pairs = (p: Pattern) => [...new Map(p.examples.map(([o, c]) => [`${o}\u0000${c}`, [o, c] as [string, string]])).values()].slice(0, 3)
const cleanDays = (p: Pattern) => Math.max(0, Math.floor((Date.now() / 1000 - p.last_ts) / 86_400))
/** Fewer in the last 14 days than the 14 before: from real occurrences, nothing else. */
function improving(p: Pattern) {
  const today = Math.floor(Date.now() / 86_400_000)
  let recentN = 0, before = 0
  for (const [d, c] of p.trend) {
    if (d > today - 14) recentN += c
    else if (d > today - 28) before += c
  }
  return before > 0 && recentN < before
}

async function toggleExamples(p: Pattern) {
  if (open.value[p.id]) { delete open.value[p.id]; return }
  open.value[p.id] = 'loading'
  try { open.value[p.id] = await api<Example[]>(`/patterns/${p.id}/examples`) }
  catch (e) { open.value[p.id] = (e as Error).message }
}

async function suppress(p: Pattern, on: boolean) {
  await api(`/patterns/${p.id}/suppress`, { body: { on } })
  undo.value = on ? { p, kind: 'ignored' } : null
  await load()
}

async function master(p: Pattern, on: boolean) {
  await api(`/patterns/${p.id}/master`, { body: { on } })
  undo.value = on ? { p, kind: 'mastered' } : null
  await load()
}

function revert() {
  const u = undo.value
  if (u) (u.kind === 'ignored' ? suppress(u.p, false) : master(u.p, false))
}

async function removePattern(p: Pattern) {
  if (!confirm(`Delete "${p.description}" and its ${p.count} remembered mistakes? This cannot be undone.`)) return
  await api('/delete', { body: { kind: 'pattern', id: p.id } })
  await load(); emit('changed')
}

async function removeMistake(m: Mistake) {
  await api('/delete', { body: { kind: 'mistake', id: m.id } })
  await load(); emit('changed')
}
</script>

<template>
  <section aria-labelledby="mistakes-h" class="stack">
    <h1 id="mistakes-h" class="visually-hidden">Your recurring mistakes</h1>

    <form class="m-bar" @submit.prevent>
      <div class="m-tabs" role="tablist" aria-label="List">
        <a role="tab" :aria-selected="tab === 'active'" :href="`#/mistakes`" @click.prevent="setQuery({ tab: undefined })">To work on <span class="num muted">{{ active?.length ?? '' }}</span></a>
        <a role="tab" :aria-selected="tab === 'achieved'" href="#/mistakes?tab=achieved" @click.prevent="setQuery({ tab: 'achieved' })">Achieved <span class="num muted">{{ achieved?.length ?? '' }}</span></a>
      </div>
      <div class="m-filters">
        <fieldset v-show="tab === 'active'" class="seg seg--s">
          <legend class="visually-hidden">Time window</legend>
          <template v-for="[v, t] in windows" :key="v">
            <input :id="`w${v}`" type="radio" name="window" :value="v" :checked="days === v" @change="setQuery({ days: v })" />
            <label :for="`w${v}`">{{ t }}</label>
          </template>
        </fieldset>
        <select name="lang" aria-label="Language" :value="lang" @change="setQuery({ lang: ($event.target as HTMLSelectElement).value || undefined })">
          <option value="">All languages</option>
          <option v-for="l in languages" :key="l" :value="l">{{ l }}</option>
        </select>
        <select name="category" aria-label="Category" :value="category" @change="setQuery({ category: ($event.target as HTMLSelectElement).value || undefined })">
          <option value="">All categories</option>
          <option v-for="c in CATEGORIES" :key="c" :value="c">{{ label(c) }}</option>
        </select>
        <label class="check">
          <input type="checkbox" name="ignored" :checked="showIgnored" @change="setQuery({ ignored: ($event.target as HTMLInputElement).checked ? '1' : undefined })" />
          <span>Ignored</span>
        </label>
      </div>
    </form>

    <p v-if="undo" class="notice" role="status">
      “{{ undo.p.description }}” {{ undo.kind === 'ignored' ? 'will no longer be flagged.' : 'moved to Achieved.' }}
      <button type="button" class="link" @click="revert">Undo</button>
    </p>

    <div v-if="error" class="state state--error" role="alert">
      <p>Could not load your mistakes: {{ error }}</p>
      <button type="button" class="btn btn--quiet" @click="load">Try again</button>
    </div>
    <ol v-else-if="!patterns" class="ledger" aria-busy="true" aria-label="Loading patterns">
      <li v-for="i in 4" :key="i" class="mrow skeleton"><span /></li>
    </ol>

    <template v-else-if="tab === 'active'">
      <div v-if="!active?.length" class="state">
        <p>Nothing to work on in this window.</p>
        <!-- Windows phase 1 checks no text in other apps (F10-AC4): only Improve records mistakes there. -->
        <p v-if="onWindows" class="muted">Paste text into Improve and choose Find mistakes. Each mistake you fix there gathers here, grouped by pattern.</p>
        <p v-else class="muted">Write in any app with myPal running and your mistakes gather here, grouped by pattern.</p>
        <a class="btn btn--quiet" href="#/improve">Check a sentence</a>
      </div>
      <ol v-else class="ledger">
        <li v-for="p in active" :key="p.id" class="mrow">
          <button type="button" class="tick" :aria-label="`Mark “${p.description}” as mastered`" title="I no longer make this mistake" @click="master(p, true)"><Check aria-hidden="true" /></button>
          <div class="mrow__main">
            <h2 class="mrow__title">{{ p.description }}</h2>
            <p class="mrow__pairs"><span v-for="([o, c], i) in pairs(p)" :key="i" class="pair"><del>{{ o }}</del> <ins>{{ c }}</ins></span></p>
            <p class="muted small">{{ label(p.category) }}, {{ p.lang }}, last on {{ day(p.last_ts) }}
              <span v-if="p.suppressed" class="tag tag--out">ignored</span>
              <span v-else-if="improving(p)" class="tag tag--in">improving</span>
            </p>
          </div>
          <div class="mrow__chart">
            <svg class="bars" :viewBox="`0 0 ${strip(p).length * 5} 28`" preserveAspectRatio="none" role="img" :aria-label="`How often per day, last ${days === 'all' ? 30 : days} days`">
              <rect v-for="(c, i) in strip(p)" :key="i" :x="i * 5" :y="28 - Math.max(c ? 3 : 1, (c / peak(p)) * 28)" width="3.5" rx="1" :height="Math.max(c ? 3 : 1, (c / peak(p)) * 28)" :class="c ? 'bars__on' : 'bars__off'" />
            </svg>
          </div>
          <p class="mrow__count"><span class="num">{{ p.count }}</span><span class="muted small">{{ p.count === 1 ? 'time' : 'times' }}</span></p>
          <div class="mrow__actions">
            <button type="button" class="icon-btn" aria-label="Examples" title="Examples of correct use" :aria-expanded="!!open[p.id]" @click="toggleExamples(p)"><BookOpen aria-hidden="true" /></button>
            <button v-if="!p.suppressed" type="button" class="icon-btn" aria-label="Not a mistake" title="Not a mistake: stop flagging it" @click="suppress(p, true)"><EyeOff aria-hidden="true" /></button>
            <button v-else type="button" class="icon-btn" aria-label="Flag again" title="Flag again" @click="suppress(p, false)"><Undo2 aria-hidden="true" /></button>
            <button type="button" class="icon-btn" aria-label="Delete" title="Delete this pattern and its mistakes" @click="removePattern(p)"><Trash2 aria-hidden="true" /></button>
          </div>
          <div v-if="open[p.id]" class="mrow__examples">
            <p v-if="open[p.id] === 'loading'" class="muted small" aria-busy="true">Finding examples of correct use</p>
            <p v-else-if="typeof open[p.id] === 'string'" class="small error-text">{{ open[p.id] }}</p>
            <ul v-else class="examples__list">
              <li v-for="(x, i) in (open[p.id] as Example[])" :key="i">
                <span>{{ x.text }}</span>
                <span class="tag" :class="x.source === 'own' ? 'tag--in' : 'tag--out'">{{ x.source === 'own' ? 'yours' : 'generated' }}</span>
              </li>
            </ul>
          </div>
        </li>
      </ol>
    </template>

    <template v-else>
      <div v-if="!achieved?.length" class="state">
        <p>Nothing checked off yet.</p>
        <p class="muted">Tick a pattern in To work on once you stop making it. If it comes back, it returns to the list by itself.</p>
      </div>
      <ol v-else class="ledger">
        <li v-for="p in achieved" :key="p.id" class="mrow mrow--done">
          <button type="button" class="tick tick--on" :aria-label="`Put “${p.description}” back on the list`" title="Put back on the list" @click="master(p, false)"><Check aria-hidden="true" /></button>
          <div class="mrow__main">
            <h2 class="mrow__title">{{ p.description }}</h2>
            <p class="mrow__pairs"><span v-for="([o, c], i) in pairs(p)" :key="i" class="pair"><del>{{ o }}</del> <ins>{{ c }}</ins></span></p>
            <p class="muted small">{{ p.count }} {{ p.count === 1 ? 'time' : 'times' }} before, the last on {{ day(p.last_ts) }}</p>
          </div>
          <div class="mrow__chart">
            <svg class="bars" :viewBox="`0 0 ${strip(p).length * 5} 28`" preserveAspectRatio="none" role="img" aria-label="How often per day, last 30 days">
              <rect v-for="(c, i) in strip(p)" :key="i" :x="i * 5" :y="28 - Math.max(c ? 3 : 1, (c / peak(p)) * 28)" width="3.5" rx="1" :height="Math.max(c ? 3 : 1, (c / peak(p)) * 28)" :class="c ? 'bars__on' : 'bars__off'" />
            </svg>
          </div>
          <p class="mrow__count"><span class="num">{{ cleanDays(p) }}</span><span class="muted small">{{ cleanDays(p) === 1 ? 'day clean' : 'days clean' }}</span></p>
          <p class="mrow__actions muted small">Achieved {{ day(p.mastered!) }}</p>
        </li>
      </ol>
    </template>
  </section>

  <section v-if="recent?.length && tab === 'active'" aria-labelledby="recent-h" class="stack">
    <h2 id="recent-h" class="label">Recently remembered</h2>
    <table class="table">
      <thead><tr><th scope="col">Date</th><th scope="col">Mistake</th><th scope="col">App</th><th scope="col">Outcome</th><th scope="col"><span class="visually-hidden">Actions</span></th></tr></thead>
      <tbody>
        <tr v-for="m in recent" :key="m.id">
          <td class="num">{{ day(m.ts) }}</td>
          <td><span class="pair"><del>{{ m.original }}</del> <ins>{{ m.correction }}</ins></span><span class="muted small block">{{ m.sentence }}</span></td>
          <td class="muted small">{{ m.app || 'myPal' }}</td>
          <td><span class="tag" :class="m.outcome === 'accepted' ? 'tag--in' : 'tag--out'">{{ m.outcome }}</span></td>
          <td><button type="button" class="link small" :aria-label="`Delete ${m.original}`" @click="removeMistake(m)">Delete</button></td>
        </tr>
      </tbody>
    </table>
  </section>
</template>
