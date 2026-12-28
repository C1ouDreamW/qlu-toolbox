import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const setSystemBarAppearance = vi.fn(async (_dark: boolean, _followSystem?: boolean) => {})

vi.mock('./systemUi', () => ({
  systemUi: {
    getSystemBarInsets: vi.fn(async () => null),
    setSystemBarAppearance: (dark: boolean, followSystem?: boolean) => setSystemBarAppearance(dark, followSystem),
  },
}))

describe('theme helpers', () => {
  it('normalizes unknown values to system', async () => {
    const { normalizeThemeMode } = await import('./theme')
    expect(normalizeThemeMode('light')).toBe('light')
    expect(normalizeThemeMode('dark')).toBe('dark')
    expect(normalizeThemeMode('system')).toBe('system')
    expect(normalizeThemeMode('auto')).toBe('system')
    expect(normalizeThemeMode(null)).toBe('system')
    expect(normalizeThemeMode(undefined)).toBe('system')
  })

  it('resolves light, dark, and system themes accurately', async () => {
    const { resolveTheme } = await import('./theme')
    expect(resolveTheme('light', true)).toBe('light')
    expect(resolveTheme('light', false)).toBe('light')
    expect(resolveTheme('dark', true)).toBe('dark')
    expect(resolveTheme('dark', false)).toBe('dark')
    expect(resolveTheme('system', true)).toBe('dark')
    expect(resolveTheme('system', false)).toBe('light')
  })
})

describe('theme runtime and storage', () => {
  let storage: Map<string, string>
  let metaContent: string
  let datasetTheme: string
  let prefersDark: boolean
  let changeListeners: Array<() => void>

  beforeEach(() => {
    vi.resetModules()
    setSystemBarAppearance.mockClear()
    storage = new Map()
    metaContent = ''
    datasetTheme = ''
    prefersDark = false
    changeListeners = []

    const mediaQuery = {
      get matches() { return prefersDark },
      addEventListener: (_event: string, listener: () => void) => { changeListeners.push(listener) },
      removeEventListener: (_event: string, listener: () => void) => {
        changeListeners = changeListeners.filter(item => item !== listener)
      },
    }

    vi.stubGlobal('window', {
      localStorage: {
        getItem: (key: string) => storage.get(key) ?? null,
        setItem: (key: string, value: string) => { storage.set(key, value) },
      },
      matchMedia: () => mediaQuery,
    })

    vi.stubGlobal('document', {
      documentElement: {
        dataset: new Proxy({}, {
          get: (_target, prop) => prop === 'theme' ? datasetTheme : undefined,
          set: (_target, prop, value) => {
            if (prop === 'theme') datasetTheme = String(value)
            return true
          },
        }),
      },
      querySelector: (selector: string) => selector === 'meta[name="theme-color"]'
        ? { setAttribute: (_name: string, value: string) => { metaContent = value } }
        : null,
    })
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('initializes from system preference and reacts when following system', async () => {
    const { DARK_THEME_COLOR, LIGHT_THEME_COLOR, initTheme, resolvedTheme, setThemeMode, themeMode } = await import('./theme')
    prefersDark = true
    expect(initTheme()).toBe('dark')
    expect(themeMode.value).toBe('system')
    expect(resolvedTheme.value).toBe('dark')
    expect(datasetTheme).toBe('dark')
    expect(metaContent).toBe(DARK_THEME_COLOR)
    expect(setSystemBarAppearance).toHaveBeenLastCalledWith(true, true)

    prefersDark = false
    for (const listener of changeListeners) listener()
    expect(resolvedTheme.value).toBe('light')
    expect(datasetTheme).toBe('light')
    expect(metaContent).toBe(LIGHT_THEME_COLOR)
    expect(setSystemBarAppearance).toHaveBeenLastCalledWith(false, true)

    setThemeMode('dark')
    expect(storage.get('lumatile:theme')).toBe('dark')
    expect(datasetTheme).toBe('dark')
    expect(setSystemBarAppearance).toHaveBeenLastCalledWith(true, false)
    prefersDark = false
    for (const listener of changeListeners) listener()
    expect(datasetTheme).toBe('dark')
  })

  it('falls back safely when localStorage throws', async () => {
    vi.stubGlobal('window', {
      localStorage: {
        getItem: () => { throw new Error('blocked') },
        setItem: () => { throw new Error('blocked') },
      },
      matchMedia: () => ({ matches: false, addEventListener: () => {} }),
    })
    const { readStoredThemeMode, writeStoredThemeMode } = await import('./theme')
    expect(readStoredThemeMode()).toBe('system')
    expect(() => writeStoredThemeMode('dark')).not.toThrow()
  })
})
