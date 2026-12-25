#pragma once

void mouse_init(void);
int  mouse_x(void);
int  mouse_y(void);
int  mouse_buttons(void);
void mouse_read_rel(int *dx, int *dy);
int  mouse_read_wheel(void);
void mouse_paint_at(int x, int y);
int  mouse_cursor_w(void);
int  mouse_cursor_h(void);
