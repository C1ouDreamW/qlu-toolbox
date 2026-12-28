import { ref } from 'vue'
import { systemUi } from './systemUi'

export type ThemeMode = 'light' | 'dark' | 'system'
export type ResolvedTheme = 'light' | 'dark'

export const THEME_STORAGE_KEY = 'lumatile:theme'
export const LIGHT_THEME_COLOR = '#f3f6fb'
export const DARK_THEME_COLOR = '#0f1420'

export const themeMode = ref<ThemeMode>('system')
export const resolvedTheme = ref<ResolvedTheme>('light')

let mediaQuery: MediaQueryList | null = null
let mediaListener: (() => void) | null = null

export function normalizeThemeMode(raw: unknown): ThemeMode {
  return raw === 'light' || raw === 'dark' || raw === 'system' ? raw : 'system'
}

export function resolveTheme(mode: ThemeMode, systemPrefersDark: boolean): ResolvedTheme {
  if (mode === 'dark') return 'dark'
  if (mode === 'light') return 'light'
  return systemPrefersDark ? 'dark' : 'light'
}

export function readStoredThemeMode(): ThemeMode {
  try {
    if (typeof window === 'undefined' || !window.localStorage) return 'system'
    return normalizeThemeMode(window.localStorage.getItem(THEME_STORAGE_KEY))
  } catch {
    return 'system'
  }
}

export function writeStoredThemeMode(mode: ThemeMode): void {
  try {
    if (typeof window === 'undefined' || !window.localStorage) return
    window.localStorage.setItem(THEME_STORAGE_KEY, mode)
  } catch {
    // 忽略无痕模式或存储受限异常，内存态仍生效。
  }
}

function getSystemPrefersDark(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false
  return window.matchMedia('(prefers-color-scheme: dark)').matches
}

function applyResolvedTheme(next: ResolvedTheme): void {
  resolvedTheme.value = next
  if (typeof document !== 'undefined') {
    if (document.documentElement) {
      document.documentElement.dataset.theme = next
    }
    const meta = document.querySelector?.('meta[name="theme-color"]')
    if (meta) {
      meta.setAttribute('content', next === 'dark' ? DARK_THEME_COLOR : LIGHT_THEME_COLOR)
    }
  }
  void systemUi.setSystemBarAppearance(next === 'dark', themeMode.value === 'system')
}

function bindSystemListener(): void {
  if (mediaListener || typeof window === 'undefined' || typeof window.matchMedia !== 'function') return
  mediaQuery = window.matchMedia('(prefers-color-scheme: dark)')
  mediaListener = () => {
    if (themeMode.value === 'system') {
      applyResolvedTheme(resolveTheme('system', mediaQuery ? mediaQuery.matches : getSystemPrefersDark()))
    }
  }
  if (typeof mediaQuery.addEventListener === 'function') {
    mediaQuery.addEventListener('change', mediaListener)
  } else if (typeof mediaQuery.addListener === 'function') {
    mediaQuery.addListener(mediaListener)
  }
}

export function initTheme(): ResolvedTheme {
  const mode = readStoredThemeMode()
  themeMode.value = mode
  const resolved = resolveTheme(mode, getSystemPrefersDark())
  applyResolvedTheme(resolved)
  bindSystemListener()
  return resolved
}

export function setThemeMode(mode: ThemeMode): ResolvedTheme {
  const normalized = normalizeThemeMode(mode)
  themeMode.value = normalized
  writeStoredThemeMode(normalized)
  const resolved = resolveTheme(normalized, getSystemPrefersDark())
  applyResolvedTheme(resolved)
  return resolved
}
