# OS-DEV

A from-scratch **x86_64** operating system with its *own* web browser.

## Features

- A windowing **desktop** environment
- A from-scratch **JavaScript** engine
- A web browser over real **HTTPS**
- A **scriptable shell** (for/if/while, pipes, command substitution)
- A **text editor** (undo/redo, find & replace, clipboard)
- A Markdown renderer (you are reading its output)

## Building

Run `make` to build, then `make run`. Inline `code` renders too.

```
$ make
$ make run
```

> This blockquote is rendered by OS-DEV's own Markdown-to-HTML converter.

Links work: [the demo index](file:index.htm) and [example.com](https://example.com).

Autolink: visit https://example.com directly, and ~~this text is struck through~~.

---

1. First item
2. Second item
3. Third item

## A table

| Feature | Status |
|-----------|--------|
| Browser | yes |
| JavaScript | yes |
| Shell | for/if/while + $() |
| Editor | undo + find/replace |
| Markdown | tables + images |

## An image

![a test image](file:test.png)

Rendered live from a .md file on the FAT32 disk.
