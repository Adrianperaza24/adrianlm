/**
 * In-house fuzzy filename matcher for the search panel (roadmap M2).
 *
 * A query matches a target when its characters appear in order
 * (case-insensitive subsequence). Among the possible alignments, dynamic
 * programming picks the best-scoring one, in the style of fzy:
 * - bonus for a match right after `/`, a word separator (`-`, `_`, space),
 *   a `.`, or at a lower→upper camelCase hump;
 * - bonus for consecutive matches;
 * - small penalty per skipped character.
 */

export interface FuzzyMatch {
  score: number;
  /** Indices into the target of each matched query character. */
  positions: number[];
}

const MIN = -Infinity;
/** Score for an exact (case-insensitive) match of the whole target. */
const EXACT = 1e6;

const GAP_LEADING = -0.005;
const GAP_TRAILING = -0.005;
const GAP_INNER = -0.01;
const MATCH_CONSECUTIVE = 1.0;
const MATCH_SLASH = 0.9;
const MATCH_WORD = 0.8;
const MATCH_CAPITAL = 0.7;
const MATCH_DOT = 0.6;

function isLower(c: string): boolean {
  return c !== c.toUpperCase() && c === c.toLowerCase();
}

function isUpper(c: string): boolean {
  return c !== c.toLowerCase() && c === c.toUpperCase();
}

function computeBonuses(target: string): Float64Array {
  const b = new Float64Array(target.length);
  let prev = "/";
  for (let i = 0; i < target.length; i++) {
    const c = target[i];
    if (prev === "/") b[i] = MATCH_SLASH;
    else if (prev === "-" || prev === "_" || prev === " ") b[i] = MATCH_WORD;
    else if (prev === ".") b[i] = MATCH_DOT;
    else if (isLower(prev) && isUpper(c)) b[i] = MATCH_CAPITAL;
    prev = c;
  }
  return b;
}

function isSubsequence(q: string, t: string): boolean {
  let j = 0;
  for (let i = 0; i < t.length && j < q.length; i++) {
    if (t[i] === q[j]) j++;
  }
  return j === q.length;
}

/** Best alignment of `query` in `target`, or null when it does not match. */
export function fuzzyMatch(query: string, target: string): FuzzyMatch | null {
  const n = query.length;
  const m = target.length;
  if (n === 0) return { score: 0, positions: [] };
  if (n > m) return null;

  const q = query.toLowerCase();
  const t = target.toLowerCase();
  if (!isSubsequence(q, t)) return null;
  if (q === t) return { score: EXACT, positions: Array.from({ length: n }, (_, i) => i) };

  const bonus = computeBonuses(target);
  // D[i][j]: best score with query[i] matched exactly at target[j].
  // M[i][j]: best score for query[0..=i] within target[0..=j].
  const D = Array.from({ length: n }, () => new Float64Array(m));
  const M = Array.from({ length: n }, () => new Float64Array(m));

  for (let i = 0; i < n; i++) {
    let prev = MIN;
    const gap = i === n - 1 ? GAP_TRAILING : GAP_INNER;
    for (let j = 0; j < m; j++) {
      if (q[i] === t[j]) {
        let score = MIN;
        if (i === 0) {
          score = j * GAP_LEADING + bonus[j];
        } else if (j > 0) {
          score = Math.max(M[i - 1][j - 1] + bonus[j], D[i - 1][j - 1] + MATCH_CONSECUTIVE);
        }
        D[i][j] = score;
        M[i][j] = prev = Math.max(score, prev + gap);
      } else {
        D[i][j] = MIN;
        M[i][j] = prev = prev + gap;
      }
    }
  }

  // Trace back the chosen positions, right to left.
  const positions = new Array<number>(n);
  let matchRequired = false;
  for (let i = n - 1, j = m - 1; i >= 0; i--) {
    for (; j >= 0; j--) {
      if (D[i][j] !== MIN && (matchRequired || D[i][j] === M[i][j])) {
        matchRequired = i > 0 && j > 0 && M[i][j] === D[i - 1][j - 1] + MATCH_CONSECUTIVE;
        positions[i] = j--;
        break;
      }
    }
  }

  return { score: M[n - 1][m - 1], positions };
}

// ── file ranking ───────────────────────────────────────────────────────────

export interface RankableFile {
  rel_path: string;
  name: string;
}

export interface RankedFile<T extends RankableFile> {
  entry: T;
  score: number;
  /** Matched indices into `entry.rel_path`, for highlighting. */
  positions: number[];
}

/** Added when the whole query matches inside the file name. */
const BASENAME_BONUS = 2;

/**
 * Scores one file: the better of a match on the whole relative path and a
 * match on the file name alone (plus a bonus). Null when neither matches.
 */
export function scoreFile<T extends RankableFile>(query: string, entry: T): RankedFile<T> | null {
  const path = fuzzyMatch(query, entry.rel_path);
  if (!path) return null;
  let best: RankedFile<T> = { entry, score: path.score, positions: path.positions };

  const base = fuzzyMatch(query, entry.name);
  if (base) {
    const offset = entry.rel_path.length - entry.name.length;
    const score = base.score + BASENAME_BONUS;
    if (score > best.score) {
      best = { entry, score, positions: base.positions.map((p) => p + offset) };
    }
  }
  return best;
}

/**
 * Ranks `entries` against `query`: best score first, then shorter path, then
 * alphabetical. An empty (or whitespace) query returns nothing.
 */
export function rankFiles<T extends RankableFile>(query: string, entries: readonly T[], limit: number): RankedFile<T>[] {
  const q = query.trim();
  if (!q) return [];
  const results: RankedFile<T>[] = [];
  for (const entry of entries) {
    const r = scoreFile(q, entry);
    if (r) results.push(r);
  }
  results.sort(
    (a, b) =>
      b.score - a.score ||
      a.entry.rel_path.length - b.entry.rel_path.length ||
      a.entry.rel_path.localeCompare(b.entry.rel_path),
  );
  return results.slice(0, limit);
}
