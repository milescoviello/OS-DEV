use js::{Engine, NoHost};

const MEMORY: usize = 16 << 20;

#[track_caller]
fn check(script: &str, expected: &str) {
    let outcome = Engine::new(NoHost, MEMORY).run(script.as_bytes(), 1 << 20);
    assert_eq!(String::from_utf8_lossy(&outcome.output).trim_end(), expected, "{script}");
}

#[test]
fn assignments_do_not_happen_after_an_error() {
    check("var x = 1; try { x = (() => { throw 2 })(); } catch (e) {} print(x);", "1");
}

#[test]
fn targets_are_evaluated_once() {
    check("var a = [1, 2, 3], i = 0; a[i++] += 10; print(a, i);", "11,2,3 1");
}

#[test]
fn an_undefined_argument_takes_the_default() {
    check("function f(a = 5) { return a; } print(f(undefined));", "5");
}

#[test]
fn arguments_work_inside_a_loop() {
    check("function f() { for (var i = 0; i < 1; i++) { print(arguments.length); } } f(1, 2);", "2");
}

#[test]
fn strings_keep_nul_bytes() {
    check("var s = 'a' + String.fromCharCode(0) + 'b'; print(s.length);", "3");
}

#[test]
fn long_lists_are_complete() {
    let numbers = vec!["1"; 3000].join(",");
    check(&format!("print([{numbers}].length);"), "3000");
    check(&format!("function f() {{ return arguments.length; }} print(f({numbers}));"), "3000");
    check(&format!("{} print('end');", ";".repeat(5000) + &"var x = 1;".repeat(2000)), "end");
}

#[test]
fn long_json_is_complete() {
    check("print(JSON.stringify('x'.repeat(50000)).length);", "50002");
}

#[test]
fn a_loop_without_a_declaration_uses_the_outer_variable() {
    check("var x; for (x of [1, 2]) {} print(x);", "2");
    check("for (var k in {a: 1, b: 2}) {} print(k);", "b");
}

#[test]
fn methods_called_by_key_get_their_object() {
    check("var o = {n: 3, get: function () { return this.n; }}, k = 'get'; print(o[k]());", "3");
    check("var a = [1]; a['push'](2); print(a);", "1,2");
}

#[test]
fn optional_calls_do_not_evaluate_their_arguments() {
    check("var n = 0, o = null; o?.f(n++); print(n);", "0");
}

#[test]
fn large_numbers_have_real_digits() {
    check("print((1e21).toFixed(2), (1e20).toString(16));", "1e+21 56bc75e2d63100000");
}

#[test]
fn a_class_without_a_constructor_passes_its_arguments_on() {
    check("class E extends Error {} var e = new E('gone'); print(e.message, e instanceof Error);", "gone true");
}

#[test]
fn names_inside_a_class_or_an_expression_stay_there() {
    check("class A { static run() {} } print(typeof run);", "undefined");
    check("var f = function g() { return typeof g; }; print(f(), typeof g);", "function undefined");
}

#[test]
fn only_nan_is_nan() {
    check("print(Number.isNaN('a'), isNaN('a'));", "false true");
}

#[test]
fn timers_set_by_an_event_handler_run() {
    let mut engine = Engine::new(NoHost, MEMORY);
    let page = b"document.getElementById('go').addEventListener('click', () => { setTimeout(() => print('later')); });";
    assert!(!engine.load(page, 100).failed);
    assert_eq!(engine.fire(b"go", b"click", 100).map(|outcome| outcome.output), Some(b"later\n".to_vec()));
    assert!(engine.fire(b"stop", b"click", 100).is_none());
}
