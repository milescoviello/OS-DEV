#pragma once

void keyboard_init(void);

void input_push(char c);
int  input_trygetchar(void);

void input_push_raw(unsigned short ev);
int  input_pop_raw(void);
