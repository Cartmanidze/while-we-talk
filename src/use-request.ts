import { useEffect, useRef } from 'react';

/** Calls `handle` once for each new number of a request: the app sends its whole state many times a second. */
export function useRequest(id: number, handle: () => void) {
  const handledThrough = useRef(0);
  useEffect(() => {
    if (!Number.isSafeInteger(id) || id <= handledThrough.current) return;
    handledThrough.current = id;
    handle();
  }, [id]);
}
