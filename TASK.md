# Task: Fix JS parser so real Speedometer bundles PARSE (no SyntaxError)

You are working in the SwiftForge browser engine (Rust). Your ONLY job is the
JavaScript **parser/lexer** in crate `swiftforge-js`. Edit ONLY these files:
- `rust/crates/swiftforge-js/src/parser.rs`
- `rust/crates/swiftforge-js/src/lexer.rs`
- `rust/crates/swiftforge-js/src/ast.rs`

Do NOT edit runtime.rs, value.rs, or any other crate. Other agents own those.

## Goal
The full Speedometer 3.1 suite is at `/tmp/speedo`. Several real, unmodified
framework bundles currently FAIL TO PARSE. Make them parse. A suite "parses"
when it no longer reports a `SyntaxError` from the engine (it may still fail
later at runtime — that is fine and owned by another agent).

## Known failing constructs (from the official runner)
Reproduce each with, e.g.:
`SF_SPEEDO_ONLY=TodoMVC-Vue cargo test -p swiftforge-bench --test speedometer_full -- --nocapture`
(the suite names are listed in `/tmp/speedo/resources/tests.mjs`).

1. TodoMVC-Vue -> `SyntaxError: expected property name after '.' ... token Identifier("toString")`
   (in `resources/todomvc/architecture-examples/vue/dist/js/chunk-vendors.b4ac9361.js`)
2. NewsSite-Next -> `unexpected token ... peek=LParen` (polyfills bundle)
3. NewsSite-Nuxt -> `expected ')' after destructured arrow param ... token Comma`
4. Editor-CodeMirror -> `unexpected token ... peek=Comma` (line 32)
5. Editor-TipTap -> `expected '(' ... token From` (line 15391) — likely `from` used as a
   property/identifier name, or `import`/`export` edge case.
6. Charts-observable-plot -> `expected ')' after destructured arrow param ... token Comma`
7. Charts-chartjs -> `expected identifier in declaration ... token Assign`
   (likely destructuring with default, e.g. `const {a = 1} = x` or `[a = 1]`).
8. React-Stockcharts-SVG -> `expected property name after '.' ... token Colon`

## Method
- For each, open the cited file at the cited offset/line and inspect the exact
  source text around the error. Determine the real JS grammar construct.
- Implement general, standards-correct parser support (NOT a special case for
  Speedometer or a URL). Examples of likely gaps: arrow functions with
  destructured/default parameters mixing commas; `from`/`as`/`of` as identifier
  or property names; trailing commas; numeric property access like `1..toString`
  or `x?.toString`; destructuring declarations with defaults; object spread with
  colons; optional-chaining + conditional ambiguities.
- Add a small unit test in `swiftforge-js` for each construct you fix.
- After each fix, re-run the targeted suite and confirm the SyntaxError is gone.

## Done criteria
- `cargo test -p swiftforge-js` passes.
- The 8 suites above no longer emit a parser `SyntaxError` (verify with the
  targeted commands). Runtime errors are acceptable/expected.
- Commit your work on this branch:
  `git add -A && git commit -m "parser: support modern bundle syntax"`.
- Write a short summary to `PARSER_NOTES.md` listing each construct fixed and
  the file/offset it unblocked.

Work autonomously. Run commands. Do not ask questions.