/// <reference types="vite/client" />

interface Window {
  lumatile: {
    platform: string
    invoke<T>(method: string, params?: Record<string, unknown>): Promise<T>
    onEvent(callback: (name: string, payload: unknown) => void): Promise<() => void> | (() => void)
    onFileDrop?(callback: (payload: import('@tauri-apps/api/webview').DragDropEvent) => void): Promise<() => void>
    selectDirectory(defaultPath?: string): Promise<string | null>
    selectFile(options?: string | { title?: string; defaultPath?: string; filterName?: string; extensions?: string[] }): Promise<string | null>
    saveTextFile(options: { defaultName?: string; title?: string; contents: string }): Promise<string | null>
    saveDiagnosticSnapshot(id: string): Promise<'saved' | 'cancelled' | 'expired'>
    openPath(target: string): Promise<string>
    showItem(target: string): Promise<void>
    copyText?(value: string): Promise<void>
    openExternal(url: string): Promise<void>
    checkUpdate(): Promise<import('./types').UpdateInfo | null>
    openDownloadPage(): Promise<void>
    sendStatsBeacon(): Promise<boolean>
    fetchAnnouncement(): Promise<import('./types').Announcement | null>
    fetchRemoteConfig(force?: boolean, cacheOnly?: boolean): Promise<{ value: unknown; failed: boolean }>
    submitFeedback(payload: { type: 'bug' | 'suggestion'; content: string; contact: string }): Promise<{ id: string }>
    windowAction(action: 'minimize' | 'maximize' | 'close' | 'drag'): void
    syncTheme?(theme: 'light' | 'dark' | 'system'): void
    saveUiState?(): void | Promise<void>
  }
}
