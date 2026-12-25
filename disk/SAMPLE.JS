// sample.js  --  run with: js sample.js   (edit with: edit sample.js)
print("FizzBuzz 1..15:");
var line = "";
for (var i = 1; i <= 15; i = i + 1) {
  if (i % 15 == 0) line += "FizzBuzz";
  else if (i % 3 == 0) line += "Fizz";
  else if (i % 5 == 0) line += "Buzz";
  else line += i;
  line += " ";
}
print(line);
function isPrime(n){ if (n < 2) return false; for (var d = 2; d*d <= n; d = d+1) if (n % d == 0) return false; return true; }
var primes = "";
for (var k = 2; k < 30; k = k+1) if (isPrime(k)) primes += k + " ";
print("primes < 30: " + primes);
var os = { name: "OS-DEV", lang: "JavaScript" };
print(os.lang + " running on " + os.name + "!");
