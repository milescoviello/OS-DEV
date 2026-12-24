// DEMO.C -- compiled AND run inside OS-DEV by our own C compiler.
//   try it with:   cc DEMO.C
// c4 grammar: int/char, pointers, if/else, while, return, recursion, printf.

int fact(int n) {
  if (n <= 1) return 1;
  return n * fact(n - 1);
}

int fib(int n) {
  if (n < 2) return n;
  return fib(n - 1) + fib(n - 2);
}

int main() {
  int i;
  int s;
  printf("Hello from a C program compiled INSIDE OS-DEV!\n");
  printf("5! = %d\n", fact(5));
  s = 0; i = 1;
  while (i <= 10) { s = s + i; i = i + 1; }
  printf("sum 1..10 = %d\n", s);
  printf("fib:");
  i = 0;
  while (i < 10) { printf(" %d", fib(i)); i = i + 1; }
  printf("\n");
  return 0;
}
