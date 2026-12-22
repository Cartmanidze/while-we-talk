export type ProviderId = 'chatgpt' | 'antigravity' | 'claude';
export type AudioSource = 'microphone' | 'system';
export type HistorySource = AudioSource | 'assistant' | 'user' | 'screenshot';
/** The language a room is spoken in: Whisper decodes its speech in it. */
export type SpeechLanguage = 'ru' | 'en' | 'ru+en';
/** How translation goes in the open room. */
export interface TranslationState {
  /** A request is on its way. */
  working: boolean;
  /** Why live translation stopped, until «Продолжить» or «Перевести». */
  stopped: string | null;
  /** Phrases that only «Перевести» will translate. */
  missed: number;
  /** «Перевести» is working through them. */
  missedRunning: boolean;
}

export interface ModelOption { id: string; name: string; contextWindow?: number | null }
export interface AudioDevice { id: string; name: string }
/** What Claude Code said about Extra usage, the paid use of Claude beyond the subscription. */
export type ExtraUsage = 'unknown' | 'off' | 'on';
export interface ProviderState {
  connected: boolean;
  loading: boolean;
  models: ModelOption[];
  selectedModel: string | null;
  status: string;
  budgetConfirmed: boolean;
  authPending: boolean;
  catalogSource: string | null;
  /** Only Claude Code reports it; missing means not known. */
  extraUsage?: ExtraUsage;
}
export interface Settings {
  micEnabled: boolean;
  systemEnabled: boolean;
  micDeviceId: string | null;
  systemDeviceId: string | null;
  provider: ProviderId;
  chatgptModel?: string | null;
  antigravityModel?: string | null;
  claudeModel?: string | null;
  /** The model that translates in each service; empty means its model for answers. */
  chatgptTranslationModel?: string | null;
  antigravityTranslationModel?: string | null;
  claudeTranslationModel?: string | null;
  antigravityPath: string;
  claudePath?: string;
  pythonPath?: string;
  cudaLibPath?: string;
  /** "auto", a Whisper model name or a folder with a model. */
  whisperModel?: string;
  /** Names and terms the recogniser should expect. */
  whisperHint?: string;
  hideFromCapture: boolean;
  windowOpacity: number;
}
export interface TranscriptEntry {
  id: string;
  source: HistorySource;
  text: string;
  at: string;
  /** The picture of a screenshot, by its name in the room. */
  image?: string;
  /** The language a phrase of speech was decoded in. */
  language?: 'ru' | 'en';
  /** The phrase in the other language. */
  translation?: string;
  /** The phrase waits for a translation. */
  awaitingTranslation?: boolean;
}
export interface RoomInfo {
  id: string;
  title: string;
  pinned: boolean;
  createdAt: string;
  updatedAt: string;
  entryCount: number;
  summary: string;
  summaryStale: boolean;
}
export interface RoomSearchHit { room: RoomInfo; snippet: string; entryId: string | null }
export interface RoomTrashInfo { id: string; title: string; deletedAt: string; entryCount: number | null }
export interface RoomRecoveryInfo {
  id: string;
  primaryError: string | null;
  backup: RoomInfo | null;
  backupError: string | null;
  available: boolean;
}
/** What the user tells a model about a room (its goal, what to know, how to answer) and the terms speech recognition should expect in it. */
export interface RoomPrep { goal: string; context: string; answerStyle: string; terms: string }
export interface AppState {
  menuRequestId: number;
  hotkeyError: string | null;
  windowAppearanceApplied: boolean;
  platform?: string;
  /** While listening: the device each source listens to, or what it is waiting for. */
  microphoneStatus?: string | null;
  systemOutputStatus?: string | null;
  rooms: RoomInfo[];
  trashRooms: RoomTrashInfo[];
  deletionNotice: string | null;
  activeRoomId: string | null;
  focusEntryId: string | null;
  roomRecoveries: RoomRecoveryInfo[];
  recoveryNotice: string | null;
  roomTitle: string;
  roomSummary: string;
  summaryStale: boolean;
  summaryBusy: boolean;
  roomLanguage: SpeechLanguage;
  roomTranslate: boolean;
  translation: TranslationState;
  /** The saved preparation of the open room; empty without a room. */
  roomPrep: RoomPrep;
  historyTotal: number;
  historyLimit: number;
  contextStatus: string;
  /** What the footer says about background compression: it runs, or why it stopped. null: nothing to say. */
  compaction: string | null;
  listening: boolean;
  /** What troubles listening now, shown instead of «Слушаю». `trouble`: in the colour of errors. */
  listeningNotice: { text: string; trouble: boolean } | null;
  audioReady: boolean;
  audioStatus: string;
  busy: boolean;
  providers: Record<ProviderId, ProviderState>;
  settings: Settings;
  devices: {
    microphones: AudioDevice[];
    system: AudioDevice[];
    /** The devices the automatic choice uses right now. */
    defaultMicrophoneId: string | null;
    defaultSystemId: string | null;
    /** Name of the Bluetooth headset microphone that the automatic choice passes over. */
    skippedMicrophone?: string | null;
  };
  levels: { microphone: number | null; system: number | null };
  transcript: TranscriptEntry[];
  answer: {
    text: string;
    model: string | null;
    streaming: boolean;
    firstTokenMs: number | null;
    totalMs: number | null;
  };
  error: string | null;
}

export type RunCommand = (command: string, args?: Record<string, unknown>) => Promise<boolean>;

const emptyProvider = (): ProviderState => ({ connected: false, loading: false, models: [], selectedModel: null, status: 'Не подключено', budgetConfirmed: false, authPending: false, catalogSource: null });
export const emptyState: AppState = {
  menuRequestId: 0, hotkeyError: null,
  windowAppearanceApplied: false,
  rooms: [], trashRooms: [], deletionNotice: null, activeRoomId: null, focusEntryId: null, roomRecoveries: [], recoveryNotice: null,
  roomTitle: '', roomSummary: '', summaryStale: false,
  roomLanguage: 'ru', roomTranslate: false, translation: { working: false, stopped: null, missed: 0, missedRunning: false },
  roomPrep: { goal: '', context: '', answerStyle: '', terms: '' },
  summaryBusy: false, historyTotal: 0, historyLimit: 200, contextStatus: '', compaction: null,
  listening: false, listeningNotice: null, audioReady: false, audioStatus: 'Готовлю распознавание речи…', busy: false,
  providers: { chatgpt: emptyProvider(), antigravity: emptyProvider(), claude: emptyProvider() },
  settings: { micEnabled: true, systemEnabled: true, micDeviceId: null, systemDeviceId: null, provider: 'chatgpt', antigravityPath: '', hideFromCapture: true, windowOpacity: 100 },
  devices: { microphones: [], system: [], defaultMicrophoneId: null, defaultSystemId: null },
  levels: { microphone: null, system: null },
  transcript: [], answer: { text: '', model: null, streaming: false, firstTokenMs: null, totalMs: null }, error: null,
};
