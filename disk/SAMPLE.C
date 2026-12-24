/* sample.c -- open in the editor to see C syntax highlighting.
   keywords are blue, strings orange, comments grey,
   numbers purple, and #directives teal. */
#include <stdio.h>
#define MAX 100      // a line comment

/* greet the world a few times, then sum 0..n-1 */
static int sum(int n) {
    int total = 0;
    for (int i = 0; i < n; i++)
        total += i;          /* running total */
    return total;
}

int main(void) {
    const char *msg = "hello, OS-DEV\n";
    for (int k = 0; k < 3; k++)
        printf("%s", msg);
    printf("sum(10) = %d, MAX = %d\n", sum(10), MAX);
    return 0xFF & 1;
}
