// regex.js  --  from-scratch regular expressions, with /literal/ syntax.  Run: js regex.js
var prices = "apples $3, bread $2, milk $4";
print("prices: " + prices.match(/\d+/g).join(", "));
var ok = /^[a-z0-9_]+$/i;
print("user_42 valid? " + ok.test("user_42"));
print("bad name! valid? " + ok.test("bad name!"));
print("ISO: " + "01/15/2024".replace(/(\d+)\/(\d+)\/(\d+)/, "$3-$1-$2"));
print("tokens: " + "red,  green ,blue".split(/\s*,\s*/).join(" | "));
print("first word: " + "  Hello there".match(/[A-Za-z]+/)[0]);
print("collapsed: [" + "too   many    spaces".replace(/\s+/g," ") + "]");
