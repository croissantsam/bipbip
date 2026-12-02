//! Live probe: navigate to the real croissantlabs.com (needs network).
//! Ignored by default; run with:
//!   cargo test -p swiftforge-bench --test croissant_live -- --ignored --nocapture

use swiftforge_net::UreqFetcher;
use swiftforge_page::{navigate, Viewport};

#[test]
#[ignore]
fn croissant_live_renders() {
    std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(run_live)
        .unwrap()
        .join()
        .unwrap();
}

fn run_live() {
    let (mut page, report) =
        navigate(&UreqFetcher::new(), "https://www.croissantlabs.com/", Viewport { width: 1280.0, height: 900.0 })
            .expect("navigate");
    eprintln!("failed={} scripts={} modules={}", report.failed.len(), report.scripts, page.module_count());
    for e in report.failed.iter().take(10) { eprintln!("  FAIL: {e}"); }
    for _ in 0..200 { let _ = page.run_script("0"); }
    let _ = page.render();
    eprintln!("display_items={} text_runs={}", page.display_items(), page.text_runs().len());
    let mut texts: Vec<String> = page.text_runs().iter().map(|r| r.text.clone()).collect();
    texts.sort();
    texts.dedup();
    for t in texts.iter().take(40) { eprintln!("  TEXT {t:?}"); }
    eprintln!("router status = {}", page.eval_for_test("String(self.__TSR_ROUTER__?.stores?.status?.get())"));
    eprintln!("loc = {}", page.eval_for_test("self.__TSR_ROUTER__?.stores?.location?.get()?.href"));
    eprintln!("matches = {}", page.eval_for_test("JSON.stringify((self.__TSR_ROUTER__?.stores?.matches?.get()||[]).map(function(m){return {id:m.id,status:m.status,err:m.error?(m.error.message||m.error):null}}))"));
    eprintln!("matchRoutes(/en/contact) = {}", page.eval_for_test("JSON.stringify((self.__TSR_ROUTER__?.matchRoutes('/en/contact')||[]).map(function(m){return m.id}))"));
    let console = page.console_output();
    eprintln!("console ({}):", console.len());
    for m in console.iter().take(20) { eprintln!("  {m}"); }

    // Direct fetch probe (relative URL resolves against the live origin).
    let _ = page.eval_for_test("self.__fp='pending'; fetch('/assets/routes-C8Kec6lb.js').then(function(r){self.__fp='ok:'+r.status}, function(e){self.__fp='err:'+(e&&e.message||e)}); 'set'");
    for _ in 0..10 { let _ = page.run_script("0"); }
    eprintln!("direct fetch = {}", page.eval_for_test("self.__fp"));

    // Inspect the server-function fetch override used by the RPC.
    eprintln!("serverFns = {}", page.eval_for_test("(()=>{let s=self.__TSR_ROUTER__?.options?.serverFns; return s? JSON.stringify({keys:Object.keys(s), fetchType:typeof s.fetch}) : 'none'})()"));
    eprintln!("TSS_START = {}", page.eval_for_test("JSON.stringify(Object.keys(self.__TSS_START_OPTIONS__||{}))"));
    eprintln!("spread undefined = {}", page.eval_for_test("(()=>{var r; return JSON.stringify({iconNode:5, ...r})})()"));
    eprintln!("destructure undefined = {}", page.eval_for_test("(()=>{try{var {className, ...rest} = undefined; return JSON.stringify(rest)}catch(e){return 'THREW:'+(e&&e.message||e)}})()"));
    eprintln!("forwardRef type = {}", page.eval_for_test("typeof React.forwardRef"));
    let _ = page.eval_for_test("import('/assets/index-DOAXBSKl.js').then(function(m){var Icon=m.m('test',[['path',{d:'M0 0'}]]); self.__ic={type:typeof Icon, render:typeof Icon.render, to: String(Icon.$$typeof)};}).catch(function(e){self.__ic='err:'+(e&&e.message||e)}); 'set'");
    for _ in 0..10 { let _ = page.run_script("0"); }
    eprintln!("icon struct = {}", page.eval_for_test("JSON.stringify(self.__ic)"));
    eprintln!("html = {}", page.eval_for_test("document.body.innerHTML"));
    eprintln!("home matches = {}", page.eval_for_test("JSON.stringify((self.__TSR_ROUTER__?.stores?.matches?.get()||[]).map(function(m){return {id:m.id,status:m.status,ld:typeof m.loaderData}}))"));
    eprintln!("queryClient = {}", page.eval_for_test("(()=>{try{let qc=self.__TSR_ROUTER__?.options?.queryClient; return qc? 'has':'none'}catch(e){return 'err'}})()"));

}