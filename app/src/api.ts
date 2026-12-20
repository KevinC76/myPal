// The agent's local API. In the app window the agent injects its token into the page; in
// `npm run dev` the Vite proxy adds it.
const token = document.querySelector<HTMLMetaElement>('meta[name="mypal-token"]')?.content ?? ''

export async function api<T = unknown>(path: string, init: { method?: string; body?: unknown; signal?: AbortSignal } = {}): Promise<T> {
  for (let tries = 0; ; tries++) {
    const res = await fetch(`/api${path}`, {
      method: init.method ?? (init.body === undefined ? 'GET' : 'POST'),
      headers: { 'content-type': 'application/json', ...(token ? { 'x-mypal-token': token } : {}) },
      body: init.body === undefined ? undefined : JSON.stringify(init.body),
      signal: init.signal,
    })
    const data = await res.json().catch(() => ({}))
    if (res.ok) return data as T
    const error = (data as { error?: string }).error ?? `HTTP ${res.status}`
    // The agent creates the tables right after ChironDB starts; a read that came first gets another try.
    if (init.body === undefined && error.includes('undefined_table') && tries < 5) {
      await new Promise((r) => setTimeout(r, 1000))
      continue
    }
    throw new Error(error)
  }
}

export interface Span { offset: number; length: number; original: string; correction: string; category: string; explanation: string; language: string; sentence: string; at: number }
export interface Mistake { id: string; ts: number; lang: string; category: string; original: string; correction: string; sentence: string; corrected_sentence: string; explanation: string; app: string; outcome: string; pattern_id: string }
export interface Pattern { id: string; lang: string; category: string; label: string; description: string; count: number; last_ts: number; suppressed: boolean; mastered: number | null; trend: [number, number][]; examples: [string, string][] }
export interface Example { text: string; source: 'own' | 'generated' }
export interface Goal { id: string; text: string; lang: string; target_date: string; created: number; patterns: string[] }
export interface Drill { id: string; goal_id: string; pattern_id: string; kind: 'fix' | 'choose' | 'rewrite'; prompt: string; choices: string[] }
export interface DrillResult { correct: boolean; expected: string; feedback: string; next_review_days: number }
export interface Progress { pattern_id: string; description: string; drills_passed: number; drills_total: number; due_in_days: number; recent: number; previous: number; improved: boolean }
export interface Status { mode: string; chirondb: { ok: boolean; version?: string; error?: string; fix?: string }; llm: { ok: boolean; chat_provider: string; embed_provider: string; error?: string; fix?: string }; llm_key: boolean; demo_mode: boolean; embed_dim: number; counts: Record<string, number>; queued: number; paused: boolean }
export interface Config { tab_accepts: boolean; suggest_sentences: boolean; suggest_words: boolean; mode: string; meridian_url: string; chirondb_url: string; chat_provider: string; chat_url: string; chat_model: string; embed_provider: string; embed_url: string; embed_model: string; embed_dim: number; demo_mode: boolean; languages: string[]; categories: string[]; denylist: string[]; debounce_ms: number; paused: boolean; pattern_threshold: number }

/** Translation targets (the core's LANGS), English and Indonesian first, then by name. */
export const LANGUAGES: [string, string][] = [
  ['en', 'English'], ['id', 'Indonesian'],
  ...([
    ['ar', 'Arabic'], ['bg', 'Bulgarian'], ['bn', 'Bengali'], ['cs', 'Czech'], ['da', 'Danish'], ['de', 'German'],
    ['el', 'Greek'], ['es', 'Spanish'], ['fa', 'Persian'], ['fi', 'Finnish'], ['fr', 'French'], ['he', 'Hebrew'],
    ['hi', 'Hindi'], ['hr', 'Croatian'], ['hu', 'Hungarian'], ['it', 'Italian'], ['ja', 'Japanese'], ['jv', 'Javanese'],
    ['ko', 'Korean'], ['ms', 'Malay'], ['nl', 'Dutch'], ['no', 'Norwegian'], ['pl', 'Polish'], ['pt', 'Portuguese'],
    ['ro', 'Romanian'], ['ru', 'Russian'], ['sk', 'Slovak'], ['su', 'Sundanese'], ['sv', 'Swedish'], ['sw', 'Swahili'],
    ['ta', 'Tamil'], ['th', 'Thai'], ['tl', 'Filipino'], ['tr', 'Turkish'], ['uk', 'Ukrainian'], ['ur', 'Urdu'],
    ['vi', 'Vietnamese'], ['zh', 'Chinese'],
  ] as [string, string][]).sort((a, b) => a[1].localeCompare(b[1])),
]

/** A provider myPal can reach (core `provider::PRESETS`); `base` empty = the user gives the URL. */
export interface Provider { id: string; name: string; base: string; needs_key: boolean; embeddings: boolean; key_set: boolean }

export const CATEGORIES = ['spelling', 'grammar', 'word_choice', 'punctuation', 'style']
export const label = (c: string) => c.replace('_', ' ')
export const day = (ts: number) => new Date(ts * 1000).toLocaleDateString(undefined, { day: 'numeric', month: 'short' })
