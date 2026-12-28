import React, { useState } from "react";
import { api } from "../../api";
import { useCockpitStore } from "../../store/useCockpitStore";
import { codePieces } from "../../lib/codePieces";

interface MarkdownBlockProps {
  content: string;
}

const CodePiece: React.FC<{ text: string }> = React.memo(({ text }) => (
  <span className="md-code-piece">{text}</span>
));

const CodeFence: React.FC<{ lang: string; code: string }> = React.memo(({ lang, code }) => {
  const [copied, setCopied] = useState(false);

  const handleCopy = () => {
    void navigator.clipboard?.writeText(code);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1600);
  };

  return (
    <div className="md-code-block">
      <div className="md-code-header">
        <span className="md-code-lang">{lang || "code"}</span>
        <button type="button" className="md-copy-btn" onClick={handleCopy}>
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
      <pre className="md-code-pre">
        {/* While the answer is written only the last piece changes, however long the code is */}
        <code>
          {codePieces(code).map((text, i) => (
            <CodePiece key={i} text={text} />
          ))}
        </code>
      </pre>
    </div>
  );
});

const SAFE_LINK = /^(https?:\/\/|mailto:)/i;

const MdLink: React.FC<{ href: string; children: React.ReactNode }> = ({ href, children }) => (
  <a
    className="md-link"
    href={href}
    title={href}
    rel="noreferrer"
    onClick={(e) => {
      // Open in the browser; the app window itself must never navigate away
      e.preventDefault();
      api
        .openExternalUrl(href)
        .catch((err) => useCockpitStore.getState().showToast(String(err)));
    }}
  >
    {children}
  </a>
);

/** Splits a table row on `|`, leaving escaped pipes and pipes inside `code` alone. */
function splitRow(line: string): string[] {
  const cells: string[] = [];
  let cell = "";
  let inCode = false;
  const body = line.trim().replace(/^\|/, "").replace(/(?<!\\)\|$/, "");
  for (let i = 0; i < body.length; i++) {
    const ch = body[i];
    if (ch === "\\" && body[i + 1] === "|") {
      cell += "|";
      i++;
    } else if (ch === "|" && !inCode) {
      cells.push(cell.trim());
      cell = "";
    } else {
      if (ch === "`") inCode = !inCode;
      cell += ch;
    }
  }
  cells.push(cell.trim());
  return cells;
}

const isTableRule = (line: string | undefined): line is string =>
  line !== undefined &&
  line.includes("|") &&
  /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/.test(line);

function renderInline(text: string): React.ReactNode[] {
  const tokens: React.ReactNode[] = [];
  const regex =
    // A star only marks emphasis when it touches text on the inside and not on the outside, so
    // `a * b * c` and `2*3*4` stay as written. So do formulas, whose stars mean something else.
    // `$HOME`, prices, and code or links between two dollar signs make no formula
    /(`[^`]+`|\\[*_$`]|\$\$[^$]+\$\$|\$\$\n[^$]*$|\$(?=[^\s$])(?:(?!\*\*|\]\()[^$`])*(?<=[^\s$])\$(?!\w)|\\\([\s\S]{1,2000}?\\\)|\\\[[\s\S]{1,2000}?\\\]|\\\[\n[\s\S]*$|\[[^\]\n]+\]\((?:[^()\s]|\([^()\s]*\))+\)|https?:\/\/[^\s<>`*|]+|\*\*(?=\S)(?:[^*]|\*(?!\*))+?(?<=\S)\*\*|(?<![\w*])\*(?=[^\s*])[^*]*(?<=[^\s*])\*(?![\w*]))/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  let key = 0;

  while ((match = regex.exec(text)) !== null) {
    if (match.index > lastIndex) {
      tokens.push(text.slice(lastIndex, match.index));
    }
    const raw = match[0];
    if (raw.startsWith("$") || raw.startsWith("\\(") || raw.startsWith("\\[")) {
      tokens.push(
        raw.includes("\n") ? (
          <span key={key++} className="md-formula">
            {raw}
          </span>
        ) : (
          raw
        )
      );
    } else if (raw.startsWith("\\")) {
      tokens.push(raw.slice(1));
    } else if (raw.startsWith("`")) {
      tokens.push(
        <code key={key++} className="md-inline-code">
          {raw.slice(1, -1)}
        </code>
      );
    } else if (raw.startsWith("[")) {
      const split = raw.lastIndexOf("](");
      const href = raw.slice(split + 2, -1);
      const label = raw.slice(1, split);
      tokens.push(
        SAFE_LINK.test(href) ? (
          <MdLink key={key++} href={href}>
            {label}
          </MdLink>
        ) : (
          raw
        )
      );
    } else if (/^https?:/i.test(raw)) {
      // Punctuation after a bare link belongs to the sentence
      let href = raw.replace(/[.,;:!?'"\]]+$/, "");
      if (href.endsWith(")") && !href.includes("(")) href = href.slice(0, -1);
      tokens.push(
        <MdLink key={key++} href={href}>
          {href}
        </MdLink>
      );
      if (href.length < raw.length) tokens.push(raw.slice(href.length));
    } else if (raw.startsWith("**")) {
      tokens.push(<strong key={key++}>{renderInline(raw.slice(2, -2))}</strong>);
    } else if (raw.startsWith("*")) {
      tokens.push(<em key={key++}>{renderInline(raw.slice(1, -1))}</em>);
    }
    lastIndex = regex.lastIndex;
  }

  if (lastIndex < text.length) {
    tokens.push(text.slice(lastIndex));
  }
  return tokens;
}

/** Puts the lines of a formula that begins on a line of its own together, so that none of them is
 *  taken for a list or a quote. One that is still being written counts, too. */
function joinFormulas(lines: string[]): string[] {
  const joined: string[] = [];
  for (let i = 0; i < lines.length; i++) {
    const open = lines[i].trim();
    const close = open === "$$" ? "$$" : open === "\\[" ? "\\]" : null;
    if (close) {
      let end = i + 1;
      while (end < lines.length && lines[end].trim() && !lines[end].trim().endsWith(close)) end++;
      if (end >= lines.length || lines[end].trim()) {
        joined.push([lines[i].trimEnd(), ...lines.slice(i + 1, end + 1).map((l) => l.trim())].join("\n"));
        i = end;
        continue;
      }
    }
    joined.push(lines[i]);
  }
  return joined;
}

interface ListItem {
  indent: number;
  ordered: boolean;
  num: number;
  lines: string[];
}

const LIST_ITEM = /^(\s*)(?:[-*+]|(\d{1,9})[.)])\s+(.*)$/;
const RULE = /^\s*([-*_])(?:\s*\1){2,}\s*$/;
const FENCE = /^(\s*)(`{3,}|~{3,})\s*([^`]*)$/;

const indentOf = (s: string) => (s.match(/^\s*/)?.[0] ?? "").replace(/\t/g, "    ").length;

/** Items indented further than the first one belong to the item above them. */
function renderList(items: ListItem[]): React.ReactNode[] {
  const lists: React.ReactNode[] = [];
  let i = 0;
  while (i < items.length) {
    const first = items[i];
    const rows: { item: ListItem; nested: ListItem[] }[] = [];
    for (; i < items.length; i++) {
      const item = items[i];
      if (rows.length && item.indent > first.indent + 1) {
        rows[rows.length - 1].nested.push(item);
      } else if (rows.length && item.ordered !== first.ordered) {
        break;
      } else {
        rows.push({ item, nested: [] });
      }
    }
    const body = rows.map(({ item, nested }, n) => (
      <li key={n}>
        {item.lines.map((line, k) =>
          k === 0 ? (
            <React.Fragment key={k}>{renderInline(line)}</React.Fragment>
          ) : (
            <div key={k}>{renderInline(line)}</div>
          )
        )}
        {nested.length > 0 && renderList(nested)}
      </li>
    ));
    lists.push(
      first.ordered ? (
        <ol key={lists.length} className="md-list md-ol" start={first.num}>
          {body}
        </ol>
      ) : (
        <ul key={lists.length} className="md-list">
          {body}
        </ul>
      )
    );
  }
  return lists;
}

/** Cuts an answer at blank lines where whatever comes next can't belong to what came before, so a
 *  growing answer only redraws its last piece. Drawn one after the other, the pieces look exactly
 *  like the whole. */
export function splitMarkdown(content: string): string[] {
  const lines = content.split("\n");
  const pieces: string[] = [];
  let start = 0;
  let fence: string | null = null;
  let blank = false;
  lines.forEach((line, i) => {
    if (fence !== null) {
      const close = line.trim();
      if (close.length >= fence.length && close === fence[0].repeat(close.length)) fence = null;
      return;
    }
    if (!line.trim()) {
      blank = true;
      return;
    }
    // A list may go on after a blank line
    if (blank && i > start && !LIST_ITEM.test(line) && indentOf(line) < 2) {
      pieces.push(lines.slice(start, i).join("\n"));
      start = i;
    }
    blank = false;
    fence = line.match(FENCE)?.[2] ?? null;
  });
  pieces.push(lines.slice(start).join("\n"));
  return pieces;
}

export const MarkdownBlock: React.FC<MarkdownBlockProps> = React.memo(({ content }) => (
  <div className="md-output">
    {splitMarkdown(content).map((piece, i) => (
      <MarkdownPiece key={i} content={piece} />
    ))}
  </div>
));

/** Quotes inside quotes beyond this stay as written. A model that is stuck on ">" writes thousands */
const DEEPEST_QUOTE = 8;

export const MarkdownPiece: React.FC<MarkdownBlockProps & { depth?: number }> = React.memo(({ content, depth = 0 }) => {
  const parts: React.ReactNode[] = [];
  let key = 0;

  const pushProse = (written: string[]) => {
    const lines = joinFormulas(written);
    let list: ListItem[] = [];

    const flushLists = () => {
      if (list.length) {
        parts.push(<React.Fragment key={key++}>{renderList(list)}</React.Fragment>);
        list = [];
      }
    };

    for (let i = 0; i < lines.length; i++) {
      const line = lines[i].trimEnd();
      if (!line.trim()) {
        // A blank line only ends a list when something else follows
        const next = lines.slice(i + 1).find((l) => l.trim());
        const goesOn = next !== undefined && (LIST_ITEM.test(next) || indentOf(next) >= 2);
        if (!goesOn || (next !== undefined && RULE.test(next))) flushLists();
        continue;
      }
      if (RULE.test(line)) {
        flushLists();
        parts.push(<hr key={key++} className="md-hr" />);
        continue;
      }
      const bullet = line.match(LIST_ITEM);
      if (bullet) {
        list.push({
          indent: indentOf(line),
          ordered: bullet[2] !== undefined,
          num: Number(bullet[2] ?? 1),
          lines: [bullet[3]],
        });
        continue;
      }
      if (list.length && indentOf(line) >= 2) {
        list[list.length - 1].lines.push(line.trim());
        continue;
      }
      const rule = lines[i + 1];
      if (line.includes("|") && isTableRule(rule)) {
        const head = splitRow(line);
        const aligns = splitRow(rule).map((c) =>
          c.endsWith(":") ? (c.startsWith(":") ? "center" : "right") : "left"
        ) as ("left" | "center" | "right")[];
        if (aligns.length === head.length) {
          flushLists();
          const rows: string[][] = [];
          i += 2;
          while (i < lines.length && lines[i].trim() && lines[i].includes("|")) {
            rows.push(splitRow(lines[i]));
            i++;
          }
          i--;
          parts.push(
            <div key={key++} className="md-table-wrap">
              <table className="md-table">
                <thead>
                  <tr>
                    {head.map((c, n) => (
                      <th key={n} style={{ textAlign: aligns[n] }}>
                        {renderInline(c)}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {rows.map((r, n) => (
                    <tr key={n}>
                      {head.map((_, k) => (
                        <td key={k} style={{ textAlign: aligns[k] }}>
                          {renderInline(r[k] ?? "")}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          );
          continue;
        }
      }
      flushLists();
      const heading = line.match(/^(#{1,6})\s+(.*)$/);
      if (heading) {
        const level = Math.min(heading[1].length, 3);
        const Tag = (["h2", "h3", "h4"] as const)[level - 1];
        parts.push(
          <Tag key={key++} className={`md-h${level}`}>
            {renderInline(heading[2])}
          </Tag>
        );
      } else if (line.startsWith(">") && depth < DEEPEST_QUOTE) {
        const quote: string[] = [];
        for (; lines[i]?.startsWith(">"); i++) quote.push(lines[i].replace(/^>\s?/, ""));
        i--;
        parts.push(
          <blockquote key={key++} className="md-quote">
            <MarkdownPiece content={quote.join("\n")} depth={depth + 1} />
          </blockquote>
        );
      } else {
        parts.push(
          <p key={key++} className="md-p">
            {renderInline(line)}
          </p>
        );
      }
    }
    flushLists();
  };

  // Read line by line, so any label works (c++, c#, "js title=x") and a block that is still
  // streaming shows as code from its first line
  const lines = content.split("\n");
  let prose: string[] = [];
  for (let i = 0; i < lines.length; i++) {
    const open = lines[i].match(FENCE);
    if (!open) {
      prose.push(lines[i]);
      continue;
    }
    const [, indent, fence, info] = open;
    const code: string[] = [];
    for (i++; i < lines.length; i++) {
      const close = lines[i].trim();
      if (close.length >= fence.length && close === fence[0].repeat(close.length)) break;
      code.push(lines[i].startsWith(indent) ? lines[i].slice(indent.length) : lines[i].trimStart());
    }
    pushProse(prose);
    prose = [];
    parts.push(
      <CodeFence key={key++} lang={info.trim().split(/\s+/)[0]} code={code.join("\n")} />
    );
  }
  pushProse(prose);

  return <>{parts}</>;
});
