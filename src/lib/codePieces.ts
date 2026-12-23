const PIECE_LINES = 100;

/** The code in pieces of 100 lines. Each but the last ends with its line break, so selecting and
 *  copying across an edge gives the same text. */
export function codePieces(code: string): string[] {
  const pieces: string[] = [];
  let from = 0;
  let lines = 0;
  for (let at = code.indexOf("\n"); at !== -1; at = code.indexOf("\n", at + 1)) {
    lines += 1;
    if (lines % PIECE_LINES === 0) {
      pieces.push(code.slice(from, at + 1));
      from = at + 1;
    }
  }
  pieces.push(code.slice(from));
  return pieces;
}
