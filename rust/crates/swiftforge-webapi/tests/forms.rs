//! Form submission: encoding, target, and the POST refusal.

use swiftforge_webapi::WebContext;

fn ctx_with(html: &str) -> &'static WebContext {
    let dom = std::rc::Rc::new(std::cell::RefCell::new(swiftforge_html::parse(html)));
    Box::leak(Box::new(WebContext::new_with_dom(dom)))
}

fn pending(ctx: &WebContext) -> Option<String> {
    ctx.state
        .pending_navigation
        .borrow()
        .as_ref()
        .map(|n| n.url.clone())
}

fn submit(ctx: &'static WebContext, script: &str) -> swiftforge_js::Value {
    let mut interp = swiftforge_js::Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    ctx.set_page_url("https://site.test/page.html".to_string());
    let prog = swiftforge_js::parse(script).unwrap();
    interp.run(&prog).unwrap()
}

#[test]
fn a_get_form_encodes_its_successful_controls() {
    let ctx = ctx_with(
        "<form action='/search'>\
           <input name='q' value='hello world'>\
           <input name='n' value='a&b'>\
           <input type='submit' value='Go'>\
           <input name='off' disabled value='x'>\
           <input value='nameless'>\
           <input type='checkbox' name='c' value='yes'>\
           <input type='checkbox' name='d' checked>\
         </form>",
    );
    submit(ctx, "document.getElementsByTagName('form')[0].submit()");
    assert_eq!(
        pending(ctx),
        Some("https://site.test/search?q=hello+world&n=a%26b&d=on".to_string()),
        "a GET form replaces the action's query with its encoded controls"
    );
}

#[test]
fn a_get_form_without_action_goes_back_to_its_own_url() {
    let ctx = ctx_with("<form><input name='page' value='2'></form>");
    submit(ctx, "document.getElementsByTagName('form')[0].submit()");
    assert_eq!(
        pending(ctx),
        Some("https://site.test/page.html?page=2".to_string())
    );
}

#[test]
fn a_post_form_sends_its_encoding_as_the_body() {
    let ctx = ctx_with(
        "<form action='/login' method='post'><input name='user' value='me and you'></form>",
    );
    submit(ctx, "document.getElementsByTagName('form')[0].submit()");
    let request = ctx.state.pending_navigation.borrow().clone();
    let request = request.expect("a POST form must still ask the embedder to load it");
    assert_eq!(request.url, "https://site.test/login");
    assert_eq!(request.method, swiftforge_net::Method::Post);
    assert_eq!(
        request.body.as_deref(),
        Some("user=me+and+you"),
        "the body is the same encoding a GET would put in the query"
    );
}

#[test]
fn a_textarea_submits_the_value_that_value_reads() {
    // The `value` attribute is stale on purpose: a textarea's value is its text
    // content, so the form must send the text (and the edit), never the
    // attribute.
    let ctx = ctx_with(
        "<form action='/t'><textarea id='t' name='t' value='stale'>old</textarea></form>",
    );
    let node = {
        let d = ctx.state.dom.borrow();
        d.get_element_by_id(d.root(), "t").expect("textarea")
    };
    let mut dispatch = |_event: &str, _fields: &[(&str, &str)]| {};
    assert!(
        swiftforge_webapi::editing::apply_key(&ctx.state.dom, 0, node, "X", &mut dispatch),
        "the textarea must take the key"
    );
    let read = submit(ctx, "document.getElementById('t').value").to_string();
    assert_eq!(read, "oldX", ".value reads the text content and the edit");
    submit(ctx, "document.getElementsByTagName('form')[0].submit()");
    assert_eq!(
        pending(ctx),
        Some("https://site.test/t?t=oldX".to_string()),
        "the form sends the value .value reads, not the stale attribute"
    );
}

#[test]
fn a_select_sends_its_selected_option() {
    let ctx = ctx_with(
        "<form action='/x'>\
           <select name='s'><option value='a'>A</option><option value='b' selected>B</option></select>\
           <textarea name='t'>two words</textarea>\
         </form>",
    );
    submit(ctx, "document.getElementsByTagName('form')[0].submit()");
    assert_eq!(
        pending(ctx),
        Some("https://site.test/x?s=b&t=two+words".to_string())
    );
}

#[test]
fn form_submit_does_not_send_a_submit_button() {
    let ctx = ctx_with(
        "<form action='/x'><input type='submit' name='go' value='send'></form>",
    );
    submit(ctx, "document.getElementsByTagName('form')[0].submit()");
    assert_eq!(
        pending(ctx),
        Some("https://site.test/x".to_string()),
        "`form.submit()` presses no button, so no button is a successful control"
    );
}
