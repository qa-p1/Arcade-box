import { invoke } from '@tauri-apps/api/core';
import { emit, listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { AudioPreview, ClipboardHistoryItem, ClipboardHistoryStatus, ContextSuggestion, HistoryEntry, ImageResultPreview, JobSnapshot, LoudnessReport, MediaInfo, PastePlainStatus, Pipeline, PinWindowStatus, PluginPermissionGrant, PluginPreview, PluginSummary, ProviderInfo, ProcessInfo, SampledScreenPixel, ScreenCaptureStatus, ScreenImagePreview, ScreenRecordingSnapshot, SelectedDirectory, SelectedFile, ShortcutStatus, SystemWindowPinStatus, ToolInput, ToolRequest, ToolResult, ToolSummary, ToolOutput, VideoEstimate, VideoPreview } from './contracts';
import type { FlowEntry, FlowSettings } from './flow-model';

function isDesktopRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

function requireDesktopRuntime(): void {
  if (!isDesktopRuntime()) {
    throw new Error('Open Arcade Box as a desktop app to connect to its local tool runtime.');
  }
}

export async function copyText(text: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('copy_text', { text });
}

export async function imageResultPreview(token: string): Promise<ImageResultPreview> {
  requireDesktopRuntime();
  return invoke<ImageResultPreview>('image_result_preview', { token });
}

/** Thumbnails across a granted video, plus one larger frame when `frameAt` is set. */
export async function videoPreview(token: string, thumbnails: number, frameAt?: number): Promise<VideoPreview> {
  requireDesktopRuntime();
  return invoke<VideoPreview>('video_preview', { token, thumbnails, frameAt: frameAt ?? null });
}

/** Predict the compressed size using the same options the tool will run with. */
export async function audioPreview(token: string, columns: number, silence?: { thresholdDb: number; minimumSeconds: number }): Promise<AudioPreview> {
  requireDesktopRuntime();
  return invoke<AudioPreview>('audio_preview', {
    token,
    columns,
    silenceThresholdDb: silence?.thresholdDb ?? null,
    silenceMinimumSeconds: silence?.minimumSeconds ?? null,
  });
}

export async function measureAudioLoudness(token: string): Promise<LoudnessReport> {
  requireDesktopRuntime();
  return invoke<LoudnessReport>('measure_audio_loudness', { token });
}

export async function estimateVideoOutput(token: string, options: Record<string, unknown>): Promise<VideoEstimate> {
  requireDesktopRuntime();
  return invoke<VideoEstimate>('estimate_video_output', { token, options });
}

export async function copyImageResult(token: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('copy_image_result', { token });
}

export async function listTools(): Promise<ToolSummary[]> {
  requireDesktopRuntime();
  return invoke<ToolSummary[]>('list_tools');
}

/** `recheck` also re-probes every optional provider for other Arcade apps (slow; Engines page only). */
export async function listProviders(recheck = false): Promise<ProviderInfo[]> {
  requireDesktopRuntime();
  return invoke<ProviderInfo[]>('list_providers', { recheck });
}

export async function tesseractDownloadSize(): Promise<number | null> {
  requireDesktopRuntime();
  return invoke<number | null>('tesseract_download_size');
}

export async function downloadTesseract(): Promise<string> {
  requireDesktopRuntime();
  return invoke<string>('download_tesseract');
}

export async function getHistory(): Promise<HistoryEntry[]> {
  requireDesktopRuntime();
  return invoke<HistoryEntry[]>('get_history');
}

export async function listFavorites(): Promise<string[]> {
  requireDesktopRuntime();
  return invoke<string[]>('list_favorites');
}

export async function setFavorite(toolId: string, favorite: boolean): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('set_favorite', { toolId, favorite });
}

export async function setAlias(alias: string, toolId: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('set_alias', { alias, toolId });
}

/** The tools that have a custom alias. */
export async function aliasedTools(): Promise<string[]> {
  if (!isDesktopRuntime()) return [];
  return invoke<string[]>('aliased_tools');
}

export async function startJob(request: ToolRequest): Promise<JobSnapshot> {
  requireDesktopRuntime();
  return invoke<JobSnapshot>('start_job', { request });
}

/** A live tool's result as you type: no job, and a history entry only when `record` is set. */
export async function previewTool(request: ToolRequest, record: boolean): Promise<ToolResult> {
  requireDesktopRuntime();
  return invoke<ToolResult>('preview_tool', { request, record });
}

/** What a media link holds (title, length, qualities, thumbnail), before anything downloads. */
export async function mediaInfo(url: string): Promise<MediaInfo> {
  requireDesktopRuntime();
  return invoke<MediaInfo>('media_info', { url });
}

/** One change Arcade Box made to a file (arcade-core `storage::ActivityEntry`). */
export interface ActivityEntry {
  id: number;
  kind: 'move' | 'rename';
  source: string;
  destination: string;
  createdAt: string;
  undone: boolean;
}

export async function listActivity(): Promise<ActivityEntry[]> {
  if (!isDesktopRuntime()) return [];
  return invoke<ActivityEntry[]>('list_activity');
}

export async function undoActivity(id: number): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('undo_activity', { id });
}

export async function clearActivity(): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('clear_activity');
}

/** Drags a file Box made out of the window, to drop into a folder or another app. */
export async function dragArtifact(token: string): Promise<void> {
  if (!isDesktopRuntime()) return;
  await invoke<void>('drag_artifact', { token });
}

/** Lets a result be dragged out of Box (a native drag of the file behind `token`). */
export function draggableArtifact(node: HTMLElement, token: string) {
  let current = token;
  const start = (event: DragEvent) => { event.preventDefault(); void dragArtifact(current).catch(() => {}); };
  node.draggable = true;
  node.title ||= 'Drag to a folder or another app';
  node.addEventListener('dragstart', start);
  return {
    update(next: string) { current = next; },
    destroy() { node.removeEventListener('dragstart', start); },
  };
}

/** Something another Arcade app announces, which a flow can start on. */
export interface AppEventChoice { app: string; appName: string; event: string; title: string; gives?: string }

export async function availableAppEvents(): Promise<AppEventChoice[]> {
  if (!isDesktopRuntime()) return [];
  return invoke<AppEventChoice[]>('available_app_events');
}

export async function cancelJob(jobId: string): Promise<JobSnapshot> {
  requireDesktopRuntime();
  return invoke<JobSnapshot>('cancel_job', { jobId });
}

export async function listJobs(): Promise<JobSnapshot[]> {
  requireDesktopRuntime();
  return invoke<JobSnapshot[]>('list_jobs');
}

export async function watchJobUpdates(handler: (job: JobSnapshot) => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return listen<JobSnapshot>('arcade://job-update', ({ payload }) => handler(payload));
}

export type PreferenceKey = 'onboarding_complete' | 'theme' | 'dashboard_page' | 'show_all_tools' | 'whats_new_seen' | 'system_material' | 'sound_enabled' | 'sound_volume' | 'sound_frequent';

export async function getPreference(key: PreferenceKey): Promise<string | null> {
  requireDesktopRuntime();
  return invoke<string | null>('get_preference', { key });
}

export async function setPreference(key: PreferenceKey, value: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('set_preference', { key, value });
}

export async function shortcutStatus(): Promise<ShortcutStatus> {
  requireDesktopRuntime();
  return invoke<ShortcutStatus>('shortcut_status');
}

export async function setShortcut(trigger: string): Promise<ShortcutStatus> {
  requireDesktopRuntime();
  return invoke<ShortcutStatus>('set_shortcut', { trigger });
}

/** The one conflict the recorder shows (Link 1.4): another Arcade app's key, a system shortcut, or a held chord. */
export type ShortcutConflictInfo = {
  kind: 'arcade' | 'system' | 'held';
  message: string;
  canOverwrite: boolean;
  overwriteLabel: string;
  ownerApp: string | null;
  ownerShortcut: string | null;
};

export async function checkShortcutConflict(accelerator: string): Promise<ShortcutConflictInfo | null> {
  if (!isDesktopRuntime()) return null;
  return invoke<ShortcutConflictInfo | null>('check_shortcut_conflict', { accelerator });
}

/** "Take it from <App>": the running peer clears its binding, or this rejects with why it didn't. */
export async function releaseShortcutOwner(appId: string, shortcutId: string): Promise<void> {
  requireDesktopRuntime();
  await invoke('release_shortcut_owner', { appId, shortcutId });
}

export type ShortcutRecordEvent = { kind: 'held' | 'chord' | 'invalid' | 'cancel' | 'clear'; value: string | null };

/** Windows: Link's hook records the next chord (Win combinations, Print). False elsewhere: read key events. */
export async function startShortcutRecording(
  onEvent: (event: ShortcutRecordEvent) => void,
): Promise<{ hooked: boolean; stop: () => void }> {
  if (!isDesktopRuntime()) return { hooked: false, stop: () => {} };
  const unlisten = await listen<ShortcutRecordEvent>('arcade://shortcut-record', ({ payload }) => onEvent(payload));
  const hooked = await invoke<boolean>('start_shortcut_recording').catch(() => false);
  if (!hooked) {
    unlisten();
    return { hooked: false, stop: () => {} };
  }
  return {
    hooked: true,
    stop: () => {
      unlisten();
      void invoke('stop_shortcut_recording').catch(() => undefined);
    },
  };
}

export async function watchShortcutStatus(handler: (status: ShortcutStatus) => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return listen<ShortcutStatus>('arcade://shortcut-status', ({ payload }) => handler(payload));
}

export async function searchTools(query: string): Promise<ToolSummary[]> {
  requireDesktopRuntime();
  return invoke<ToolSummary[]>('search_tools', { query });
}

/** You opened `toolId` from the search results for `query`; search ranks it higher for those words next time. */
export async function recordToolPick(query: string, toolId: string): Promise<void> {
  if (!isDesktopRuntime()) return;
  await invoke<void>('record_tool_pick', { query, toolId });
}

/** The tools used most, most frecent (often and lately) first. */
export async function frequentTools(): Promise<string[]> {
  if (!isDesktopRuntime()) return [];
  return invoke<string[]>('frequent_tools');
}

/** Forget what search learned from picks and runs. Favorites, history and aliases stay. */
export async function clearSearchLearning(): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('clear_search_learning');
}

export async function runContextAction(toolId: string): Promise<ToolResult> {
  requireDesktopRuntime();
  return invoke<ToolResult>('run_context_action', { toolId });
}

export async function selectFiles(): Promise<SelectedFile[]> {
  requireDesktopRuntime();
  return invoke<SelectedFile[]>('select_files');
}

export async function selectInputFolder(): Promise<SelectedDirectory | null> {
  requireDesktopRuntime();
  return invoke<SelectedDirectory | null>('select_input_folder');
}

export async function revokeInputFolder(token: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('revoke_input_folder', { token });
}

export async function screenCaptureStatus(): Promise<ScreenCaptureStatus> {
  requireDesktopRuntime();
  return invoke<ScreenCaptureStatus>('screen_capture_status');
}

export async function runScreenTool(requestId: string, toolId: string): Promise<ToolResult | null> {
  requireDesktopRuntime();
  return invoke<ToolResult | null>('run_screen_tool', { requestId, toolId });
}

export async function screenImagePreview(token: string, maxEdge = 512): Promise<ScreenImagePreview> {
  requireDesktopRuntime();
  return invoke<ScreenImagePreview>('screen_image_preview', { token, maxEdge });
}

export async function sampleScreenImagePixel(token: string, x: number, y: number): Promise<SampledScreenPixel> {
  requireDesktopRuntime();
  return invoke<SampledScreenPixel>('sample_screen_image_pixel', { token, x, y });
}

export async function measureScreenArea(token: string, start: [number, number], end: [number, number]): Promise<ToolResult> {
  requireDesktopRuntime();
  return invoke<ToolResult>('measure_screen_area', { token, start, end });
}

export async function pinScreenCapture(token: string): Promise<PinWindowStatus> {
  requireDesktopRuntime();
  return invoke<PinWindowStatus>('pin_screen_capture', { token });
}

export async function clipboardHistoryStatus(): Promise<ClipboardHistoryStatus> {
  requireDesktopRuntime();
  return invoke<ClipboardHistoryStatus>('clipboard_history_status');
}

export async function listClipboardHistory(query = ''): Promise<ClipboardHistoryItem[]> {
  requireDesktopRuntime();
  return invoke<ClipboardHistoryItem[]>('list_clipboard_history', { query });
}

export async function setClipboardHistoryEnabled(enabled: boolean): Promise<ClipboardHistoryStatus> {
  requireDesktopRuntime();
  return invoke<ClipboardHistoryStatus>('set_clipboard_history_enabled', { enabled });
}

export async function setClipboardHistoryRetention(days: number): Promise<ClipboardHistoryStatus> {
  requireDesktopRuntime();
  return invoke<ClipboardHistoryStatus>('set_clipboard_history_retention', { days });
}

export async function setClipboardHistoryExclusions(applications: string[]): Promise<ClipboardHistoryStatus> {
  requireDesktopRuntime();
  return invoke<ClipboardHistoryStatus>('set_clipboard_history_exclusions', { applications });
}

export async function pinClipboardHistoryItem(id: string, pinned: boolean): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('pin_clipboard_history_item', { id, pinned });
}

export async function deleteClipboardHistoryItem(id: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('delete_clipboard_history_item', { id });
}

export async function clearClipboardHistory(): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('clear_clipboard_history');
}

export async function copyClipboardHistoryItem(id: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('copy_clipboard_history_item', { id });
}

export async function pastePlainStatus(): Promise<PastePlainStatus> {
  requireDesktopRuntime();
  return invoke<PastePlainStatus>('paste_plain_status');
}

export async function pastePlainText(): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('paste_plain_text');
}

export async function terminateProcess(process: ProcessInfo): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('terminate_process', {
    pid: process.pid,
    processName: process.name,
    executable: process.executable,
    startTime: process.startTime,
  });
}

export async function windowPinStatus(): Promise<SystemWindowPinStatus> {
  requireDesktopRuntime();
  return invoke<SystemWindowPinStatus>('window_pin_status');
}

export async function setWindowPin(pinned: boolean): Promise<SystemWindowPinStatus> {
  requireDesktopRuntime();
  return invoke<SystemWindowPinStatus>('set_window_pin', { pinned });
}

export async function screenRecordingStatus(): Promise<ScreenRecordingSnapshot> {
  requireDesktopRuntime();
  return invoke<ScreenRecordingSnapshot>('screen_recording_status');
}

export async function startScreenRecording(): Promise<ScreenRecordingSnapshot | null> {
  requireDesktopRuntime();
  return invoke<ScreenRecordingSnapshot | null>('start_screen_recording');
}

export async function stopScreenRecording(): Promise<ToolResult> {
  requireDesktopRuntime();
  return invoke<ToolResult>('stop_screen_recording');
}

export async function cancelScreenRecording(): Promise<ScreenRecordingSnapshot> {
  requireDesktopRuntime();
  return invoke<ScreenRecordingSnapshot>('cancel_screen_recording');
}

export async function chooseOutputDirectory(): Promise<SelectedDirectory | null> {
  requireDesktopRuntime();
  return invoke<SelectedDirectory | null>('choose_output_directory');
}

export async function revokeOutputDirectory(token: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('revoke_output_directory', { token });
}

export async function revealArtifact(token: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('reveal_artifact', { token });
}

export async function openArtifact(token: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('open_artifact', { token });
}

export async function openReviewedUrl(url: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('open_reviewed_url', { url });
}

export async function detectContext(): Promise<ContextSuggestion[]> {
  requireDesktopRuntime();
  return invoke<ContextSuggestion[]>('detect_context');
}

export async function listPipelines(): Promise<Pipeline[]> {
  requireDesktopRuntime();
  return invoke<Pipeline[]>('list_pipelines');
}

export async function choosePluginPackage(): Promise<string | null> {
  requireDesktopRuntime();
  return invoke<string | null>('choose_plugin_package');
}

export async function listPlugins(): Promise<PluginSummary[]> {
  requireDesktopRuntime();
  return invoke<PluginSummary[]>('list_plugins');
}

export async function previewPlugin(sourceDir: string): Promise<PluginPreview> {
  requireDesktopRuntime();
  return invoke<PluginPreview>('preview_plugin', { sourceDir });
}

export async function installPlugin(sourceDir: string, grants: PluginPermissionGrant[], acknowledgeEscalation: boolean): Promise<PluginSummary> {
  requireDesktopRuntime();
  return invoke<PluginSummary>('install_plugin', { sourceDir, grants, acknowledgeEscalation });
}

export async function uninstallPlugin(pluginId: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('uninstall_plugin', { pluginId });
}

export async function savePipeline(pipeline: Pipeline): Promise<Pipeline> {
  requireDesktopRuntime();
  return invoke<Pipeline>('save_pipeline', { pipeline });
}

export async function saveArtifactAs(token: string): Promise<SelectedFile | null> {
  requireDesktopRuntime();
  return invoke<SelectedFile | null>('save_artifact_as', { token });
}

export async function deletePipeline(id: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('delete_pipeline', { id });
}

export async function listFlows(): Promise<FlowEntry[]> {
  requireDesktopRuntime();
  return invoke<FlowEntry[]>('list_flows');
}

export async function setFlowSettings(id: string, settings: FlowSettings): Promise<FlowSettings> {
  requireDesktopRuntime();
  return invoke<FlowSettings>('set_flow_settings', { id, settings });
}

export async function chooseFlowFolder(): Promise<string | null> {
  requireDesktopRuntime();
  return invoke<string | null>('choose_flow_folder');
}

export async function chooseFlowFile(): Promise<string | null> {
  requireDesktopRuntime();
  return invoke<string | null>('choose_flow_file');
}

export async function watchFlowsChanged(handler: () => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return listen('arcade://flows-changed', handler);
}

export async function runPipeline(requestId: string, id: string, inputs: ToolInput[]): Promise<Record<string, ToolOutput[]>> {
  requireDesktopRuntime();
  return invoke<Record<string, ToolOutput[]>>('run_pipeline', { requestId, id, inputs });
}

export async function hideIsland(): Promise<void> {
  if (!isDesktopRuntime()) return;
  await invoke<void>('hide_island');
}

type SurfaceMode = 'compact' | 'search' | 'tool';

export async function setSurfaceMode(mode: SurfaceMode): Promise<void> {
  if (!isDesktopRuntime()) return;
  await invoke<void>('set_surface_mode', { mode });
}

export async function watchIslandFocus(handler: (focused: boolean) => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return getCurrentWindow().onFocusChanged(({ payload }) => handler(payload));
}

/** The Island was shown; `canvas` is its full canvas height (logical px), which on Hyprland the window may not have
 * yet (BR-2: the window is fitted to the card), so the page never reads it from the viewport. */
export async function watchIslandShown(handler: (canvas: number | null) => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return listen<unknown>('arcade://island-shown', ({ payload }) => {
    handler(typeof payload === 'number' && payload > 0 ? payload : null);
    // PERF-3: the second animation frame after the show is the first one painted with the shown page.
    requestAnimationFrame(() => requestAnimationFrame(() => void invoke('island_first_frame').catch(() => {})));
  });
}

/** Another Arcade app opened the Island with its input ("More in Arcade Box…"). */
export interface LinkOpenRequest {
  source: string;
  tool: string | null;
  files: SelectedFile[];
  text: string | null;
  options: Record<string, unknown>;
}

export async function watchLinkOpen(handler: (request: LinkOpenRequest) => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return listen<LinkOpenRequest>('arcade://link-open', ({ payload }) => handler(payload));
}

/** Display names of the Arcade apps, for "From Arcade Look" notes. */
export function arcadeAppName(id: string): string {
  return ({ 'arcade.box': 'Arcade Box', 'arcade.lens': 'Arcade Lens', 'arcade.look': 'Arcade Look', 'arcade.wheel': 'Arcade Wheel', 'arcade.clipboard': 'Arcade Clipboard', 'arcade.shelf': 'Arcade Shelf', 'arcade.find': 'Arcade Find', 'arcade.control': 'Arcade Control', 'arcade.tools': 'Arcade Tools' } as Record<string, string>)[id] ?? 'another Arcade app';
}

/** Which window this page runs in: the Island, or the dashboard (dashboard.html). */
export function currentSurface(): 'island' | 'dashboard' {
  return document.documentElement.dataset.surface === 'dashboard' ? 'dashboard' : 'island';
}

/** Opens or focuses the dashboard window, on `page` when one is given. */
export async function openDashboard(page?: string): Promise<void> {
  if (!isDesktopRuntime()) return;
  await invoke<void>('open_dashboard', { page: page ?? null });
}

/** The dashboard's tool cards and job results open in the Island. */
export async function openToolInIsland(tool: string, job?: string): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('open_tool_in_island', { tool, job: job ?? null });
}

/** The Tools page's "Open Island". */
export async function openIsland(): Promise<void> {
  if (isDesktopRuntime()) await invoke<void>('open_island');
}

export interface LoginItem { available: boolean; enabled: boolean; reason: string | null }

export async function loginItem(): Promise<LoginItem | null> {
  if (!isDesktopRuntime()) return null;
  return invoke<LoginItem>('login_item');
}

export async function setLoginItem(enabled: boolean): Promise<LoginItem> {
  requireDesktopRuntime();
  return invoke<LoginItem>('set_login_item', { enabled });
}

/** Where "Save…" starts; null when the desktop chooses. */
export async function saveFolder(): Promise<string | null> {
  if (!isDesktopRuntime()) return null;
  return invoke<string | null>('save_folder');
}

export async function chooseSaveFolder(reset = false): Promise<string | null> {
  requireDesktopRuntime();
  return invoke<string | null>('choose_save_folder', { reset });
}

export interface AboutInfo { version: string; channel: string; updatesByTools: boolean; dataFolder: string }

export async function aboutInfo(): Promise<AboutInfo | null> {
  if (!isDesktopRuntime()) return null;
  return invoke<AboutInfo>('about_info');
}

/** The shared diagnostics text (no inputs, document paths or keys). */
export async function diagnostics(): Promise<string> {
  requireDesktopRuntime();
  return invoke<string>('diagnostics');
}

export async function openTools(): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('open_tools');
}

export async function openLogs(): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('open_logs');
}

export async function openNotices(): Promise<void> {
  requireDesktopRuntime();
  await invoke<void>('open_notices');
}

export interface OpenToolRequest { tool: string; job: string | null }

export async function watchOpenTool(handler: (request: OpenToolRequest) => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return listen<OpenToolRequest>('arcade://open-tool', ({ payload }) => handler(payload));
}

/** The tray, `--settings`, `--pipelines` and Link ask the dashboard for a page. */
export async function watchDashboardPage(handler: (page: string) => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return listen<string>('arcade://dashboard-page', ({ payload }) => handler(payload));
}

export async function dashboardReady(): Promise<void> {
  if (isDesktopRuntime()) await invoke<void>('dashboard_ready');
}

/** Both windows follow a theme chosen in either of them. */
export async function announceTheme(theme: string): Promise<void> {
  if (isDesktopRuntime()) await emit('arcade://theme-changed', theme);
}

export async function watchTheme(handler: (theme: string) => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return listen<string>('arcade://theme-changed', ({ payload }) => handler(payload));
}

export interface LinkSettings { enabled: boolean; disabledPeers: string[] }
export interface ConnectedApp { id: string; name: string; state: string; version: string | null; enabled: boolean; pitch: string; endpoint: string }
export interface ConnectedAppsState { settings: LinkSettings; apps: ConnectedApp[]; registryPath: string; endpointState: string; lastError: string | null }
/** One thing another app can do with a result, from Link's offers. `key` is `<app>/<action>`; `forTool` takes the tool
 * itself (a preset can be chosen); `confirm` sends the result off this computer, so the user sees it first. */
export interface ResultLinkAction { key: string; app: string; title: string; enabled: boolean; reason: string | null; preview: string; forTool: boolean; confirm: boolean }

export async function connectedApps(): Promise<ConnectedAppsState | null> {
  if (!isDesktopRuntime()) return null;
  return invoke<ConnectedAppsState>('connected_apps');
}
export async function setLinkSettings(settings: LinkSettings): Promise<void> {
  requireDesktopRuntime();
  return invoke<void>('set_link_settings', { settings });
}
export async function getConnectedApp(id: string): Promise<void> {
  requireDesktopRuntime();
  return invoke<void>('get_connected_app', { id });
}
export async function resultLinkActions(outputs: ToolOutput[], toolId: string, preset: string | null): Promise<ResultLinkAction[]> {
  if (!isDesktopRuntime()) return [];
  return invoke<ResultLinkAction[]>('result_link_actions', { outputs, toolId, preset });
}
export async function invokeResultLinkAction(requestId: string, key: string, outputs: ToolOutput[], toolId: string, preset: string | null): Promise<{ message?: string }> {
  requireDesktopRuntime();
  return invoke<{ message?: string }>('invoke_result_link_action', { requestId, key, outputs, toolId, preset });
}
export async function cancelResultLinkAction(requestId: string): Promise<void> {
  if (isDesktopRuntime()) await invoke<void>('cancel_result_link_action', { requestId });
}
export async function watchLinkChanged(handler: () => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return listen('arcade://link-changed', handler);
}

// Register lifecycle listeners before acknowledging readiness, so an early
// shortcut cannot be lost while the WebView is still loading.
export async function islandReady(): Promise<void> {
  if (isDesktopRuntime()) await invoke<void>('island_ready');
}

export async function watchIslandHiding(handler: () => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return listen('arcade://island-hiding', handler);
}

export async function watchIslandHidden(handler: () => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  return listen('arcade://island-hidden', handler);
}

export async function setIslandInputRegion(x: number, y: number, width: number, height: number): Promise<void> {
  if (isDesktopRuntime()) await invoke<void>('set_island_input_region', { x, y, width, height });
}

export interface OverlapState { lensCapture: boolean; lensActions: boolean; clipboardPick: boolean; control: boolean }
export async function overlapState(): Promise<OverlapState> {
  if (!isDesktopRuntime()) return { lensCapture: false, lensActions: false, clipboardPick: false, control: false };
  return invoke<OverlapState>('overlap_state');
}
export async function shortcutOwner(accelerator: string): Promise<string | null> {
  if (!isDesktopRuntime()) return null;
  return invoke<string | null>('shortcut_owner', { accelerator });
}
export async function pickPeerClipboard(requestId: string): Promise<ToolResult> {
  requireDesktopRuntime();
  return invoke<ToolResult>('pick_peer_clipboard', { requestId });
}

export interface PipelineLinkAction {
  app: string; name: string; action: string; title: string; version: number;
  accepts: string[]; produces: string[]; effects: string[]; interactive: boolean;
}
export async function pipelineLinkActions(): Promise<PipelineLinkAction[]> {
  if (!isDesktopRuntime()) return [];
  return invoke<PipelineLinkAction[]>('pipeline_link_actions');
}

/** Files and folders dropped on this window, already granted by Box, and how many it couldn't take. */
export interface DroppedItems {
  files: SelectedFile[];
  folders: SelectedDirectory[];
  skipped: number;
}

/** Whether something is being dragged over this window, and what was dropped on it. */
export async function watchFileDrops(onOver: (over: boolean) => void, onDrop: (items: DroppedItems) => void): Promise<() => void> {
  if (!isDesktopRuntime()) return () => {};
  const over = await listen<boolean>('arcade://drag-over', ({ payload }) => onOver(Boolean(payload)));
  const dropped = await listen<DroppedItems>('arcade://files-dropped', ({ payload }) => onDrop(payload));
  return () => { over(); dropped(); };
}

/** Windows 11's Mica behind the Dashboard sidebar: whether it is offered, switched on, and on in this window. */
export interface SystemMaterial { supported: boolean; enabled: boolean; active: boolean }
export async function systemMaterial(): Promise<SystemMaterial> {
  if (!isDesktopRuntime()) return { supported: false, enabled: false, active: false };
  return invoke<SystemMaterial>('system_material');
}
