import type { TestCase } from "../types";

/** How many of the jobs on which two models differ the better one has to win, so that two equally
 *  good ones get there by chance in at most 1 of 20 sets. Null when there are too few jobs. */
export function winsNeeded(jobs: number): number | null {
  let ways = 1;
  let atLeast = 0;
  let needed: number | null = null;
  for (let wins = jobs; wins > jobs / 2; wins--) {
    atLeast += ways;
    if (atLeast / 2 ** jobs > 0.025) break;
    needed = wins;
    ways = (ways * wins) / (jobs - wins + 1);
  }
  return needed;
}

/** What the marks of the test set say about a model and another one: the first of `others` that has
 *  judged answers, or else the one with the most. Failures only count if nobody has any. Null without anything to compare. */
export function verdict(
  cases: TestCase[],
  model: string,
  others: (string | undefined)[],
  nameOf: (id: string) => string
): string | null {
  const pick = (counts: (run: TestCase["runs"][number]) => unknown) => {
    const found = new Map<string, number>();
    for (const run of cases.flatMap((c) => c.runs)) {
      if (counts(run) && run.model_id !== model) found.set(run.model_id, (found.get(run.model_id) ?? 0) + 1);
    }
    const most = [...found].sort((a, b) => b[1] - a[1])[0]?.[0];
    return others.find((id) => id && found.has(id)) ?? most;
  };
  // One that failed everything has no marks, but that is worth saying as well
  const other = pick((run) => run.mark) ?? pick((run) => run.error);
  if (!other) return null;

  let [won, lost, same, unlike, mineFailed, theirsFailed] = [0, 0, 0, 0, 0, 0];
  for (const { runs } of cases) {
    const failed = (id: string) => runs.some((r) => r.model_id === id && r.error && !r.mark);
    const right = (id: string) => runs.some((r) => r.model_id === id && r.mark === "right");
    if (failed(model) && right(other)) mineFailed += 1;
    if (failed(other) && right(model)) theirsFailed += 1;
    const [mine, theirs] = [model, other].map((id) => runs.find((r) => r.model_id === id && r.mark));
    if (!mine || !theirs) continue;
    if (mine.reasoning !== theirs.reasoning) unlike += 1;
    else if (mine.mark === theirs.mark) same += 1;
    else if (mine.mark === "right") won += 1;
    else lost += 1;
  }
  const [a, b] = [nameOf(model), nameOf(other)];
  const count = (n: number) => `${n} ${n === 1 ? "job" : "jobs"}`;
  const failures = [
    mineFailed > 0 && `${a} failed ${count(mineFailed)} that ${b} got right.`,
    theirsFailed > 0 && `${b} failed ${count(theirsFailed)} that ${a} got right.`,
  ];
  if (won + lost + same === 0) {
    const why =
      unlike > 0
        ? `${a} and ${b} thought different amounts, so they can't be compared. Run both with the same choice.`
        : mineFailed + theirsFailed > 0 && `${a} and ${b} can't be compared yet.`;
    return why ? [why, ...failures].filter(Boolean).join(" ") : null;
  }
  // A failure says nothing about the answers, so it is no point for the other one. But who fails
  // jobs that the other can do isn't better either
  const enough = (wins: number, against: number) => wins >= (winsNeeded(wins + against) ?? Infinity);
  const jobs = (wins: number, losses: number) => `${wins} ${wins === 1 ? "job" : "jobs"} to ${losses}`;
  const said =
    enough(won, lost + mineFailed)
      ? `${a} is better than ${b}: ${jobs(won, lost)}`
      : enough(lost, won + theirsFailed)
        ? `${b} is better than ${a}: ${jobs(lost, won)}`
        : `no clear winner yet between ${a} and ${b}: ${jobs(won, lost)}`;
  return [
    `${said}${same > 0 ? `, and ${same} the same` : ""}.`,
    ...failures,
    unlike > 0 && `${count(unlike)} left out, because the two thought different amounts.`,
  ]
    .filter(Boolean)
    .join(" ");
}
