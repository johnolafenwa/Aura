/* Calls the Aura library built from stats.au. See README.md. */
#include <stdio.h>
#include "libstats.h"

int main(void) {
    printf("mean = %.2f\n", mean(10.0, 4));

    int64_t remainder = 0;
    int64_t quotient = divide(17, 5, &remainder);
    printf("17 / 5 = %lld remainder %lld\n", (long long)quotient, (long long)remainder);

    printf("words = %lld\n", (long long)word_count("one two three"));

    char *greeting = greet("C");
    printf("%s\n", greeting);
    stats_free(greeting);

    printf("sum of squares = %lld\n", (long long)sum_of_squares(10));

    /* A failed call returns zero, and stats_last_error() says why. */
    double nothing = mean(0.0, 0);
    const char *error = stats_last_error();
    printf("mean of nothing = %.1f, failed: %s\n", nothing, error ? "yes" : "no");

    stats_shutdown();
    return 0;
}
