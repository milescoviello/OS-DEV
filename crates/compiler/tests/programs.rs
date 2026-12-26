#![allow(clippy::unwrap_used)]

use compiler::{Ending, Error, Fault, Machine, compile};

fn run(source: &str) -> (String, Result<Ending, Fault>) {
    let mut out = Vec::new();
    let mut machine = Machine::new(compile(source.as_bytes()).unwrap()).unwrap();
    let ending = machine.run(&mut |bytes| out.extend_from_slice(bytes));
    (String::from_utf8(out).unwrap(), ending)
}

fn printed(statements: &str) -> String {
    let (text, ending) = run(&format!("int main() {{ {statements} return 0; }}"));
    assert_eq!(ending.unwrap().code, 0);
    text
}

/// The C version of the compiler printed this and counted the same steps.
#[test]
fn the_program_of_the_disk_runs_as_before() {
    let (text, ending) = run(include_str!("../../../disk/DEMO.C"));
    let expected =
        "Hello from a C program compiled INSIDE OS-DEV!\n5! = 120\nsum 1..10 = 55\nfib: 0 1 1 2 3 5 8 13 21 34\n";
    assert_eq!(text, expected);
    assert_eq!(ending, Ok(Ending { code: 0, cycles: 5524 }));
}

#[test]
fn operators_bind_as_in_c() {
    assert_eq!(printed(r#"printf("%d %d", 2 + 3 * 4 - 10 / 3 % 2, 1 << 2 + 1);"#), "13 8");
    assert_eq!(printed(r#"printf("%d %d %d", 1 | 6 ^ 3 & 2, 5 > 3 == 1, !0 && 1);"#), "5 1 1");
    assert_eq!(printed(r#"printf("%d %d", 0 ? 1 : 0 ? 2 : 3, 1 || 1 / 0);"#), "3 1");
    assert_eq!(printed(r#"printf("%d %d %x", -7 / 2, -7 % 2, 0x1F + 010 + 'a');"#), "-3 -1 88");
}

#[test]
fn pointers_step_by_the_size_of_what_they_point_to() {
    let source = r#"int *a; char *t; int i; int j; a = malloc(5 * sizeof(int)); i = 0;
        while (i < 5) { a[i] = i * i; i++; }
        t = "abc" "def"; j = a + 4 - a; ++a; *(a + 1) = 70; i = *&j;
        printf("%d %d %d %c %s %.2s %d", a[1], *a++, *a, t[4], t + 3, t, i + (int)(a - 1 < a));"#;
    assert_eq!(printed(source), "70 1 70 e def ab 5");
}

#[test]
fn names_have_a_scope() {
    let source = r#"enum { ONE = 1, TWO, SIX = 6, SEVEN }; int x; char c;
        int twice(int x) { x = x * 2; return x; }
        int main() { int y; x = 3; y = twice(x); c = 300; printf("%d %d %d %d", x, y, TWO + SEVEN, c); return y; }"#;
    let (text, ending) = run(source);
    assert_eq!((text.as_str(), ending.unwrap().code), ("3 6 9 44", 6));
}

#[test]
fn library_calls_work_on_memory() {
    let source = r#"char *a; char *b; a = malloc(8); b = malloc(8); memset(a, 65, 7); memset(b, 65, 8); a[7] = 0;
        printf("%s %d %d", a, memcmp(a, b, 7), memcmp(b, a, 8)); free(a); printf(" %d", malloc(4) == a);
        printf(" %d %d%%", open("x", 0), 100 / 2); exit(0);"#;
    assert_eq!(printed(source), "AAAAAAA 0 65 1 -1 50%");
}

#[test]
fn a_bad_program_is_refused_with_its_line() {
    let error = |source: &str| compile(source.as_bytes()).err().map(|Error { line, what }| (line, what));
    assert_eq!(error("int main() {\n  return y;\n}"), Some((2, "undefined variable")));
    assert_eq!(error("int main() {\n\n  f(); }"), Some((3, "bad function call")));
    assert_eq!(error("int main() { return 1 "), Some((1, "semicolon expected")));
    assert_eq!(error("int main() { 1 = 2; }"), Some((1, "bad lvalue in assignment")));
    assert_eq!(error("int f() { }"), Some((1, "main() not defined")));
    assert_eq!(error("int a; int a;"), Some((1, "duplicate global definition")));
    assert_eq!(error(&format!("int main() {{ {}", "(".repeat(100_000))), Some((1, "nested too deeply")));
}

#[test]
fn a_mistake_ends_the_program_and_nothing_else() {
    let fault =
        |statements: &str| run(&format!("int f(int n) {{ return f(n + 1); }} int main() {{ int *p; {statements} }}")).1;
    assert_eq!(fault("p = 0; return *p;"), Err(Fault::BadAddress(0)));
    assert_eq!(fault("p = -8; *p = 1;"), Err(Fault::BadAddress(-8)));
    assert_eq!(fault("return 1 / 0;"), Err(Fault::DivisionByZero));
    assert_eq!(fault("return f(1);"), Err(Fault::StackOverflow));
    assert_eq!(fault("while (1) malloc(1000000);"), Err(Fault::BadAddress(0)).or(Err(Fault::OutOfMemory)));
}
