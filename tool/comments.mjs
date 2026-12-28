// Counts comment lines, for `limits.comments` of docs/spec/limits.md.
import { execFileSync } from "node:child_process";

const KINDS = {
  "*.rs": /^\/\/(?![/!])/,
  "*.mjs": /^\/\//,
  "*.html": /^\/\//,
  "*.sh": /^#(?!!)/,
};
export const CODE = Object.keys(KINDS);

const DIRECTIVE = /^(\/\/|\/\*|#) *(oxlint|eslint|shellcheck)\b/;
const DOCS = /^\/\/[/!]/;

export function count(text, kind) {
  const total = { comments: 0, code: 0 };
  let inside = false;
  for (const line of text.split("\n").map((l) => l.trim()).filter(Boolean)) {
    const opens = !inside && /^(\/\*|<!--)/.test(line);
    if (DIRECTIVE.test(line) || (kind === "*.rs" && DOCS.test(line))) continue;
    total[inside || opens || KINDS[kind].test(line) ? "comments" : "code"]++;
    if (inside || opens) inside = !/\*\/|-->/.test(line);
  }
  return total;
}

/** `where` is `--cached` for what is about to be committed, or a revision. */
export function comments(where = "--cached") {
  const all = CODE.map((kind) => {
    const args = ["grep", "-hI", "--no-color", "-e", "", where, "--", kind];
    return count(execFileSync("git", args, { encoding: "utf8", maxBuffer: 1 << 28 }), kind);
  });
  const sum = (what) => all.reduce((total, one) => total + one[what], 0);
  return { lines: sum("comments"), share: Number(((sum("comments") / sum("code")) * 100).toFixed(2)) };
}
