#define JS_HOSTTEST 1
#define JS_NO_MAIN 1
#include "js.c"
#include "record.h"

#define MAX_LINES 256
#define LINES 6
#define DAMAGED 6000

struct section { char name[16]; char *lines[MAX_LINES]; int count; };
static struct section sections[16];
static int section_count;
static char prelude[4096], source[1 << 16], output[1 << 16];

static struct section *find_section(const char *name, size_t len) {
    for (int i = 0; i < section_count; i++)
        if (strlen(sections[i].name) == len && !memcmp(sections[i].name, name, len)) return &sections[i];
    return 0;
}

static void load(void) {
    FILE *f = fopen("tests/recorded/js/cases.txt", "r");
    char line[1024];
    struct section *s = 0;
    while (f && fgets(line, sizeof line, f)) {
        size_t n = strlen(line) - 1;
        line[n] = 0;
        char name[16];
        int end = 0;
        if (sscanf(line, "[%15[a-z]]%n", name, &end) == 1 && end == (int)n) {
            s = &sections[section_count++];
            sprintf(s->name, "%s", name);
        } else if (!strcmp(s->name, "prelude")) {
            sprintf(prelude + strlen(prelude), "%s\n", line);
        } else {
            sprintf(s->lines[s->count++] = malloc(n + 1), "%s", line);
        }
    }
    fclose(f);
}

static void put(char **at, const char *text) {
    while (*text) {
        struct section *s = text[0] == '%' && text[1] ? find_section(text + 1, 1) : 0;
        if (s) {
            put(at, s->lines[rng_below(s->count)]);
            text += 2;
        } else {
            *(*at)++ = *text++;
        }
    }
}

static void run(void) {
    int r = js_run(source, output, sizeof output);
    fold_number(r < 0);
    fold(output, strlen(output));
}

static void templates(void) {
    struct section *templates = find_section("templates", 9);
    for (int i = 0; i < templates->count; i++) {
        char name[16];
        sprintf(name, "line %d", i + 1);
        for (int turn = 0; turn < 60; turn++) {
            char *at = source + sprintf(source, "%s", prelude);
            for (int line = 0; line < LINES; line++) {
                at += sprintf(at, "(function () { try { ");
                put(&at, templates->lines[i]);
                at += sprintf(at, " } catch (e) { print('! ' + e); } })();\n");
            }
            *at = 0;
            run();
        }
        record_fold(name);
    }
}

static void damaged(void) {
    static uint8_t folds[DAMAGED];
    static const char bytes[] = "(){}[];,.=+-*/%<>!&|?:'\"`\\ \n0123abcfnrtuvwxyz_$";
    struct section *templates = find_section("templates", 9);
    for (int turn = 0; turn < DAMAGED; turn++) {
        char *text = source + sprintf(source, "%s", prelude), *at = text;
        put(&at, templates->lines[rng_below(templates->count)]);
        *at = 0;
        for (int i = rng_below(3) + 1; i > 0; i--) {
            char *place = text + rng_below(at - text);
            *place = bytes[rng_below(sizeof bytes - 1)];
        }
        run();
        folds[turn] = (uint8_t)fold_state;
        fold_state = 0xCBF29CE484222325ull;
    }
    record("damaged", folds, sizeof folds);
}

static void put_text(char **at, const char *bytes, int most) {
    size_t n = strlen(bytes);
    *(*at)++ = '"';
    for (int i = rng_below(most); i > 0; i--) {
        char c = bytes[rng_below(n)];
        if (c == '\\') *(*at)++ = '\\';
        *(*at)++ = c;
    }
    *(*at)++ = '"';
}

static void regexes(void) {
    static const char *flags[] = {"", "i", "g", "gi", "m", "s", "gms"};
    for (int turn = 0; turn < 20000; turn++) {
        char *at = source + sprintf(source, "var r = new RegExp(");
        put_text(&at, "()[]{}|.*+?^$\\-,0123abc=!:<>xB", 14);
        at += sprintf(at, ", \"%s\"), t = ", flags[rng_below(7)]);
        put_text(&at, "abcABC012-_ x", 24);
        sprintf(at, "; print(JSON.stringify([r.exec(t), t.replace(r, '<$1|$&>'), t.split(r), t.search(r), t.match(r)]));");
        run();
    }
    record_fold("regexes");
}

static void documents(void) {
    static const char *words[] = {"{", "}", "[", "]", ",", ":", "\\\"", "1", "0", "-", ".5", "e3", "true", "null", "\\\\n", "a", " ", "\\\\u0041", "\\\"k\\\":", "\\\"v\\\""};
    for (int turn = 0; turn < 40000; turn++) {
        char *at = source + sprintf(source, "try { print(JSON.stringify(JSON.parse(\"");
        for (int i = rng_below(9); i > 0; i--) at += sprintf(at, "%s", words[rng_below(20)]);
        sprintf(at, "\"))) } catch (e) { print(e) }");
        run();
    }
    record_fold("documents");
}

int main(void) {
    load();
    rng_seed(26);
    templates();
    damaged();
    regexes();
    documents();
    return 0;
}
