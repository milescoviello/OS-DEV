#pragma once

void fsevents_record(char op, const char *path);
int  fsevents_format(char *buf, int max);
