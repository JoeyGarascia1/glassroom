/** Where someone was reading in a chat: the way to the paragraph at the top edge, and how far into it
 *  (0 to 1). A scroll height wouldn't do, because half as wide the same text is twice as high. */
export interface ReadingPlace {
  path: number[];
  into: number;
}

/** One place for each open chat that isn't at its end. React builds a chat anew when the view splits,
 *  so this can't live in the component. */
export const readingPlaces = new Map<string, ReadingPlace>();

/** Paragraphs and the like. Inside them there are only words */
const TEXT = "p, pre, li, td, th, summary, button, h1, h2, h3, h4, h5, h6";

export function readingPlace(feed: HTMLElement): ReadingPlace {
  const top = feed.getBoundingClientRect().top;
  const path: number[] = [];
  let at: Element = feed;
  while (!at.matches(TEXT) && at.children.length) {
    const next = [...at.children].findIndex((c) => c.getBoundingClientRect().bottom > top);
    if (next < 0) break;
    path.push(next);
    at = at.children[next];
  }
  const box = at.getBoundingClientRect();
  return { path, into: box.height ? (top - box.top) / box.height : 0 };
}

export function scrollToPlace(feed: HTMLElement, { path, into }: ReadingPlace) {
  let at: Element = feed;
  for (const step of path) {
    const next = at.children[step];
    if (!next) break;
    at = next;
  }
  if (at === feed) return;
  const box = at.getBoundingClientRect();
  feed.scrollTop += box.top + into * box.height - feed.getBoundingClientRect().top;
}
