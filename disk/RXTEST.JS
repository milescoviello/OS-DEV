// rxtest.js  --  regex hardening: pathological patterns fail gracefully, never crash.
print("deep groups: " + new RegExp("(".repeat(1800)).test("x"));
print("long match: " + new RegExp("a+").test("a".repeat(2500)));
print("redos: " + new RegExp("(a+)+$").test("aaaaaaaaaaaaaaaaaaaaX"));
print("normal: " + "id-42".replace(new RegExp("(\\w+)-(\\d+)"), "$2:$1"));
print("SURVIVED");
