# JavaScript support matrix

Status: a self-built, single-threaded **tree-walking interpreter** — not a
conformance claim. Every row below was checked against the implementation and
against a test that exercises it:

- ✅ — implemented, and a named test exercises it.
- ⚠️ — implemented (or partly), but **no dedicated test**; the note names the
  implementation and, where relevant, the probe that happens to use it.
- ❌ — not implemented, or a stub that does not behave.

Tests live in `swiftforge-js/tests/`, `swiftforge-webapi/tests/` and
`swiftforge-page/tests/`. Gaps are documented, never faked.

## Language

| Feature | Status | Notes |
|---|---|---|
| Numbers, strings, booleans, `null`, `undefined` | ✅ | `tests/js.rs::arithmetic`, `strings_and_equality` |
| Arithmetic, comparison, logical operators, `??`, logical assignment | ✅ | `tests/js.rs::arithmetic`, `ternary_and_logical`; `tests/nullish.rs::only_null_and_undefined_fall_through`; `tests/logical_assign.rs::logical_assign_or_persists` |
| Bitwise operators, including `>>>` | ✅ | Operands go through JS's ToInt32, not Rust's saturating casts (`to_int32`/`shift_count` in `value.rs`), which the tests pin down: `tests/bitwise.rs::left_shift_wraps_into_int32` (`1 << 31` is the sign bit, the count is taken modulo 32), `right_shifts_differ_on_the_sign_bit` (`>>` keeps the sign, `-1 >>> 0` is 2^32 − 1), `and_or_xor_not_use_int32`, `operands_wrap_into_int32` (2^32 becomes −1 through `|`, 2^31 through `>>`, fractions truncate), `bitwise_assignment_persists` (`|=`, `&=`, `<<=`, `>>>=`) |
| Compound assignment (`+=`, `*=`, …) | ✅ | `tests/compound_assign.rs::adds_numbers_and_concatenates_strings` (`+=` is `+`, so a string on either side concatenates), `subtraction_multiplication_division_modulo_and_power` (`-=`, `*=`, `/=`, `%=` keeping the dividend's sign, `**=`), `the_expression_evaluates_to_the_new_value`, `member_targets_are_assigned_back` (`o.n`, `o['s']`, `a[1]`), `the_right_hand_side_runs_once`, `a_member_target_is_resolved_once` (a member target's object expression and computed key are evaluated once, before the right-hand side, through `resolve_target`/`read_target`/`write_target` in `runtime/eval.rs`, which `++`/`--` reuse); `||=`/`&&=`/`??=` in `tests/logical_assign.rs` and `tests/nullish.rs` |
| `let` / `const` / `var`, hoisting, block scope | ✅ | `tests/for_let_scope.rs::let_for_init_does_not_shadow_param`; `tests/var_hoist.rs::nested_var_does_not_clobber_outer_function` |
| Functions, closures, recursion | ✅ | `tests/js.rs::functions_and_closures`, `recursion` |
| Call-depth guard | ✅ | `MAX_DEPTH = 256` in `runtime.rs`; `tests/stack_guard.rs::unbounded_recursion_errors_instead_of_overflowing` |
| Arrow functions | ✅ | `tests/m4.rs::arrow_functions` |
| Lexical `this` in arrows vs dynamic `this` in function expressions | ⚠️ | Implemented in `runtime/calls.rs`; no dedicated test |
| `class` with constructor, methods, getters, `static` members | ✅ | `tests/getter_scope.rs::class_getter`; `tests/m4.rs::static_class_members_are_attached_to_the_constructor` |
| `extends` / `super` | ⚠️ | Desugared in `parser/class.rs`; no dedicated test |
| Private `#fields` | ⚠️ | Lexed (`lexer.rs::lex_private_ident`) and parsed; no test |
| Static blocks | ⚠️ | Folded into the constructor's body by `parser/class.rs`; no test |
| Generators / `yield` | ⚠️ | Generator syntax parses (`parser/postfix.rs`, `parser/class.rs`) and `yield` has an AST node (`ast.rs`); no execution test, and no `yield` evaluation was found in `runtime/exec.rs` |
| `if` / `else`, `while`, `do-while` | ✅ | `while` by `tests/js.rs::control_flow`; `do-while` + `break` by `tests/control_flow.rs::break_escapes_try_block`, `labeled_break_escapes_try_in_do_while`; both branches and `else if` chains by `tests/control_flow.rs::else_branch_runs_when_the_test_is_false`, `else_if_chain_takes_the_first_true_branch` |
| `switch` | ⚠️ | Parsed (`parser/stmt.rs`); it appears only in the keyword-list test, never executed |
| Labels, `break` / `continue label` | ✅ | `tests/labeled_break.rs::labeled_break_out_of_nested_loops`, `labeled_continue_targets_outer_loop` |
| `try`/`catch`/`finally`, `throw`, `Error` | ✅ | `tests/control_flow.rs::thrown_error_still_reaches_catch_after_break_change` (throw), `finally_break_overrides_pending_completion` (`finally`), `break_from_catch_block_reaches_loop` (`catch`); `tests/error_stack.rs::error_has_stack_string` |
| Object/array literals, member access, methods | ✅ | `tests/js.rs::arrays_and_objects`; `tests/m4.rs::keywords_are_valid_property_names` |
| Member access on a `null`/`undefined` base | ✅ | `tests/js.rs::member_access_on_a_nullish_base_is_lenient`: `a.b`, `a.b.c` and `a[0]` on a nullish base yield `undefined`. Deliberate deviation — JS throws a `TypeError` — because member access is lenient in `runtime/member.rs` |
| Computed keys | ⚠️ | Exercises only in destructuring (`tests/m4.rs::new_target_and_computed_destructuring_parse`); no test evaluates `{[k]: 1}` |
| Template literals | ✅ | `tests/m4.rs::template_literals` |
| Tagged templates | ⚠️ | Modeled as `tag(template)` in `parser/postfix.rs`; no test |
| Destructuring (declarations, assignment, defaults, rest) | ⚠️ | Assignment, renaming, defaults and nesting are asserted (`tests/m4.rs::destructuring_assignment_expression`); **`...rest` in a pattern and declarations are not tested** (`tests/js.rs::parse_speedometer_issues` only parses) |
| Default parameters | ⚠️ | `apply_optional_binding_default` in `parser/stmt.rs`; defaults are tested only through destructuring |
| Spread / rest | ⚠️ | `Spread`/`Rest` in the parser and runtime; no dedicated test |
| `new`, `new.target`, `typeof`, `delete`, comma | ✅ | `tests/js.rs::new_object`; `tests/m4.rs::new_target_and_computed_destructuring_parse`; `typeof` in `tests/m4.rs::static_class_members_are_attached_to_the_constructor`; `tests/m4.rs::object_property_order_is_insertion_order` (delete); `tests/logical_assign.rs::comma_return_object_literal` |
| `void` | ✅ | `tests/js.rs::void_yields_undefined_and_still_evaluates_its_operand` (`void 0` is `undefined`, `typeof void 0` is `"undefined"`, and the operand still runs) |
| `instanceof` | ⚠️ | Only in the keyword list; no behavioural test |
| `in` operator | ✅ | `tests/js.rs::in_operator_checks_membership` (`'a' in {a: 1}`, a numeric key converted to a property key, array indices and `length` checked in `value.rs` on top of `Object::has_own`). Own properties only — no prototype-chain walk — and a non-object right operand is `false` instead of a TypeError |
| Optional chaining `?.` and optional call `?.(...args)` | ✅ | `tests/js.rs::optional_chaining_short_circuits`: `o?.a?.b`, a null or undefined base (`?.a`, `?.[0]`), a missing property and `f?.()` returning `undefined`, `o.f?.(1)` calling, and a short-circuited call not evaluating its arguments. `a?.b.c` is `undefined` both for a nullish base and for a missing middle link |
| `for…in` | ✅ | `tests/m4.rs::object_property_order_is_insertion_order` |
| `for…of` | ✅ | `tests/zz_interop.rs::interop_helper_copies_via_getters` |
| ES modules (`import`/`export`, default/named/namespace) | ✅ | `tests/m4.rs::es_module_import`, `default_export_import`; `swiftforge-page/tests/modules.rs::external_module_runs_and_imports` |
| Dynamic `import()` | ⚠️ | Implemented in `runtime/modules.rs`; exercised only by the Croissant probe, which skips without its fixtures |
| `Promise`, microtasks, `then`/`catch` | ✅ | `tests/m4.rs::promise_then_runs`, `promise_chain_order`, `promise_catch` |
| `Promise.allSettled` / `Promise.any` | ✅ | `tests/m4.rs::promise_all_settled`, `promise_any` |
| `Promise.all` / `Promise.race` | ⚠️ | Implemented; no dedicated test (`Promise.race` is used by the Speedometer harness, which skips without `/tmp/speedo`) |
| `async` / `await` | ⚠️ | `tests/m4.rs::await_fulfilled` awaits an already-fulfilled value; `swiftforge-webapi/tests/primitives.rs::await_pumps_raf_to_settlement` covers pumping, which is not a resumable continuation |
| `Function` constructor / `new Function` | ✅ | `tests/m4.rs::function_constructor_basic` |
| Getters/setters and the descriptor API | ⚠️ | Accessors tested (`tests/getter_scope.rs`, `tests/zz_interop.rs::get_own_property_descriptor_reports_accessor`); `Object.defineProperty` itself is not |

## Built-ins

| Area | Status | Notes |
|---|---|---|
| `Object.keys`, `entries`, `hasOwnProperty` | ✅ | `tests/m4.rs::object_keys_basic`, `object_entries`; `hasOwnProperty` in `tests/m4.rs::function_to_string_and_object_proto_methods` |
| `Object.groupBy` | ⚠️ | `tests/m4.rs::object_groupby_basic` runs it but asserts nothing ("can't easily inspect object") |
| `Object.values`, `assign`, `create`, `freeze`, `fromEntries`, `propertyIsEnumerable` | ✅ | `tests/js.rs::object_statics_copy_and_inspect` (`values`, `assign` writing into and returning its target, `create` with an inherited property that `hasOwnProperty` reports as not own, `fromEntries`, `propertyIsEnumerable`). `freeze` is enforced (`Object::frozen` in `value.rs`): property and element writes and `delete` are silently ignored — sloppy mode, no `TypeError` — and `Object.isFrozen` reports the flag (`tests/js.rs::freeze_blocks_writes_and_is_reported_by_is_frozen`). Still permissive: `preventExtensions`/`seal`/`isSealed`/`isExtensible` |
| `Object.getOwnPropertyDescriptor` | ✅ | `tests/zz_interop.rs::get_own_property_descriptor_reports_accessor` |
| `Object.getOwnPropertyNames` | ⚠️ | Implemented in `runtime/builtins/object.rs`; no dedicated test |
| `Array`: push/pop, shift/unshift, at, flat, fill, findIndex, findLast, toSorted, `Array.from` | ✅ | `tests/m4.rs::array_push_pop`, `array_shift_and_unshift`, `hasown_and_at_basic`, `array_flat`, `array_fill`, `array_find_index`, `findlast_basic`, `tosorted_basic`; `Array.from` in `tests/m4.rs::urlsearchparams_keys_values_entries` |
| `Array.isArray` | ✅ | `tests/js.rs::array_is_array` (`true` for arrays, `false` for an object, a string, a missing argument and an array-like) |
| `Array`: map/filter/reduce/forEach/some/every/sort/slice/join/splice | ⚠️ | Implemented in `runtime/member.rs`; no JS test (the only `forEach` test is `URLSearchParams.forEach`) |
| `Array.of` | ❌ | Not registered as a global method |
| `String`: padStart/padEnd, repeat, matchAll, match, charCodeAt | ✅ | `tests/m4.rs::string_pad`, `string_repeat`, `string_match_all`, `str_match_basic`, `string_char_code_at` |
| `String.codePointAt` | ✅ | `tests/js.rs::string_code_point_at` (`'A'` → 65, `'€'` → 8364, an index past the end → `undefined`). Indexes count Unicode scalar values, not UTF-16 units |
| `String`: startsWith, trimEnd, substr, fromCharCode | ✅ | `tests/js.rs::string_methods_and_from_char_code` (`startsWith` true/false, `trimEnd`, `substr(1, 3)`, `String.fromCharCode(65, 66)`). `startsWith`/`endsWith`/`includes` ignore a position argument; `fromCharCode` maps an out-of-range code unit to U+FFFD |
| `Number` statics, `parseInt`/`parseFloat`, `isNaN`/`isFinite` | ✅ | `tests/m4.rs::number_statics` |
| `Math` | ✅ | `tests/m4.rs::math_builtins`, `math_more`; `tests/math_constants.rs` |
| `JSON.stringify` | ✅ | `tests/m4.rs::json_stringify_object` |
| `JSON.parse` | ✅ | `tests/js.rs::json_parse_reads_values` (object, array, string, boolean and `null` values, whitespace and nesting, a round trip through `JSON.stringify`). `runtime/json.rs` is minimal: malformed input yields `null` instead of a `SyntaxError` and there is no reviver argument |
| `Date` | ⚠️ | Statics tested (`tests/m4.rs::date_statics_and_string_concat`); instance getters/`toISOString` exist in `runtime/dates.rs` but are untested, and there is no timezone database |
| `RegExp` | ⚠️ | Literals, `exec`/`test` tested (`tests/m4.rs::regexp_exec_and_test`); groups, lookaround and `replace` with a callback are implemented but untested; no backreferences or Unicode property classes |
| `Map` / `Set` | ✅ | `tests/js.rs::map_and_set_store_values`: `new Map([[k, v]])`, `set`/`get`/`has`/`delete` (returns a boolean), `keys`/`values`/`entries`, `new Set([…])` deduping, `add`/`has`/`delete`, live `size` (an accessor in `runtime/builtins/collections.rs` and `sets.rs`, not a snapshot), and `set`/`add` returning the collection so calls chain. Limits: `keys`/`values`/`entries` return arrays instead of iterators, and `instanceof Map`/`Set` is not recognised |
| `WeakMap` / `WeakSet` | ❌ | Stubs in `swiftforge-webapi/src/context/install.rs`: `has()` always false, `get()` undefined, nothing is stored |
| `Symbol` | ⚠️ | Implemented in `runtime/builtins/install.rs`; no test (`Symbol.for` included) |
| `Proxy` / `Reflect` | ❌ | `Proxy` is a passthrough with no traps; `Reflect` is an empty object with no methods (`context/install.rs`) |
| Typed arrays, `ArrayBuffer`, `DataView` | ⚠️ | Constructors and basic element access in `runtime/builtins/object.rs`; only `Uint8Array` is registered; no test |
| `TextEncoder` | ✅ | `tests/m4.rs::text_encoder` |
| `TextDecoder` | ⚠️ | Implemented; no test mentions it |
| `atob` / `btoa`, `encodeURI`/`decodeURI` | ✅ | `tests/js.rs::atob_btoa_and_uri_codecs` (`btoa('hi')` is `aGk=`, `atob` back, `encodeURIComponent` escaping, `decodeURIComponent`, and an `encodeURI`/`decodeURI` round trip). `atob` decodes with a lossy UTF-8 conversion instead of validating the input |
| `structuredClone`, `queueMicrotask` | ✅ | `tests/m4.rs::structured_clone`, `queue_microtask` |
| `requestIdleCallback` | ⚠️ | Runs the callback immediately; no test |
| `crypto.randomUUID` | ✅ | `tests/m4.rs::crypto_random_uuid` |
| `Intl.Collator` / `NumberFormat` / `DateTimeFormat` | ❌ | Empty stubs |
| `URL` / `URLSearchParams` | ✅ | `tests/m4.rs::url_and_urlsearchparams_basic`, `urlsearchparams_keys_values_entries`, `urlsearchparams_accepts_a_record`, `urlsearchparams_append_set_delete_and_for_each` |
| `BigInt`, `WeakRef`, `FinalizationRegistry`, `SharedArrayBuffer`, `Atomics`, `WebAssembly` | ❌ | Not present |
| `eval` of arbitrary source | ❌ | No `eval` global; modules are evaluated from registered sources |

## Host objects (Web API)

Implemented in `swiftforge-webapi`; see `docs/standards/html.md` and the
`swiftforge-webapi/tests/` files for the exact surface.

| API | Status | Notes |
|---|---|---|
| `document`, `window` | ⚠️ | `document` is proven by `webapi.rs::query_selector_on_document`; `window` only appears as a listener target (`primitives.rs::domcontentloaded_fires` registers a handler but never dispatches the event); no test proves `window.document` |
| `globalThis`, `self`, `top`, `parent` | ⚠️ | Defined in `context/install.rs`; no test |
| `document.querySelector(All)`, `getElementById`, `createElement` | ✅ | `webapi.rs::query_selector_on_document`, `query_selector_on_element`, `query_selector_all_on_document`, `create_and_append_element`; `primitives.rs::query_selector_works` |
| `createTextNode`, `createDocumentFragment` | ⚠️ | Implemented in `dom/handle.rs`; no test |
| Element attributes, `classList`, `dataset` (read-only) | ✅ | `webapi.rs::element_get_set_attribute`, `element_classlist_methods` (`has` true then false after removal), `element_dataset` |
| `style` (`setProperty`, properties) | ⚠️ | `webapi.rs::element_style_property` only asserts `typeof el.style.setProperty === "function"`; no test stores a declaration through it |
| `innerHTML` (through the HTML parser) | ✅ | `webapi.rs::query_selector_on_shadow_root`, `shadow_root_query_selector_after_mutation` |
| `outerHTML` | ⚠️ | Implemented (`dom/serialize.rs`); no test |
| Events: `addEventListener`/`removeEventListener`/`dispatchEvent`, bubbling | ✅ | `primitives.rs::event_bubbling_to_ancestor`, `remove_event_listener_removes_handler`, `per_node_dispatch_runs_handler` |
| Event capture phase, `event.target`/`currentTarget`, `CustomEvent` | ⚠️ | Dispatch is bubbling-only (`event.rs` has no capture handling); `event.target`/`currentTarget` and `CustomEvent` have no test |
| `setTimeout`, `requestAnimationFrame` | ✅ | `webapi.rs::timers_fire_in_order`; `primitives.rs::await_pumps_raf_to_settlement` (the rAF callback runs and settles a promise) |
| `setInterval`, `clearTimeout`/`clearInterval`, `cancelAnimationFrame` | ⚠️ | Implemented (`timers.rs`, `context/install.rs`); no test |
| `fetch` with methods, body, headers, CORS + preflight, CSP `connect-src`, mixed-content and referrer checks | ✅ | `fetch_origin.rs`, `fetch_preflight.rs`, `fetch_request_headers.rs`, `fetch_connect_src.rs`, `fetch_mixed.rs`, `fetch_referrer_policy.rs` |
| `Headers`, `Response` | ⚠️ | Implemented in `runtime/builtins/headers.rs` and `install.rs`; no dedicated test |
| `XMLHttpRequest` | ⚠️ | Synchronous stub (status 200, empty body) in `context/install.rs`; no test |
| `localStorage` / `sessionStorage` | ✅ | `storage_origin.rs`, `storage_quota.rs` (5 MiB per origin per area, quota errors) |
| `history.pushState`/`replaceState` | ✅ | `swiftforge-page/tests/history_api.rs`; `back`/`forward`/`go` are inert (session history belongs to the embedder) |
| `location` (`href`, `pathname`, `search`, `hash`, `assign`/`replace`/`reload`) | ✅ | `primitives.rs::document_location_exists`, `assigning_location_href_asks_to_navigate`; `swiftforge-page/tests/navigation.rs::a_script_assignment_to_location_asks_for_a_navigation` |
| `console` (`log`/`error`/`warn`/`info`/`debug`) | ✅ | `tests/js.rs::console_log_captured` |
| `MutationObserver` | ✅ | `mutation_observer.rs` (30+ tests) |
| `attachShadow`, `shadowRoot` | ✅ | `webapi.rs::query_selector_on_shadow_root`, `shadow_root_query_selector_after_mutation` |
| `customElements` | ⚠️ | Registered in `context/install.rs`; no test (Speedometer WebComponents is a probe that skips) |
| `template.content`, `importNode`, `createTreeWalker` | ⚠️ | Implemented; no test (`importNode` appears only in a comment) |
| `DOMParser` | ✅ | `cross_document.rs` (`replace_children_adopts_nodes_from_another_document`, `append_adopts_a_foreign_node`) |
| `AbortController`/`AbortSignal` | ⚠️ | Implemented in `context/install.rs`; no test |
| `navigator` | ⚠️ | Minimal object in `context/install.rs`; no test |
| `matchMedia` | ⚠️ | Returns a stub list (`matches:false`); no test |
| `performance.now` | ⚠️ | Real wall clock (`context/install.rs`); no test |
| `jQuery`/`$` | ⚠️ | Minimal stub (chainable no-ops, `$(fn)` ready); only `typeof jQuery` is tested (`primitives.rs`) |
| `Selection`/`Range`/`getSelection`/`selectionStart`, `contenteditable` | ❌ | Absent |
| `Canvas`/`WebGL`, `WebSocket`, `Worker`, `IndexedDB`, `ServiceWorker`, media elements | ❌ | Absent |

## Execution model

- Single-threaded; timers use a virtual clock that advances with rAF frames
  (`timers.rs` adds 16 ms per frame; covered by
  `primitives.rs::raf_runs_with_controllable_clock`) and drains after the
  initial script. `performance.now()` is real wall-clock time.
- `await` on a pending promise pumps timers/rAF/microtasks until settlement
  (`primitives.rs::await_pumps_raf_to_settlement`).
- **No garbage collector**: values are reference-counted in an arena; cycles
  are not collected, so long-running pages grow.
- **No bytecode VM, no JIT**; an inline cache and a profiler exist and are
  tested (`tests/m9.rs::ic_miss_then_hit`, `profiler_counts_work`).
- No site isolation inside the renderer; the process boundary is described in
  ADR 0010.

## Reproducing

```sh
cargo test -p swiftforge-js
cargo test -p swiftforge-webapi
cargo test -p swiftforge-page
```
