#include "record.h"
#include <color.c>

int main(void) {
    const char *words[] = { "rgb(", "RGBA(", "hsl(", "hsla(", "#", "red", "DarkSlateGrey", "gold;", "rebecca", "1", "25", "255", "300", "99999", "%", ",", " ", "-", ")", "a", "F0", "c0c", "\t", "(", "\xff" };
    rng_seed(0xC0105);
    for (int i = 0; i < 60000; i++) {
        char text[128];
        int n = 0;
        for (int parts = rng_below(9); parts > 0; parts--) {
            const char *word = words[rng_below(sizeof words / sizeof *words)];
            while (*word) text[n++] = *word++;
        }
        fold_number(parse_color(text, n));
        int hue = (int)rng_below(900) - 400, saturation = rng_below(130), lightness = rng_below(130);
        n = snprintf(text, sizeof text, "hsl(%d,%d%%,%d%%)", hue, saturation, lightness);
        fold_number(parse_color(text, n));
    }
    record_fold("colors");
    return 0;
}
