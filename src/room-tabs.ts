export type RoomTab = 'conversation' | 'summary' | 'prep';
const order: RoomTab[] = ['conversation', 'summary', 'prep'];
export function nextRoomTab(current: RoomTab, key: string): RoomTab | null {
  if (key === 'Home') return order[0];
  if (key === 'End') return order[order.length - 1];
  const step = key === 'ArrowRight' ? 1 : key === 'ArrowLeft' ? -1 : 0;
  if (!step) return null;
  return order[(order.indexOf(current) + step + order.length) % order.length];
}
