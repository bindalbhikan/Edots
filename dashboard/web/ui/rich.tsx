// The agent's answers are plain text with a little markdown. They become elements here, never HTML.
import { Fragment } from 'react';
import type { ReactNode } from 'react';

const INLINE = /(\*\*[^*\n]+\*\*|`[^`\n]+`|https?:\/\/[^\s<>()]+[^\s<>().,;:!?])/g;
const inline = (text: string): ReactNode[] => text.split(INLINE).map((part, i) => {
  if (i % 2 === 0) return part;
  if (part.startsWith('**')) return <strong key={i}>{part.slice(2, -2)}</strong>;
  if (part.startsWith('`')) return <code key={i}>{part.slice(1, -1)}</code>;
  return <a key={i} href={part} target="_blank" rel="noreferrer">{part}</a>;
});
export function Rich({ text }: { text: string }) {
  const blocks: { list: boolean; lines: string[] }[] = [];
  for (const raw of text.replace(/\r/g, '').split('\n')) {
    const line = raw.trim(), item = /^(?:[•*-]|\d+[.)])\s+(.*)$/.exec(line), last = blocks.at(-1);
    if (!line) { blocks.push({ list: false, lines: [] }); continue; }
    if (last && last.lines.length && last.list === Boolean(item)) last.lines.push(item ? item[1] : line);
    else blocks.push({ list: Boolean(item), lines: [item ? item[1] : line.replace(/^#{1,4}\s+/, '')] });
  }
  return (
    <div className="rich">{blocks.filter((b) => b.lines.length).map((b, i) => (b.list
      ? <ul key={i}>{b.lines.map((l, k) => <li key={k}>{inline(l)}</li>)}</ul>
      : <p key={i}>{b.lines.map((l, k) => <Fragment key={k}>{k ? <br /> : null}{inline(l)}</Fragment>)}</p>))}</div>
  );
}
