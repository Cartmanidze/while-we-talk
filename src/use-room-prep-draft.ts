import { useCallback, useSyncExternalStore } from 'react';
import { RoomDraftStore } from './room-draft-store';
import { decodePrepDraft, encodePrepDraft, samePrep } from './room-prep';
import type { RoomPrep } from './types';

const drafts = new RoomDraftStore(() => typeof window === 'undefined' ? null : window.sessionStorage, 'prep-draft');

const editedPrep = (text: string) => text ? decodePrepDraft(text) : null;
const isUnsaved = (edited: RoomPrep | null, saved: RoomPrep) => edited !== null && !samePrep(edited, saved);

/** Unsaved edits of a room's preparation. Like the draft of a note, they wait in their own room. */
export function useRoomPrepDraft(roomId: string, saved: RoomPrep) {
  const subscribe = useCallback((listener: () => void) => drafts.subscribe(roomId, listener), [roomId]);
  const snapshot = useCallback(() => drafts.read(roomId), [roomId]);
  const draft = useSyncExternalStore(subscribe, snapshot, snapshot);
  const edited = editedPrep(draft.text);
  return {
    prep: edited ?? saved,
    dirty: isUnsaved(edited, saved),
    persisted: draft.persisted,
    setPrep: useCallback((prep: RoomPrep) => drafts.write(roomId, samePrep(prep, saved) ? '' : encodePrepDraft(prep)), [roomId, saved]),
    discard: useCallback(() => drafts.clear(roomId), [roomId]),
    clearIfUnchanged: useCallback((sent: RoomPrep) => { drafts.clearIfUnchanged(roomId, encodePrepDraft(sent)); }, [roomId]),
  };
}

/**
 * Whether the room keeps unsaved edits of its preparation, for the mark on the tab.
 * An answer uses only the saved preparation. The window re-renders only when this answer changes, not on every key.
 */
export function useRoomPrepUnsaved(roomId: string, saved: RoomPrep): boolean {
  const subscribe = useCallback((listener: () => void) => drafts.subscribe(roomId, listener), [roomId]);
  const unsaved = () => isUnsaved(editedPrep(drafts.read(roomId).text), saved);
  return useSyncExternalStore(subscribe, unsaved, unsaved);
}
