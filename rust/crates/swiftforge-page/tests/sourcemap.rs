use swiftforge_page::sourcemap::SourceMap;
#[test]
fn parses_names_and_mappings() {
    // names: [createContext, render], mappings: one line, two segments.
    let json = r#"{"version":3,"names":["createContext","render"],"mappings":"AAAAA,CCACC"}"#;
    let sm = SourceMap::parse(json).expect("parse");
    assert_eq!(sm.names.len(), 2);
    // first segment (col 0) -> name 0 (createContext)
    assert_eq!(sm.original_name(0, 0), Some("createContext"));
}
