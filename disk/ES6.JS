// es6.js  --  modern JavaScript: spread, rest, destructuring.  Run: js es6.js
var nums = [3, 1, 4, 1, 5, 9];
var [head, ...rest] = nums;
print("head=" + head + " rest=" + rest.join(","));
print("spread: " + [0, ...nums, 10].join(","));
print("max=" + Math.max(...nums));
function tag(first, ...others){ return first + " + " + others.length + " more"; }
print(tag("a", "b", "c", "d"));
var person = { name: "Ada", role: "pioneer", year: 1843 };
var { name, ...info } = person;
print("name=" + name + " info=" + JSON.stringify(info));
var { role: job = "x" } = person;
print("job=" + job);
for (var [k, v] of [["x", 1], ["y", 2], ["z", 3]]) print("  " + k + " => " + v);
print("merged: " + JSON.stringify({ ...person, role: "legend" }));
