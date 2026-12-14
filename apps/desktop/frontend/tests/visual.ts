// Development-only visual fixture. Vite does not include this entry in production.
// Supplies catalog/settings and explicitly injected results for UI regression checks.
// This never exercises native execution; native commands have separate Rust tests.
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { mount } from 'svelte';
import { emit } from '@tauri-apps/api/event';
import App from '../src/App.svelte';
import catalog from '../../../../catalog/tools.json';
import '../src/app.css';

const fixture = {
  commands: [] as Array<{ command: string; args: unknown }>,
  result: null as unknown,
  imagePreview: null as unknown,
  files: [] as unknown[],
  providers: [] as unknown[],
  // 'running' keeps a started job going, for the running-job checks.
  jobStatus: 'succeeded' as 'succeeded' | 'running',
  jobs: [] as unknown[],
  /** How many times the page sent the Island's input region (BR-2 fitting). */
  regions: 0,
  emit,
};

// Painted stand-ins for FFmpeg stills so the video editors can be checked visually.
function fixtureFrame(index: number, height: number): string {
  const canvas = document.createElement('canvas');
  canvas.width = Math.round(height * 16 / 9);
  canvas.height = height;
  const context = canvas.getContext('2d')!;
  const gradient = context.createLinearGradient(0, 0, canvas.width, canvas.height);
  gradient.addColorStop(0, `hsl(${200 + index * 14} 45% 32%)`);
  gradient.addColorStop(1, `hsl(${250 + index * 14} 40% 18%)`);
  context.fillStyle = gradient;
  context.fillRect(0, 0, canvas.width, canvas.height);
  context.fillStyle = 'rgba(255,255,255,.18)';
  context.beginPath();
  context.arc(canvas.width * (0.3 + index * 0.04), canvas.height * 0.55, height * 0.22, 0, Math.PI * 2);
  context.fill();
  return canvas.toDataURL('image/jpeg', 0.7);
}

// A spoken-word-like envelope: phrases separated by short pauses.
function audioPreviewFixture(columns: number, silence: boolean) {
  const duration = 212.4;
  const peaks = Array.from({ length: columns }, (_, index) => {
    const pause = index % 37 > 31 || index < 3 || index > columns - 6;
    return pause ? 0.002 : 0.25 + 0.6 * Math.abs(Math.sin(index * 0.7) * Math.cos(index * 0.13));
  });
  const silences: Array<[number, number]> = [];
  if (silence) {
    silences.push([0, 2.6]);
    for (let column = 32; column < columns; column += 37) silences.push([(column / columns) * duration, ((column + 5) / columns) * duration]);
    silences.push([duration - 4.4, duration]);
  }
  return {
    durationSeconds: duration, codec: 'mp3', sampleRate: 44100, channels: 2, channelLayout: 'stereo', bitRate: 192000,
    sourceBytes: 5_100_000, container: 'mp3', tracks: 1, lossless: false, copyable: true, language: null,
    tags: { title: 'Episode 12 — Night Shift', artist: 'Arcade Radio', album: 'Season Two', date: '2024', genre: 'Podcast' },
    cover: fixtureFrame(5, 120), peaks, silences: silence ? silences : null,
  };
}

function videoPreviewFixture(thumbnails: number, frameAt: number | null) {
  const duration = 84.5;
  return {
    durationSeconds: duration, width: 1920, height: 1080, frameRate: 29.97, videoCodec: 'h264', sourceBytes: 48_200_000,
    audio: [
      { index: 0, kind: 'audio', codec: 'aac', language: 'eng', title: 'Stereo', detail: 'AAC · stereo · 48 kHz', bitmap: false },
      { index: 1, kind: 'audio', codec: 'ac3', language: 'jpn', title: null, detail: 'AC-3 · 5.1 · 48 kHz', bitmap: false },
    ],
    subtitles: [
      { index: 0, kind: 'subtitle', codec: 'subrip', language: 'eng', title: null, detail: 'SubRip text', bitmap: false },
      { index: 1, kind: 'subtitle', codec: 'hdmv_pgs_subtitle', language: 'eng', title: 'Signs', detail: 'PGS image', bitmap: true },
    ],
    thumbnails: Array.from({ length: thumbnails }, (_, index) => ({ timeSeconds: duration * (index + 0.5) / thumbnails, dataUrl: fixtureFrame(index, 72) })),
    frame: frameAt === null ? null : { timeSeconds: frameAt < 0 ? duration / 2 : frameAt, dataUrl: fixtureFrame(3, 540) },
  };
}

Object.assign(window, { __arcadeFixture: fixture });
mockWindows('island');
mockIPC((command, args) => {
  if (!['set_island_input_region', 'plugin:event|listen'].includes(command)) fixture.commands.push({ command, args });
  switch (command) {
    case 'start_job': {
      if (!fixture.result) throw new Error('Inject a test result before running a visual fixture.');
      const toolId = (args?.request as { toolId: string }).toolId;
      if (fixture.jobStatus === 'running') return { id: 'visual-job', toolId, status: 'running', progress: 0.4, result: null };
      return { id: 'visual-job', toolId, status: 'succeeded', progress: 1, result: fixture.result };
    }
    case 'preview_tool': {
      // A live tool's result: the typed text in upper case, enough to see the page follow the input.
      const request = args?.request as { toolId: string; inputs: { value: string }[] };
      const value = request.inputs.map((input) => input.value).join('\n').toUpperCase() || '42';
      return { toolId: request.toolId, status: 'success', outputs: [{ kind: 'text', value, mime: 'text/plain' }], warnings: [], metadata: {} };
    }
    case 'media_info': return { title: 'A walk through the old town at night', uploader: 'Someone', durationSeconds: 754, heights: [2160, 1080, 720], approxBytes: 412_000_000, hasAudio: true };
    case 'copy_text': case 'copy_image_result': return;
    case 'image_result_preview': {
      if (!fixture.imagePreview) throw new Error('No image preview fixture supplied.');
      return fixture.imagePreview;
    }
    case 'select_files': return fixture.files;
    case 'audio_preview': return audioPreviewFixture(Number(args?.columns ?? 0), args?.silenceThresholdDb != null);
    case 'measure_audio_loudness': return { integrated: -23.4, truePeak: -4.1, range: 7.2, threshold: -33.6 };
    case 'video_preview': return videoPreviewFixture(Number(args?.thumbnails ?? 0), (args?.frameAt as number | null) ?? null);
    case 'estimate_video_output': return { estimatedBytes: 21_400_000, sourceBytes: 48_200_000, durationSeconds: 84.5, method: 'sample', sampledSeconds: 12, warnings: [] };
    case 'list_tools': return catalog.tools;
    case 'search_tools': {
      const query = String(args?.query ?? '').toLowerCase();
      return catalog.tools.filter((tool) => [tool.name, tool.description, ...tool.aliases].join(' ').toLowerCase().includes(query)).slice(0, 12);
    }
    // ?onboarding=1 shows the first-run welcome.
    case 'get_preference': return args?.key === 'theme' ? 'dark' : String(new URLSearchParams(location.search).get('onboarding') !== '1');
    case 'shortcut_status': return { backend: 'visual-fixture', state: 'registered', triggerDescription: 'Ctrl+Alt+Space', message: 'Visual fixture only' };
    case 'list_providers': return fixture.providers;
    case 'list_jobs': return fixture.jobs;
    // ?clipboard=<link> puts a copied video link on the clipboard; ?favorites=<id,id> stars tools.
    case 'detect_context': {
      const link = new URLSearchParams(location.search).get('clipboard');
      return link ? [{ toolId: 'arcade.web.downloader', reason: 'Download this video or audio', input: link }, { toolId: 'arcade.barcode.qr-generate', reason: 'Make a QR code for this link' }] : [];
    }
    case 'list_favorites': return (new URLSearchParams(location.search).get('favorites') ?? '').split(',').filter(Boolean);
    case 'get_history': case 'list_pipelines': case 'list_plugins': case 'frequent_tools': return [];
    case 'record_tool_pick': case 'clear_search_learning': return;
    case 'list_activity': return [
      { id: 2, kind: 'move', source: '/home/you/Downloads/invoice Scan 3.pdf', destination: '/home/you/Documents/Invoices/invoice Scan 3.pdf', createdAt: '2026-12-02 09:14:00', undone: false },
      { id: 1, kind: 'rename', source: '/home/you/Downloads/Scan 3.pdf', destination: '/home/you/Downloads/invoice Scan 3.pdf', createdAt: '2026-12-02 09:14:00', undone: true },
    ];
    case 'undo_activity': case 'clear_activity': return;
    case 'available_app_events': return [
      { app: 'arcade.lens', appName: 'Arcade Lens', event: 'text.captured', title: 'Lens captures text', gives: 'text/plain' },
      { app: 'arcade.shelf', appName: 'Arcade Shelf', event: 'item.added', title: 'A file is added to Shelf', gives: 'file/any' },
    ];
    case 'list_flows': return [{
      pipeline: { id: 'compress-big-pdfs', name: 'Compress big PDFs', version: 1, outputNodes: ['save'], nodes: [
        { id: 'big', toolId: 'flow.if', inputs: [{ kind: 'external', index: 0 }], options: { test: { field: 'size', op: 'greater', value: '5 MB' } } },
        { id: 'compress', toolId: 'arcade.pdf.compress', inputs: [{ kind: 'node', nodeId: 'big', outputIndex: 0 }], options: {} },
        { id: 'save', toolId: 'flow.save', inputs: [{ kind: 'node', nodeId: 'compress', outputIndex: 0 }], options: { folder: '/home/you/Documents/Small' } },
      ] },
      settings: { enabled: true, trigger: { kind: 'folder', path: '/home/you/Downloads', pattern: '*.pdf' }, layout: null, runs: [{ at: Math.floor(Date.now() / 1000) - 600, ok: true, message: 'Done: 1 file', trigger: 'folder' }] },
    }];
    case 'set_flow_settings': return args?.settings;
    case 'choose_flow_folder': return '/home/you/Pictures';
    case 'screen_capture_status': return { captureAvailable: false, recordingAvailable: false, message: 'Use the native app for capture.' };
    case 'screen_recording_status': return { recording: false };
    case 'paste_plain_status': case 'window_pin_status': return { available: false };
    case 'island_ready': void emit('arcade://island-shown', window.innerHeight); return;
    case 'set_island_input_region': fixture.regions += 1; return;
    case 'set_surface_mode': case 'set_preference': case 'set_favorite': case 'hide_island': case 'dashboard_ready': case 'open_dashboard': case 'open_tool_in_island': return;
    case 'overlap_state': return { lensCapture: false, lensActions: false, clipboardPick: false };
    case 'shortcut_owner': case 'save_folder': return null;
    case 'check_shortcut_conflict': return null;
    case 'start_shortcut_recording': return false;
    case 'stop_shortcut_recording': case 'release_shortcut_owner': return;
    case 'login_item': return { available: true, enabled: true, reason: null };
    case 'about_info': return { version: '0.4.0', channel: 'stable', updatesByTools: true, dataFolder: '/home/you/.local/share/arcade/box' };
    case 'clipboard_history_status': return { enabled: false, retentionDays: 7, itemCount: 0, pinnedCount: 0, sourceApplicationAvailable: false, excludedApplications: [], message: '' };
    case 'connected_apps': return {
      settings: { enabled: true, disabledPeers: [] }, registryPath: '', endpointState: 'Listening', lastError: null,
      apps: [
        { id: 'arcade.shelf', name: 'Arcade Shelf', state: 'Running', version: '0.4.0', enabled: true, pitch: 'Keep results on the shelf for later.', endpoint: '' },
        { id: 'arcade.lens', name: 'Arcade Lens', state: 'Installed', version: '0.4.0', enabled: true, pitch: 'Capture a screen area and run a tool on it.', endpoint: '' },
        { id: 'arcade.look', name: 'Arcade Look', state: 'Not installed', version: null, enabled: true, pitch: 'Preview a file, then open it in a Box tool.', endpoint: '' },
      ],
    };
    case 'open_island': return;
    case 'plugin:event|listen': return 1;
    case 'plugin:event|unlisten': return;
    case 'plugin:window|is_focused': return true;
    default: throw new Error(`Native integration required: ${command}`);
  }
}, { shouldMockEvents: true });
// ?surface=dashboard renders the dashboard window's page, as dashboard.html does.
if (new URLSearchParams(location.search).get('surface') === 'dashboard') document.documentElement.dataset.surface = 'dashboard';
mount(App, { target: document.getElementById('app')! });
