// Markdown of this repository is never wrapped: a paragraph, a list item or
// a line of a quote is one line, however long it gets. MD013 is off so that no
// column is a limit, and this rule holds the other way round, where a text was
// wrapped at one.
//
// markdownlint-cli loads custom rules from the command line only:
//
//   npx markdownlint-cli -r .markdownlint-rules README.md docs
//
// Fenced code, tables, HTML blocks and headings are not paragraphs and are
// left as they are.

"use strict";

module.exports = {
  names: ["one-line-paragraph"],
  description: "A paragraph runs on one line",
  tags: ["paragraph", "line_length"],
  function: function oneLineParagraph(params, onError) {
    const tokens = params.tokens;
    for (const [index, token] of tokens.entries()) {
      if (token.type !== "paragraph_open" || !token.map) {
        continue;
      }
      const [start, end] = token.map;
      if (end - start > 1) {
        const inline = tokens[index + 1];
        onError({
          lineNumber: start + 2,
          detail: `Expected: 1; Actual: ${end - start}`,
          context: inline.content.replace(/\n/g, "⏎").slice(0, 60),
        });
      }
    }
  },
};
