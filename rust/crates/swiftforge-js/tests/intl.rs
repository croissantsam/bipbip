//! `Intl.DateTimeFormat` with a real `timeZone`, and the locale tables behind
//! it.
//!
//! Why: a page that formats a date for its reader asks for a zone and a
//! language, and a wrong zone shifts the day, the weekday or the hour — a
//! result no other test would catch.

use swiftforge_js::{Context, Interpreter, Value};

struct NoCtx;

impl Context for NoCtx {
    fn get_global(&self, _name: &str) -> Option<Value> {
        None
    }
    fn get_prop(&self, _object: &Value, _key: &str) -> Option<Value> {
        None
    }
    fn set_prop(&self, _object: &Value, _key: &str, _value: Value) -> bool {
        false
    }
    fn call_method(
        &self,
        _this: &Value,
        _method: &str,
        _args: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        None
    }
}

fn interpreter() -> Interpreter<'static> {
    let ctx: &'static NoCtx = Box::leak(Box::new(NoCtx));
    Interpreter::new(ctx)
}

fn text(src: &str) -> String {
    let mut interp = interpreter();
    let prog = swiftforge_js::parse(src).expect("parse");
    interp.run(&prog).expect("run").to_string()
}

#[test]
fn a_tokyo_date_formats_in_its_zone_and_its_own_language() {
    // 2024-01-15T03:30Z is 12:30 on Monday 15 January in Tokyo: the day, the
    // weekday and the hour all move by +9, and the names are Japanese.
    assert_eq!(
        text(
            "new Intl.DateTimeFormat('ja-JP', { timeZone: 'Asia/Tokyo', \
               year: 'numeric', month: 'long', day: 'numeric', weekday: 'long', \
               hour: '2-digit', minute: '2-digit', hour12: false })\
             .format(Date.UTC(2024, 0, 15, 3, 30))"
        ),
        "2024年1月15日月曜日 12:30"
    );
}

#[test]
fn the_zone_daylight_rule_moves_the_hour() {
    // New York is UTC-5 in January and UTC-4 in July: the same wall-clock
    // instant must print a different hour, which a fixed offset cannot do.
    let january = text(
        "new Intl.DateTimeFormat('en-US', { timeZone: 'America/New_York', \
           hour: 'numeric', minute: '2-digit', hour12: false })\
         .format(Date.UTC(2024, 0, 15, 12, 0))",
    );
    let july = text(
        "new Intl.DateTimeFormat('en-US', { timeZone: 'America/New_York', \
           hour: 'numeric', minute: '2-digit', hour12: false })\
         .format(Date.UTC(2024, 6, 15, 12, 0))",
    );
    assert_eq!(january, "7:00");
    assert_eq!(july, "8:00");
}

#[test]
fn an_unknown_zone_is_rejected_instead_of_formatted_as_utc() {
    assert_eq!(
        text(
            "try { new Intl.DateTimeFormat('en', { timeZone: 'Mars/Olympus' }); 'no error' } \
             catch (e) { e instanceof RangeError ? 'RangeError' : 'other' }"
        ),
        "RangeError"
    );
}

#[test]
fn resolved_options_report_the_zone_that_was_asked_for() {
    assert_eq!(
        text(
            "new Intl.DateTimeFormat('en-GB', { timeZone: 'Europe/London' })\
             .resolvedOptions().timeZone"
        ),
        "Europe/London"
    );
}
