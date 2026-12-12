//! Annex B HTML-like comments. Browsers accept them in inline scripts, and
//! test262 reads `-->` at the start of a line as a comment, not as `-- >`.

use swiftforge_js_syntax::{parse, parse_module};

#[test]
fn an_html_comment_is_a_line_comment() {
    // The close comment starts the line, so the program is `var foo = [23];`.
    parse("var foo = [23]\n-->[0];\n").expect("an HTML close comment must parse");
    // The open comment may follow code on the same line.
    parse("var x = 1; <!-- a comment\nvar y = 2;\n").expect("an HTML open comment must parse");
    // Not at the start of a line, `-->` is still the `--` and `>` operators.
    parse("var a = 1; var b = 2; a-->b;\n").expect("`-->` after a name is two operators");
}

#[test]
fn an_html_comment_is_not_allowed_in_a_module() {
    assert!(parse_module("var x = 1; <!-- a comment\n").is_err());
}
