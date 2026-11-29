use swiftforge_js::parse;

fn main() {
    // Test destructuring - all cases
    let tests = vec![
        ("Object destructuring", r#"const {a, b} = obj;"#),
        ("Array destructuring", r#"const [a, b] = arr;"#),
        ("Object destructuring with defaults", r#"const {a = 1} = obj;"#),
        ("Array destructuring with defaults", r#"const [a = 1] = arr;"#),
        ("Rest in array destructuring", r#"const [a, ...rest] = arr;"#),
        ("Rest in object destructuring", r#"const {a, ...rest} = obj;"#),
        ("Optional chaining property", r#"obj?.prop"#),
        ("Optional chaining call", r#"obj?.()"#),
        ("Optional chaining computed", r#"arr?.[0]"#),
        ("Nullish coalescing", r#"a ?? b"#),
        ("Destructuring in function params", r#"function foo({x, y}) {}"#),
        ("Destructuring in arrow params", r#"const foo = ({x, y}) => {};"#),
        ("Nested object destructuring", r#"const {a: {b, c}} = obj;"#),
        ("Nested array destructuring", r#"const [a, [b, c]] = arr;"#),
        ("Destructuring with renaming", r#"const {a: b} = obj;"#),
        ("Destructuring with default and renaming", r#"const {a: b = 1} = obj;"#),
        ("Complex nested destructuring", r#"const {a: [b, {c}]} = obj;"#),
        ("Optional chaining in expression", r#"const x = obj?.prop?.nested"#),
        ("Optional chaining with call", r#"obj?.method?.()"#),
        ("Nullish coalescing with destructuring", r#"const x = a ?? {b: 1}"#),
        ("Function params with defaults", r#"function foo({x = 1, y = 2} = {}) {}"#),
        ("Arrow params with defaults", r#"const foo = ({x = 1, y = 2} = {}) => {};"#),
        ("Spread in object literal", r#"const x = {...obj, a: 1}"#),
        ("Spread in array literal", r#"const x = [...arr, 1]"#),
        ("Function params with rest", r#"function foo(a, ...rest) {}"#),
        ("Arrow params with rest", r#"const foo = (a, ...rest) => {};"#),
        ("Function params with defaults", r#"function foo(x = 1, y = 2) {}"#),
        ("Arrow params with defaults", r#"const foo = (x = 1, y = 2) => {};"#),
        ("Function params destructuring with defaults", r#"function foo({x = 1, y = 2} = {}) {}"#),
        ("Arrow params destructuring with defaults", r#"const foo = ({x = 1, y = 2} = {}) => {};"#),
        ("Function params array destructuring", r#"function foo([a, b]) {}"#),
        ("Arrow params array destructuring", r#"const foo = ([a, b]) => {};"#),
        ("Mixed params", r#"function foo(a, {b, c}, ...rest) {}"#),
    ];
    
    for (name, code) in tests {
        match parse(code) {
            Ok(_) => println!("✓ {name}: PARSED OK"),
            Err(e) => println!("✗ {name}: PARSE ERROR: {e}"),
        }
    }
}
