#pragma once

struct js_host {
    int (*get_title)(char *out, int max);
    void (*set_title)(const char *title);
    const char *(*stored)(const char *key);
    void (*store)(const char *key, const char *value);
    void (*remove_stored)(const char *key);
    void (*clear_stored)(void);
    int (*content)(const char *id, char *out, int max, int kind);
    int (*content_at)(int at, char *out, int max, int kind);
    void (*set_content)(const char *id, const char *value, int kind);
    void (*set_content_at)(int at, const char *value, int kind);
    int (*attribute)(const char *id, const char *name, char *out, int max);
    int (*attribute_at)(int at, const char *name, char *out, int max);
    void (*set_attribute)(const char *id, const char *name, const char *value);
    void (*set_attribute_at)(int at, const char *name, const char *value);
    void (*remove_attribute)(const char *id, const char *name);
    void (*remove_attribute_at)(int at, const char *name);
    int (*tag)(const char *id, char *out, int max);
    int (*tag_at)(int at, char *out, int max);
    int (*query)(const char *selector, int *places, int max);
    int (*matches)(const char *id, const char *selector);
    int (*matches_at)(int at, const char *selector);
    int (*closest)(const char *id, const char *selector);
    int (*closest_at)(int at, const char *selector);
    int (*children)(const char *id, int *places, int max);
    int (*children_at)(int at, int *places, int max);
    int (*parent)(const char *id);
    int (*parent_at)(int at);
    int (*sibling)(const char *id, int direction);
    int (*sibling_at)(int at, int direction);
    void (*draw)(const char *canvas, int shape, int a, int b, int c, int d, const char *color, const char *text,
                 int line_width);
    int (*fetch)(const char *url, const char *method, const char *content_type, const char *body, char *out, int max,
                 int *status);
    int (*events)(const char *url, char *out, int max, int *status);
    int (*connect)(const char *url, int *status);
    int (*exchange)(int socket, const char *sent, int size, char *out, int max, int *count);
};

void js_set_host(const struct js_host *host, const char *url);

int js_run(const char *source, char *out, int max);
int js_page_load(const char *source, char *out, int max, void (*write)(const char *));
int js_page_event(const char *source, char *out, int max, void (*write)(const char *));
int js_fire_event(const char *id, const char *type, char *out, int max, void (*write)(const char *));
void js_page_reset(void);
