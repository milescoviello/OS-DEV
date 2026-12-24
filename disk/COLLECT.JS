// collect.js  --  Map, Set, optional chaining, nullish.  Run: js collect.js
var words = "the cat sat on the mat the cat ran".split(" ");
var freq = new Map();
for (var w of words) freq.set(w, (freq.get(w) ?? 0) + 1);
for (var [word, count] of freq) print(word + ": " + count);
var nums = [3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5];
var uniq = new Set(); nums.forEach(n => uniq.add(n));
print("unique: " + uniq.values().join(",") + " (" + uniq.size + " of " + nums.length + ")");
var cfg = { server: { port: 8080 } };
print("port=" + (cfg?.server?.port ?? 3000));
print("host=" + (cfg?.server?.host ?? "localhost"));
print("missing=" + (cfg?.db?.name ?? "none"));
