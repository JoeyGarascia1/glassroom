/** What went wrong in plain words, and what the user can do about it. The first entry that fits the
 *  engine's text counts. Agents get that text itself, so it stays as it is. */
const KINDS: [RegExp, string, string][] = [
  [
    /API token/i,
    "LM Studio asks for an API token, which GLASSROOM doesn't use.",
    "Turn that off in LM Studio under Developer > Server Settings, then retry.",
  ],
  [
    /LM Studio isn't installed/i,
    "LM Studio isn't installed, or hasn't been opened yet.",
    "A new chat's page has the download. Open LM Studio once, then retry.",
  ],
  [
    /runs on port \d+, but/i,
    "LM Studio uses another port than GLASSROOM expects.",
    "Set it back in LM Studio under Developer > Server Settings, then retry. Details names the port.",
  ],
  [
    /unreachable|(is not|isn't) reachable|isn't running/i,
    "LM Studio isn't running.",
    "Retry starts it. If that doesn't help, open LM Studio yourself.",
  ],
  [
    /didn't answer within|stopped answering/i,
    "LM Studio took too long to answer.",
    "Retry. If it happens again, restart LM Studio.",
  ],
  // LM Studio tells of it in different ways, one of them as a "stream error"
  [
    /^This message is about|whole context|too long|model.s context|context (length|window)/i,
    "This is more than the model can take in at once.",
    "Send less in a new chat, or load the model with a longer context: under Models, click it and move the slider.",
  ],
  [
    /broke off|stream error|stream closed/i,
    "LM Studio broke off the answer.",
    "Retry. If it happens again, restart LM Studio.",
  ],
  [
    /isn't installed|is not installed/i,
    "This model isn't on this Mac any more.",
    "Choose another one in the message box, then retry.",
  ],
  [
    /your limit is/i,
    "Too many models are loaded.",
    "Unload one, or raise “Models loaded at once” in Settings, then retry.",
  ],
  [
    /\bGB\b|memory/i,
    "There isn't enough free memory for this model.",
    "Close other apps, unload a model or choose a smaller one, then retry.",
  ],
];

export interface Failure {
  said: string;
  todo: string;
  /** The engine's own words */
  details: string;
}

export function explainFailure(content: string): Failure {
  const details = content.replace(/^\s*\*\*Error:\*\*\s*/, "").trim();
  const [, said, todo] = KINDS.find(([fits]) => fits.test(details)) ?? [
    null,
    "The answer failed.",
    "Retry asks again.",
  ];
  return { said, todo, details };
}
