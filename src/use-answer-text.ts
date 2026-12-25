import { useEffect, useRef, useState } from 'react';
import type { AppState } from './types';

/** What both windows do with the text of an answer: copy it, and keep its end in sight until the person scrolls up. */
export function useAnswerText(answer: AppState['answer']) {
  const [copied, setCopied] = useState(false);
  const [copyError, setCopyError] = useState(false);
  const body = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  useEffect(() => { setCopied(false); setCopyError(false); if (!answer.text) follow.current = true; }, [answer.model, answer.text === '']);
  useEffect(() => { if (follow.current && body.current) body.current.scrollTop = body.current.scrollHeight; }, [answer.text]);
  useEffect(() => { if (copied) { const timer = setTimeout(() => setCopied(false), 2000); return () => clearTimeout(timer); } }, [copied]);
  function onScroll() { const element = body.current; if (element) follow.current = element.scrollHeight - element.scrollTop - element.clientHeight < 72; }
  async function copy() {
    try { await navigator.clipboard.writeText(answer.text); setCopied(true); setCopyError(false); }
    catch { setCopyError(true); }
  }
  return { body, onScroll, copied, copyError, copy };
}
