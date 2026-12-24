print("== OS-DEV from-scratch JavaScript ==");
var n = [5, 3, 8, 1, 9, 2, 7];
print("squares: " + n.map(x => x * x).join(", "));
print("evens:   " + n.filter(x => x % 2 == 0).join(", "));
var s = 0; n.forEach(x => s += x); print("sum:     " + s);
function fib(k){ return k < 2 ? k : fib(k-1) + fib(k-2); }
print("fib:     " + [0,1,2,3,4,5,6,7,8,9,10].map(fib).join(", "));
var d = { os: "OS-DEV", ms: 169, features: ["TLS", "browser", "JS"] };
print("json:    " + JSON.stringify(d));
var back = JSON.parse(JSON.stringify(d));
print("parse:   " + back.os + ", " + back.features.length + " features, sqrt(2025)=" + Math.sqrt(2025));
