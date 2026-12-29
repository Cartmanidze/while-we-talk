export type Subscription = 'chatgpt' | 'antigravity' | 'claude';
/** A service by a key, by the number of its connection. */
export type ApiCode = `api-${number}`;
export type ProviderId = Subscription | ApiCode;
/** `Format` in providers/api.rs. */
export type ApiFormat = 'openaiChat' | 'openaiResponses' | 'anthropic' | 'googleInteractions' | 'googleGenerate' | 'ollama' | 'cohere' | 'gigachat';
/** A connection by a key: `ConnectionView` in core.rs. The key itself never comes here. */
export interface ApiConnection {
  id: number;
  code: ApiCode;
  /** The number of the service in the table of the app. */
  service: string;
  /** What the person calls it. */
  name: string;
  format: ApiFormat;
  address: string;
  /** What the service needs besides the key: a folder, a region. */
  extra: string;
  model: string | null;
  translationModel: string | null;
  /** The memory of its models in tokens, by the person. */
  window: number | null;
  /** There is a key. A service at home may answer without one. */
  keyed: boolean;
  /** Who answers, how and where. */
  about: string;
  /** The service has a page about the keys and the spending. */
  page: boolean;
  /** The model is at home. */
  near: boolean;
}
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
  /** Why translation waits for its service. It goes on by itself once the service works. */
  waiting: string | null;
}

export interface ModelOption { id: string; name: string; contextWindow?: number | null }
export interface AudioDevice { id: string; name: string }
/** What Claude Code said about Extra usage, the paid use of Claude beyond the subscription. */
export type ExtraUsage = 'unknown' | 'off' | 'on';
/** The one state of a service. The app decides it, the window only names it. */
export type Phase = 'working' | 'checking' | 'unavailable' | 'limits' | 'extraUsage' | 'model' | 'auth' | 'signedOut' | 'missing' | 'unsuitable';
export interface ProviderState {
  connected: boolean;
  /** The connection is being changed: another program, another model. */
  loading: boolean;
  models: ModelOption[];
  selectedModel: string | null;
  phase: Phase;
  /** What is wrong with the service; empty when there is nothing to say. */
  status: string;
  budgetConfirmed: boolean;
  authPending: boolean;
  /** Only Claude Code reports it; missing means not known. */
  extraUsage?: ExtraUsage;
  /** Claude: a request was already paid for beyond the subscription, though Claude Code calls the paid use off. */
  overageSeen?: boolean;
  /** ChatGPT: the app is registered at OpenAI, for the account that signed in first. */
  registered?: boolean;
  /** ChatGPT: the name of the app in its settings. */
  appName?: string | null;
  /** ChatGPT: whose login it is. */
  account?: string | null;
}
export interface Settings {
  micEnabled: boolean;
  systemEnabled: boolean;
  micDeviceId: string | null;
  systemDeviceId: string | null;
  /** The service that answers. With `onlyTranscription` nobody does, and this stays the last one. */
  provider: ProviderId;
  onlyTranscription: boolean;
  /** The service that translates the phrases; empty means the one that answers. `nobody`: it was removed, and no other is chosen yet. */
  translationProvider?: ProviderId | 'nobody' | null;
  chatgptModel?: string | null;
  antigravityModel?: string | null;
  claudeModel?: string | null;
  /** The model that translates in each service; empty means its model for answers. */
  chatgptTranslationModel?: string | null;
  antigravityTranslationModel?: string | null;
  claudeTranslationModel?: string | null;
  /** The services by a key, in the order they were added. */
  connections: ApiConnection[];
  antigravityPath: string;
  claudePath?: string;
  /** Names and terms the recogniser should expect. */
  whisperHint?: string;
  hideFromCapture: boolean;
  windowOpacity: number;
  /** A short press of Ctrl or Alt on its own asks for an answer. */
  loneKeys: boolean;
  /** The answer is in a window of its own. */
  answerOut: boolean;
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
export type ChatProgram = 'claudeCode' | 'codex';
/** A chat of Claude Code or Codex on this computer. */
export interface ChatInfo { program: ChatProgram; id: string; title: string; project: string; updatedAt: string }
/** A chat the open room is linked to: its conversation goes to the model before every answer. */
export interface LinkedChat {
  program: ChatProgram;
  id: string;
  title: string;
  project: string;
  state: 'reading' | 'ready' | 'missing';
  /** How much the whole conversation takes in a request. */
  bytes: number;
  /** The chat began in another file, and that file is not there or cannot be read. */
  beginningLost: boolean;
  /** How much of it goes with the next answer. null: nobody answers, or the window of the model is not known. */
  room: number | null;
}
export interface AppState {
  menuRequestId: number;
  /** The window with the answer asked for the models. A new number is a new request, as with the menu. */
  modelsRequestId: number;
  hotkeyError: string | null;
  windowAppearanceApplied: boolean;
  platform?: string;
  version: string;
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
  linkedChats: LinkedChat[];
  historyTotal: number;
  historyLimit: number;
  contextStatus: string;
  /** What a refusal for the limit of ChatGPT says: the link to the limits stands next to these words. */
  limitText: string;
  /** What the footer says about background compression: it runs, or why it stopped. null: nothing to say. */
  compaction: string | null;
  listening: boolean;
  /** What troubles listening now, shown instead of «Слушаю». `trouble`: in the colour of errors. */
  listeningNotice: { text: string; trouble: boolean } | null;
  audioReady: boolean;
  audioStatus: string;
  /** Why recognition does not work and what helps. null: it works, or its first start is not over yet. */
  recognition: RecognitionCard | null;
  /** Recognition on a graphics card of NVIDIA. null: there is nothing to say about it. */
  turbo: TurboView | null;
  update: UpdateView;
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
    /** What of the room the model did not see, in words. Absent: it saw everything. */
    leftOut?: string | null;
  };
  error: string | null;
}

/** What the card about recognition shows: `Card` in recognition.rs. Sizes are in bytes. */
export type RecognitionCard =
  /** No model yet. `unopened`: a model is here, but this computer could not open it. `manual`: an earlier version worked
      here with what the person had set up by hand. */
  | { stage: 'offer'; unopened: boolean; manual: boolean; saved: number; total: number }
  | { stage: 'downloading'; saved: number; total: number; retrying: boolean }
  | { stage: 'checking' }
  | { stage: 'starting' }
  | { stage: 'downloadFailed'; reason: string; saved: number; total: number }
  | { stage: 'startFailed'; reason: string; remedy: 'downloadAgain' | 'journal' | null };

/** How Turbo is: `View` in turbo.rs. Sizes are in bytes. */
export type TurboView = {
  /** The main window shows it now, not the settings alone. */
  card: boolean;
  /** Of its buttons only "Отменить" works now. */
  locked: boolean;
} & (
  /** `name`: of the graphics card. */
  | { stage: 'offer'; name: string; saved: number; total: number }
  /** Turbo comes right after the usual model. */
  | { stage: 'queued'; saved: number; total: number }
  | { stage: 'downloading'; saved: number; total: number; retrying: boolean }
  | { stage: 'downloadFailed'; reason: string; saved: number; total: number }
  /** The graphics card did not pass the check, so the model did not come. */
  | { stage: 'refused'; reason: string }
  /** `name`: of the graphics card, once its driver has told it. */
  | { stage: 'working'; name: string | null }
  /** Turbo is here, but the graphics card let it down. `again`: its files are to be downloaded anew. */
  | { stage: 'failed'; reason: string; again: boolean }
  /** `resting`: Turbo is here, but recognition itself does not work. The last three: why Turbo cannot be installed here. */
  | { stage: 'checking' | 'checkingCard' | 'waiting' | 'resting' | 'starting' | 'off' | 'noCard' | 'oldDriver' | 'oldCard' }
);
export type TurboAction = 'install' | 'downloadAgain' | 'cancel' | 'dismiss' | 'retry' | 'switchOn' | 'switchOff' | 'remove';

/** What is known of a newer version of the app: `View` in update.rs. Sizes are in bytes. */
export type UpdateView = {
  /** This copy does not replace itself: the button opens the page of the release. */
  byHand: boolean;
} & (
  | { stage: 'quiet' | 'checking' | 'latest' }
  | { stage: 'checkFailed'; reason: string }
  /** `version` and `bytes`: of the newer one. */
  | { stage: 'offer' | 'verifying' | 'ready'; version: string; bytes: number }
  | { stage: 'downloading'; version: string; bytes: number; saved: number; retrying: boolean }
  /** `reason`: empty when nobody knows why it was not installed. */
  | { stage: 'downloadFailed' | 'notInstalled'; version: string; bytes: number; reason: string }
);
export type UpdateAction = 'check' | 'install' | 'cancel' | 'restart' | 'news';

export type RunCommand = (command: string, args?: Record<string, unknown>) => Promise<boolean>;

const emptyProvider = (): ProviderState => ({ connected: false, loading: false, models: [], selectedModel: null, phase: 'signedOut', status: '', budgetConfirmed: false, authPending: false });
export const emptyState: AppState = {
  menuRequestId: 0, modelsRequestId: 0, hotkeyError: null,
  windowAppearanceApplied: false, version: '',
  rooms: [], trashRooms: [], deletionNotice: null, activeRoomId: null, focusEntryId: null, roomRecoveries: [], recoveryNotice: null,
  roomTitle: '', roomSummary: '', summaryStale: false,
  roomLanguage: 'ru', roomTranslate: false, translation: { working: false, stopped: null, missed: 0, missedRunning: false, waiting: null },
  roomPrep: { goal: '', context: '', answerStyle: '', terms: '' }, linkedChats: [],
  summaryBusy: false, historyTotal: 0, historyLimit: 200, contextStatus: '', limitText: '', compaction: null,
  listening: false, listeningNotice: null, audioReady: false, audioStatus: 'Готовлю распознавание речи…', recognition: null, turbo: null, update: { stage: 'quiet', byHand: false }, busy: false,
  providers: { chatgpt: emptyProvider(), antigravity: emptyProvider(), claude: emptyProvider() },
  settings: { micEnabled: true, systemEnabled: true, micDeviceId: null, systemDeviceId: null, provider: 'chatgpt', onlyTranscription: false, connections: [], antigravityPath: '', hideFromCapture: true, windowOpacity: 100, loneKeys: true, answerOut: false },
  devices: { microphones: [], system: [], defaultMicrophoneId: null, defaultSystemId: null },
  levels: { microphone: null, system: null },
  transcript: [], answer: { text: '', model: null, streaming: false, firstTokenMs: null, totalMs: null }, error: null,
};
