#pragma once

char uni_to_ascii(unsigned v);

int decode_utf8(const char *s, int maxlen, unsigned *cp);

int decode_entity(const char *s, int maxlen, char *out);
