import { useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from 'react';
import { Icon } from './icons';
import { useAppState } from './use-app-state';
import { canManageRooms, canStartListening, canSummarizeRoom, hasAudioSource, soundStatus } from './ui-state';
import { answerControls, answerNote } from './answer-state';
import { useLoneKeys } from './use-lone-keys';
import { useRequest } from './use-request';
import { ConversationPanel } from './conversation-panel';
import { LiveSources } from './source-panel';
import { AnswerPanel } from './answer-panel';
import { windowShortcut } from './hotkeys';
import { SettingsDialog } from './settings-dialog';
import { ControlsDialog } from './controls-dialog';
import { HotkeysDialog } from './hotkeys-dialog';
import { ErrorBanner } from './error-banner';
import { RecognitionCard } from './recognition-card';
import { ModelSwitch } from './model-list';
import { ModelsDialog } from './models-dialog';
import { ApiConnectionDialog } from './api-connection-dialog';
import { RoomsPanel } from './rooms-panel';
import { RoomHeader } from './room-header';
import { RoomLanguageBar } from './room-language-bar';
import { SummaryPanel } from './summary-panel';
import { RoomPrepPanel } from './room-prep-panel';
import { useRoomPrepUnsaved } from './use-room-prep-draft';
import { LinkedChatsSection } from './linked-chats-section';
import { LinkChatDialog } from './link-chat-dialog';
import { leftOutNote } from './linked-chats';
import { RoomRecoveryPanel } from './room-recovery-panel';
import { RoomDeleteConfirm } from './room-delete-confirm';
import { RoomTrashDialog } from './room-trash-dialog';
import { RoomDeletionNotice } from './room-deletion-notice';
import type { ApiCode, LinkedChat, ProviderId, RoomInfo, Settings, UpdateAction } from './types';
import { nextRoomTab, type RoomTab } from './room-tabs';
import { answerSetup, chosenService, summarySetup } from './model-choice';
import { chatgptLimit, serviceName } from './provider-connection';
import type { CardAction } from './card-view';
import { asksToChoose, cardView } from './recognition';
import { ModelRows } from './model-rows';
import { otherTranslator, translatingService, translatorGone } from './translator';
import { turboCard } from './turbo';

export function App() {
  const { state, run, exportRoom, searchRooms, listChats, showServices, pending, connected, error, dismissError } = useAppState();
  const prepUnsaved = useRoomPrepUnsaved(state.activeRoomId ?? '', state.roomPrep);
  const [settingsOpen, setSettingsOpen] = useState(false);
  /** The settings were opened for the path of a program that answers. */
  const [settingsOnPrograms, setSettingsOnPrograms] = useState(false);
  const [controlsOpen, setControlsOpen] = useState(false);
  const [modelsOpen, setModelsOpen] = useState(false);
  /** What the window "Модели" is opened on: a service, or the list of who translates. null: the service that answers. */
  const [modelsFocus, setModelsFocus] = useState<ProviderId | 'translator' | null>(null);
  /** The form of a connection by a key, over the window of models, which closes it too. null: it is closed. */
  const [connectionForm, setConnectionForm] = useState<ApiCode | 'new' | null>(null);
  const [modelsListOpen, setModelsListOpen] = useState(false);
  const openModelsList = useCallback(() => setModelsListOpen(true), []);
  const closeModelsList = useCallback(() => setModelsListOpen(false), []);
  const [trashOpen, setTrashOpen] = useState(false);
  const [hotkeysOpen, setHotkeysOpen] = useState(false);
  const [chatsOpen, setChatsOpen] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<Pick<RoomInfo, 'id' | 'title' | 'entryCount'> | null>(null);
  const [view, setView] = useState<RoomTab>('conversation');
  // A choice about the window, not about a room: it is kept between launches.
  const [answerFolded, setAnswerFolded] = useState(() => { try { return localStorage.getItem('wwt.answer-folded') === '1'; } catch { return false; } });
  // With only transcription the panel is folded, and it may be opened for a while. Neither touches the habit.
  const nobody = chosenService(state.settings) === null;
  const [nobodyOpen, setNobodyOpen] = useState(false);
  useEffect(() => setNobodyOpen(false), [nobody]);
  const folded = nobody ? !nobodyOpen : answerFolded;
  function foldAnswer(next: boolean) {
    if (nobody) { setNobodyOpen(!next); return; }
    setAnswerFolded(next);
    try { localStorage.setItem('wwt.answer-folded', next ? '1' : '0'); } catch { /* the choice lasts until the window closes */ }
  }
  /** The answer is in a window of its own. */
  const answerOut = state.settings.answerOut;
  /** Called back from here, the answer is wanted in sight; closed by the cross of its window, it leaves the habit alone. */
  function moveAnswer(out: boolean) { if (!out) foldAnswer(false); void run('set_answer_out', { out }); }
  const focusSequence = useRef(0);
  const [focusRequest, setFocusRequest] = useState<{ token: number; roomId: string; entryId: string | null } | null>(null);
  // A sign-in made in another program shows here, so the services that do not work are checked anew.
  const servicesShown = modelsListOpen || modelsOpen;
  useEffect(() => {
    if (!servicesShown || !connected) return;
    showServices(true);
    return () => showServices(false);
  }, [servicesShown, connected, showServices]);
  const focusPending = focusRequest !== null && (focusRequest.roomId !== state.activeRoomId || focusRequest.entryId !== (state.focusEntryId ?? null));
  const listeningPending = pending.has('start_listening') || pending.has('stop_listening');
  const { changingSettings, roomPending, summaryBusy, answerBusy, canAnswer, blockedReason: answerBlockedReason } = answerControls(state, connected, pending);
  const roomLocked = !connected || !canManageRooms(state) || roomPending || listeningPending || summaryBusy || answerBusy;
  const roomBlockedReason = !connected ? 'Подключаюсь к приложению…' : state.listening || listeningPending ? 'Сначала останови расшифровку. Затем можно сменить комнату или сохранить текст.' : state.busy || summaryBusy || answerBusy ? 'Дождись ответа или отмени запрос.' : roomPending ? 'Применяю изменения…' : '';
  const canSummarize = connected && canSummarizeRoom(state) && !summaryBusy && !roomPending && !changingSettings;
  // Without a model neither a pause nor a phrase would help, so that is said first.
  const summaryNeedsModel = summarySetup(state);
  const summaryBlockedReason = nobody ? summaryNeedsModel! : roomBlockedReason || (!state.historyTotal ? 'Чтобы подвести итог, добавь в комнату хотя бы одну реплику.' : summaryNeedsModel ?? '');
  const translator = translatingService(state.settings);
  const hasSource = hasAudioSource(state);
  const sound = soundStatus(state);
  const turbo = state.turbo && turboCard(state.turbo);
  // Linking a chat follows the rules of the preparation: it may happen during listening and answers.
  const prepLocked = !connected || roomPending;
  const changeChat = (command: 'link_chat' | 'unlink_chat', { program, id }: Pick<LinkedChat, 'program' | 'id'>) => run(command, { roomId: state.activeRoomId, program, id });
  const prepMark = [prepUnsaved && 'Есть несохранённые изменения', leftOutNote(state.linkedChats)].filter(Boolean).join('. ');
  const setup = answerSetup(state);
  const trashRooms = state.trashRooms ?? [];
  const deletingRoom = deleteTarget && !trashRooms.some(room => room.id === deleteTarget.id) ? state.rooms.find(room => room.id === deleteTarget.id) ?? deleteTarget : null;
  // The limit of ChatGPT is lifted in its settings, so its refusals carry the way there.
  const openLimits = () => void run('open_provider_usage', { provider: 'chatgpt' });
  const limits = chatgptLimit(error, state.limitText) ? openLimits : null;
  const updateSettings = useCallback((settings: Settings) => run('update_settings', { settings }), [run]);
  const requestAnswer = useCallback((detailed = false) => { if (canAnswer) void run('request_answer', { detailed }); }, [canAnswer, run]);
  async function createRoom() { if (await run('create_room')) setFocusRequest(null); }
  function openModels(service: ProviderId | 'translator' | null) { setModelsListOpen(false); setControlsOpen(false); setSettingsOpen(false); setTrashOpen(false); setModelsFocus(service); setModelsOpen(true); }
  function openComponents(programs: boolean) { setControlsOpen(false); setModelsOpen(false); setTrashOpen(false); setSettingsOnPrograms(programs); setSettingsOpen(true); }
  /** A button of a card or of a model's row. */
  function pressCard(action: CardAction) {
    if ('turbo' in action) return void run('turbo_action', { action: action.turbo });
    switch (action.usual) {
      case 'install': return void run('install_recognition', { fresh: false });
      case 'downloadAgain': return void run('install_recognition', { fresh: true });
      case 'cancel': return void run('cancel_recognition_install');
      case 'retry': return void run('retry_recognition');
      case 'journal': return void run('open_journal_folder');
    }
  }
  const openLicense = () => void run('open_nvidia_license');
  const pressUpdate = (action: UpdateAction) => void run('update_action', { action });
  async function deleteRoom() {
    if (deletingRoom && !roomLocked && await run('trash_room', { roomId: deletingRoom.id })) setDeleteTarget(null);
  }
  async function restoreRoom(roomId: string) { return !roomLocked && await run('restore_room', { roomId }); }
  async function openRoom(roomId: string, entryId: string | null = null) {
    const previous = focusRequest;
    const request = { token: ++focusSequence.current, roomId, entryId };
    setFocusRequest(request);
    setView('conversation');
    if (!await run('open_room', { roomId, entryId })) setFocusRequest(current => current?.token === request.token ? previous : current);
  }
  async function recoverRoom(roomId: string) {
    const restored = await run('recover_room', { roomId });
    if (restored) setFocusRequest(null);
    return restored;
  }
  function handleTabKey(event: ReactKeyboardEvent<HTMLButtonElement>, current: RoomTab) {
    if (event.ctrlKey || event.altKey || event.metaKey) return;
    const next = nextRoomTab(current, event.key);
    if (next) { event.preventDefault(); setView(next); document.getElementById(`tab-${next}`)?.focus(); }
  }
  // An answer that starts while the panel is folded must be seen, however it was asked for.
  // The window then stays the way it looks: open, also after a restart. In a window of its own it is seen there.
  useEffect(() => { if (answerBusy && !summaryBusy && !answerOut) foldAnswer(false); }, [answerBusy, summaryBusy, answerOut]);
  useLayoutEffect(() => {
    setView('conversation'); setModelsListOpen(false); setControlsOpen(false); setSettingsOpen(false); setModelsOpen(false); setTrashOpen(false); setHotkeysOpen(false); setChatsOpen(false); setDeleteTarget(null); setFocusRequest(null);
  }, [state.activeRoomId]);
  useRequest(state.menuRequestId, () => { setModelsListOpen(false); setSettingsOpen(false); setModelsOpen(false); setTrashOpen(false); setChatsOpen(false); setDeleteTarget(null); setControlsOpen(true); });
  useRequest(state.modelsRequestId, () => { setChatsOpen(false); setDeleteTarget(null); openModels(chosenService(state.settings)); });
  const dialogOpen = modelsListOpen || settingsOpen || controlsOpen || modelsOpen || trashOpen || hotkeysOpen || chatsOpen || deleteTarget !== null;
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const target = event.target;
      const editable = target instanceof HTMLElement && Boolean(target.closest('input, textarea, [contenteditable="true"]'));
      const shortcut = windowShortcut(event);
      // F1 works everywhere: in a text field and over another open dialog (closing the list returns to it).
      if (shortcut === 'hotkeys') { event.preventDefault(); setModelsListOpen(false); setHotkeysOpen(true); return; }
      if (shortcut && !editable && !dialogOpen && canAnswer) { event.preventDefault(); requestAnswer(shortcut === 'detailedAnswer'); }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [canAnswer, dialogOpen, requestAnswer]);
  // In a text field as well: on its own neither key writes anything.
  useLoneKeys(state.settings.loneKeys && !dialogOpen, key => requestAnswer(key === 'alt'));

  return <div className="desktop-shell">
    <div className="workspace rooms-workspace">
      <RoomsPanel state={state} onUpdate={pressUpdate} rooms={state.rooms} trashRooms={trashRooms} deletionNotice={state.deletionNotice ?? null} activeId={state.activeRoomId} locked={roomLocked} blockedReason={roomBlockedReason} creating={pending.has('create_room')} searchRooms={searchRooms} onCreate={() => void createRoom()} onOpen={(roomId, entryId) => void openRoom(roomId, entryId)} onPin={(roomId, pinned) => void run('pin_room', { roomId, pinned })} onDelete={setDeleteTarget} onOpenTrash={() => { setModelsListOpen(false); setTrashOpen(true); }} onModels={() => openModels(null)} onSettings={() => { setModelsListOpen(false); setControlsOpen(true); }} onHotkeys={() => { setModelsListOpen(false); setHotkeysOpen(true); }} />
      <main className="main-area rooms-main">
        <ErrorBanner error={error} limits={limits} onDismiss={dismissError} />
        <RecognitionCard label="Распознавание речи" stage={state.recognition?.stage} view={state.recognition && cardView(state.recognition, state.turbo)} onPress={pressCard}>
          {asksToChoose(state.recognition, state.turbo) && <ModelRows state={state} onPress={pressCard} onLicense={openLicense} />}
        </RecognitionCard>
        <RecognitionCard label="Turbo" stage={turbo ? state.turbo?.stage : undefined} view={turbo} locked={state.turbo?.locked} onPress={pressCard} onLink={openLicense} />
        <RoomDeletionNotice room={trashRooms.find(room => room.id === state.deletionNotice)} locked={roomLocked} restoring={pending.has('restore_room')} onRestore={restoreRoom} />
        {deletingRoom && <RoomDeleteConfirm room={deletingRoom} locked={roomLocked} deleting={pending.has('trash_room')} onDelete={() => void deleteRoom()} onCancel={() => setDeleteTarget(null)} />}
        <RoomRecoveryPanel recoveries={state.roomRecoveries ?? []} notice={state.recoveryNotice ?? null} locked={roomLocked} recovering={pending.has('recover_room')} onRecover={recoverRoom} />
        {!state.activeRoomId ? <div className="no-room-state">
          <div className="wave-print" aria-hidden="true" />
          <h1>{state.rooms.length ? 'Выбери комнату' : 'Создай комнату для разговора'}</h1>
          <p>{state.rooms.length ? 'Открой сохранённую комнату или создай новую.' : 'Создай комнату, чтобы записать разговор или добавить заметку. Расшифровку можно включить позже.'}</p>
          <button className="button button-primary" type="button" disabled={roomLocked} aria-keyshortcuts="Control+Alt+N" title="Создать комнату · Ctrl+Alt+N" onClick={() => void createRoom()}><Icon name="plus" size={18} />{pending.has('create_room') ? 'Создаю…' : 'Создать комнату'}</button>
        </div>
          : <>
            <header className="session-header">
              <div className="room-heading">
                <RoomHeader key={state.activeRoomId} roomId={state.activeRoomId} title={state.roomTitle} locked={roomLocked} renaming={pending.has('rename_room')} exporting={!connected || pending.has('export_room')} onRename={title => run('rename_room', { title })} onExport={() => exportRoom(state.activeRoomId!)} onDelete={() => setDeleteTarget({ id: state.activeRoomId!, title: state.roomTitle, entryCount: state.historyTotal })} />
                {/* Listening, an answer and a summary leave the language and translation of the room open. */}
                <RoomLanguageBar roomId={state.activeRoomId} language={state.roomLanguage} translate={state.roomTranslate} translation={state.translation} servicePhase={translator && state.providers[translator].phase} translator={otherTranslator(state.settings)} translatorGone={translatorGone(state.settings)} onTranslator={() => openModels('translator')} limits={chatgptLimit(state.translation.stopped, state.limitText) ? openLimits : null} locked={!connected || roomPending} pending={pending} run={run} />
              </div>
              <div className="recording-controls">
                <span className={`listening-status${state.listening ? ' active' : ''}${sound.trouble ? ' trouble' : ''}`} role="status" title={state.recognition ? undefined : state.audioStatus}><span className={`status-dot ${state.listening ? 'online' : ''}`} /><span>{sound.text}{sound.percent && <span aria-hidden="true">: {sound.percent}</span>}</span></span>
                {state.listening && <LiveSources state={state} />}
                <button className={`button listening-button ${state.listening ? 'button-stop' : 'button-primary'}`} type="button" title={state.recognition ? 'Расшифровка пока не работает. Что сделать, написано вверху окна.' : !hasSource ? 'Выбери источник в настройках звука' : !state.audioReady ? state.audioStatus : undefined} disabled={!connected || listeningPending || (!state.listening && (!canStartListening(state) || changingSettings || roomPending || summaryBusy))} onClick={() => void run(state.listening ? 'stop_listening' : 'start_listening')}><Icon name={state.listening ? 'stop' : 'mic'} size={17} /><span>{listeningPending ? state.listening ? 'Останавливаю…' : 'Запускаю…' : state.listening ? 'Остановить расшифровку' : 'Начать расшифровку'}</span></button>
              </div>
            </header>
            <div className="room-navigation"><div className="room-tabs" role="tablist" aria-label="Раздел комнаты"><button id="tab-conversation" role="tab" tabIndex={view === 'conversation' ? 0 : -1} aria-selected={view === 'conversation'} aria-controls="panel-conversation" onClick={() => setView('conversation')} onKeyDown={event => handleTabKey(event, 'conversation')} type="button">Разговор</button><button id="tab-summary" role="tab" tabIndex={view === 'summary' ? 0 : -1} aria-selected={view === 'summary'} aria-controls="panel-summary" onClick={() => setView('summary')} onKeyDown={event => handleTabKey(event, 'summary')} type="button">Итог{state.summaryStale && state.roomSummary && <i className="stale-dot" title="Есть новые записи" />}</button><button id="tab-prep" role="tab" tabIndex={view === 'prep' ? 0 : -1} aria-selected={view === 'prep'} aria-controls="panel-prep" onClick={() => setView('prep')} onKeyDown={event => handleTabKey(event, 'prep')} type="button">Подготовка{prepMark && <i className="stale-dot" title={prepMark} />}</button></div><ModelSwitch state={state} connected={connected} open={modelsListOpen} pending={pending} run={run} onOpen={openModelsList} onClose={closeModelsList} onSetup={openModels} /></div>
            <div className={`content-grid room-content-grid${folded || answerOut ? ' answer-folded' : ''}`}>
              <div className="active-room-panel" id="panel-conversation" role="tabpanel" aria-labelledby="tab-conversation" tabIndex={0} hidden={view !== 'conversation'}>
                <ConversationPanel key={state.activeRoomId} roomId={state.activeRoomId} visible={view === 'conversation'} focusEntryId={state.focusEntryId ?? null} focusRequestId={focusRequest?.token ?? 0} focusPending={focusPending} entries={state.transcript} listening={state.listening} total={state.historyTotal} loadingEarlier={pending.has('load_more_history')} adding={pending.has('add_message')} addEnabled={!roomLocked} blockedReason={roomBlockedReason} contextStatus={state.busy ? state.contextStatus : ''} compaction={state.compaction} onLoadMore={before => run('load_more_history', { before })} onAddMessage={text => run('add_message', { text })} />
              </div>
              <div className="active-room-panel" id="panel-summary" role="tabpanel" aria-labelledby="tab-summary" tabIndex={0} hidden={view !== 'summary'}>
                <SummaryPanel text={state.roomSummary} stale={state.summaryStale} busy={summaryBusy} enabled={canSummarize} blockedReason={summaryBlockedReason} contextStatus={state.contextStatus} onSummarize={() => void run('summarize_room')} onCancel={() => void run('cancel_answer')} />
              </div>
              <div className="active-room-panel" id="panel-prep" role="tabpanel" aria-labelledby="tab-prep" tabIndex={0} hidden={view !== 'prep'}>
                <RoomPrepPanel key={state.activeRoomId} roomId={state.activeRoomId} saved={state.roomPrep} hasChats={state.linkedChats.length > 0}
                  chats={<LinkedChatsSection chats={state.linkedChats} locked={prepLocked} pending={pending} onAdd={() => setChatsOpen(true)} onUnlink={chat => changeChat('unlink_chat', chat)} />}
                  locked={prepLocked} saving={pending.has('set_room_prep')} creating={pending.has('create_room_like')} createLocked={roomLocked} createBlockedReason={roomBlockedReason} onSave={prep => run('set_room_prep', { roomId: state.activeRoomId, prep })} onCreateLike={() => run('create_room_like', { roomId: state.activeRoomId })} />
              </div>
              <AnswerPanel answer={state.answer} folded={folded} onFold={foldAnswer} out={answerOut} onOut={moveAnswer} keys={state.settings.loneKeys} busy={answerBusy && !summaryBusy} enabled={canAnswer} setup={setup} setupBusy={state.busy || changingSettings} blockedReason={answerBlockedReason} note={answerNote(state.answer, state.linkedChats, !setup)} contextStatus={state.contextStatus} onSetup={() => openModels(chosenService(state.settings))} onAnswer={() => requestAnswer()} onDetailed={() => requestAnswer(true)} onCancel={() => void run('cancel_answer')} />
            </div>
          </>}
      </main>
    </div>
    <ControlsDialog open={controlsOpen} state={state} connected={connected} pending={pending} run={run} changingSettings={changingSettings} error={error} limits={limits} onDismissError={dismissError} onChange={settings => void updateSettings(settings)} onClose={() => setControlsOpen(false)} onComponents={() => openComponents(false)} onModels={() => openModels(null)} onHotkeys={() => setHotkeysOpen(true)} />
    <ModelsDialog open={modelsOpen} focus={modelsFocus} state={state} connected={connected} pending={pending} run={run} error={error} limits={limits} onDismissError={dismissError} onClose={() => setModelsOpen(false)} onPrograms={() => openComponents(true)} onConnection={setConnectionForm} />
    <ApiConnectionDialog target={modelsOpen ? connectionForm : null} state={state} onConnected={code => { if (connectionForm === 'new') setModelsFocus(code); setConnectionForm(null); }} onClose={() => setConnectionForm(null)} />
    <LinkChatDialog open={chatsOpen} linked={state.linkedChats} service={nobody ? null : serviceName(state.settings, state.settings.provider)} pending={pending} listChats={listChats} error={error} limits={limits} onDismissError={dismissError} onLink={chat => void changeChat('link_chat', chat)} onUnlink={chat => void changeChat('unlink_chat', chat)} onClose={() => setChatsOpen(false)} />
    <RoomTrashDialog open={trashOpen} rooms={trashRooms} locked={roomLocked} lockedReason={roomBlockedReason} restoring={pending.has('restore_room')} error={error} limits={limits} onDismissError={dismissError} onRestore={restoreRoom} onClose={() => setTrashOpen(false)} />
    <SettingsDialog state={state} onPress={pressCard} onLicense={openLicense} open={settingsOpen} onPrograms={settingsOnPrograms} locked={!connected || state.listening || state.busy || state.summaryBusy || changingSettings} lockedReason={!connected ? 'Подожди, пока приложение откроется.' : 'Останови расшифровку и дождись окончания запроса.'} saving={pending.has('update_settings')} error={error} limits={limits} onDismissError={dismissError} onClose={() => setSettingsOpen(false)} onSave={updateSettings} />
    <HotkeysDialog open={hotkeysOpen} loneKeys={state.settings.loneKeys} platform={state.platform} hotkeyError={state.hotkeyError} onClose={() => setHotkeysOpen(false)} />
  </div>;
}
