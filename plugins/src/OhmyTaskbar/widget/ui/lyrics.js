// Pure function, no DOM (spec 5.1 / 5.6: the only place that picks current/next line).

/**
 * @param {{t:number,text:string}[]} lines  ascending by t
 * @param {number} posSec
 * @returns {{current: string|null, next: string|null}}
 *   current = last line with t <= posSec (null before the first line, or with no lines);
 *   next    = the line after current (the first line when current is null; null after the last).
 */
export function pick(lines, posSec) {
  let n = 0;
  while (n < lines.length && lines[n].t <= posSec) n++;
  return { current: n ? lines[n - 1].text : null, next: n < lines.length ? lines[n].text : null };
}
